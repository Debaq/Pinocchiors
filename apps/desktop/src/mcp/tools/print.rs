//! Preparar para imprimir el modelo activo: verificar, escalar, orientar,
//! cortar en piezas que entren en la cama, uniones entre piezas y exportar las
//! placas (con vaciado), o todo en un paso.

use serde_json::{json, Value};

use super::cad::num;
use super::mesh::{dims, model_line, need_model, output_path, size};
use super::{arg_bool, arg_str, Ctx, Effect, Fail, Output, Tool};
use crate::mcp::schema::{array, boolean, integer, number_in, object, one_of, point, string, Prop};

pub const TOOLS: &[Tool] = &[CHECK, SCALE, ORIENT, CUT, JOINTS, ARTICULATE_SUGGEST, ARTICULATE, ARTICULATE_CHECK, ASSEMBLY_SHEET, PLATES, PREPARE, SKIN];

const PRINTER_HELP: &str = "Printer: a preset name (\"Creality Ender 3\", \"Creality K1\", \"Prusa MK4\", \"Prusa MINI\", \
\"Bambu Lab X1 / P1\", \"Voron 2.4 (350)\"; default Ender 3) or {\"build_volume\": [x, y, z], \"nozzle\": 0.4, \"layer_height\": 0.2}";
const MATERIAL_HELP: &str = "Material: PLA (default), PETG, ABS, ASA, TPU, or {\"name\", \"density\" g/cm³, \"max_overhang_deg\"}";

fn printer_prop() -> Prop {
    ("printer", json!({ "type": ["string", "object"], "description": PRINTER_HELP }), false)
}

fn material_prop() -> Prop {
    ("material", json!({ "type": ["string", "object"], "description": MATERIAL_HELP }), false)
}

/// La impresora pedida: por nombre de los de fábrica o con sus medidas
fn printer(ctx: &Ctx, args: &Value) -> Result<Value, Fail> {
    let presets = ctx.call("get_print_presets", json!({}))?;
    let list = presets["printers"].as_array().cloned().unwrap_or_default();
    match args.get("printer") {
        None => Ok(list.first().cloned().unwrap_or(Value::Null)),
        Some(Value::String(want)) => {
            let w = want.to_lowercase();
            list.iter().find(|p| p["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&w))).cloned().ok_or_else(|| {
                let names: Vec<&str> = list.iter().filter_map(|p| p["name"].as_str()).collect();
                Fail::new(format!("no printer preset \"{want}\"")).hint(format!("use one of {} or give {{\"build_volume\": [x, y, z]}}", names.join(", ")))
            })
        }
        Some(custom) => {
            let bv = custom["build_volume"].as_array().filter(|b| b.len() == 3 && b.iter().all(|x| x.as_f64().is_some_and(|x| x > 0.0)));
            let Some(bv) = bv else {
                return Err(Fail::new("custom printer needs \"build_volume\": [x, y, z] in mm"));
            };
            let nozzle = custom["nozzle"].as_f64().unwrap_or(0.4);
            Ok(json!({
                "name": custom["name"].as_str().unwrap_or("Custom"),
                "build_volume": bv,
                "nozzle": nozzle,
                "layer_height": custom["layer_height"].as_f64().unwrap_or(0.2),
                "fit_clearance": nozzle,
                "hole_comp": nozzle * 0.25,
            }))
        }
    }
}

fn material(ctx: &Ctx, args: &Value) -> Result<Value, Fail> {
    let presets = ctx.call("get_print_presets", json!({}))?;
    let list = presets["materials"].as_array().cloned().unwrap_or_default();
    match args.get("material") {
        None => Ok(list.first().cloned().unwrap_or(Value::Null)),
        Some(Value::String(want)) => list.iter().find(|m| m["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(want.trim()))).cloned().ok_or_else(|| {
            let names: Vec<&str> = list.iter().filter_map(|m| m["name"].as_str()).collect();
            Fail::new(format!("no material preset \"{want}\"")).hint(format!("use one of {}", names.join(", ")))
        }),
        Some(custom) => Ok(json!({
            "name": custom["name"].as_str().unwrap_or("Custom"),
            "density": custom["density"].as_f64().unwrap_or(1.24),
            "max_overhang_deg": custom["max_overhang_deg"].as_f64().unwrap_or(45.0),
        })),
    }
}

/// Dirección de la escena (Y arriba) como se muestra (Z arriba)
fn shown(v: &Value) -> [f64; 3] {
    let c = |k: usize| v[k].as_f64().unwrap_or(0.0);
    [c(0), -c(2), c(1)]
}

fn shown_dir(v: &Value) -> String {
    let d = shown(v);
    for (k, axis) in ["X", "Y", "Z"].iter().enumerate() {
        if (d[k].abs() - 1.0).abs() < 1e-3 {
            return format!("{}{axis}", if d[k] > 0.0 { "+" } else { "-" });
        }
    }
    format!("({}, {}, {})", num(d[0]), num(d[1]), num(d[2]))
}

// ─── Articulaciones ─────────────────────────────────────────────────────────

const ARTICULATE: Tool = Tool {
    name: "print_articulate",
    title: "Make the model poseable with printed joints",
    description: "Turns the model into snap-together pieces that move, like an action figure: at each joint a band of \
the part is removed and a mechanism goes there. `joints`: one per joint, each with `point` (a point inside the limb, \
on the joint, [x, y, z] mm as shown, Z up) and `direction` (along the limb, e.g. [0, 0, -1] for a leg hanging down). \
Only the limb around the point is cut, not everything the plane crosses. `kind`: ball (ball and socket, turns every \
way: shoulders, hips, neck; default), hinge (bends one way around an axis, separate pin or 1.75 mm filament: elbows, \
knees), swivel (turns around the limb), link (small ball for chains: tails). Optional per joint: `size` mm (ball \
diameter / hinge tongue / swivel shaft; default the largest that fits), `width` mm of the band (default a third of the \
limb; wider bends more), `hinge_turn` degrees to turn the hinge axis around the limb (0 = bends front/back), \
`one_way` (hinge bends one way only), `stop` (hinge stop angle), `taper` (ball: taper the hanging part to bend up to \
this angle). `in_place`: print it already assembled as one piece (standing, Z up; printed-in pin, pointed roofs \
so no supports go inside, at least 0.4 mm clearance) instead of snap-together pieces. `inlays`: parts that lie against the body and cannot be cut \
with a band (an ear flat on the head, a patch of another colour): each has an `outline` (points around it, seen from \
the front) and a `direction` pointing out of the model; it comes off as its own piece that drops into a pocket and \
holds with two pegs. With `moves_with` (a joint number, from 1) it is set aside before the joints are cut, so it does \
not get in their way, and plugs into that joint's moving piece, with room left in the others (ears that hang over \
the shoulder and go on the head: cut the neck behind them); `welded: true` leaves it as part of that piece. Clearances come from the \
printer and material. Replaces the current pieces. Example: {\"joints\": \
[{\"point\": [10, 5, 30], \"direction\": [0, 0, -1], \"kind\": \"ball\"}, {\"point\": [10, 5, 15], \
\"direction\": [0, 0, -1], \"kind\": \"hinge\", \"one_way\": true, \"stop\": 120}]}.",
    input: || {
        object(&[
            (
                "joints",
                array(
                    "Joints, parents first (a hip before its knee)",
                    object(&[
                        ("point", point("Point inside the limb at the joint [x, y, z] mm", 3), true),
                        ("direction", point("Direction along the limb [x, y, z]", 3), true),
                        ("kind", one_of("Mechanism (default ball)", &["ball", "hinge", "swivel", "link"]), false),
                        ("size", number_in("Main size in mm (0 = largest that fits)", 0.0, 500.0), false),
                        ("width", number_in("Band width in mm", 0.2, 500.0), false),
                        ("hinge_turn", number_in("Hinge: turn the axis around the limb, degrees", -360.0, 360.0), false),
                        ("one_way", boolean("Hinge: bend one way only"), false),
                        ("stop", number_in("Hinge: stop angle in degrees (0 = free)", 0.0, 150.0), false),
                        ("taper", number_in("Ball: taper the hanging part to bend up to this angle (0 = no)", 0.0, 90.0), false),
                    ]),
                ),
                false,
            ),
            (
                "inlays",
                array(
                    "Plug-in pieces for parts that do not hang from a neck (ears, patches)",
                    object(&[
                        ("outline", array("Outline seen from the front, points near the surface", point("[x, y, z] mm", 3)), true),
                        ("direction", point("Outwards from the model: the way the piece goes in and out [x, y, z]", 3), true),
                        ("depth", number_in("How deep the pocket goes below the outline, mm (default 2)", 0.0, 500.0), false),
                        ("peg", number_in("Peg diameter in mm (default 4; 0 = no pegs)", 0.0, 50.0), false),
                        ("moves_with", number_in("Joint number (from 1; 0 = the body): the piece plugs into that joint's moving piece, even where it hangs over others", 0.0, 500.0), false),
                        ("welded", boolean("With `moves_with`: stays welded to that piece instead of coming off (default false)"), false),
                    ]),
                ),
                false,
            ),
            ("in_place", boolean("Print already assembled, as one piece (default false)"), false),
            printer_prop(),
            material_prop(),
        ])
    },
    effect: Effect::Model,
    run: articulate,
};

fn articulate(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let k = ctx.call("cad_mm_per_unit", json!({}))?.as_f64().unwrap_or(1.0);
    // Como se muestra (Z arriba, mm) → escena (Y arriba, unidades)
    let scene = |v: &Value, scale: f64| -> Option<[f64; 3]> {
        let c = |i: usize| v.get(i).and_then(Value::as_f64);
        Some([c(0)? / scale, c(2)? / scale, -c(1)? / scale])
    };
    let list = args["joints"].as_array().cloned().unwrap_or_default();
    // Piezas encajadas: contorno y dirección como se muestran → escena
    let mut inlays = Vec::new();
    for (i, n) in args["inlays"].as_array().into_iter().flatten().enumerate() {
        let outline: Option<Vec<[f64; 3]>> = n["outline"].as_array().map(|l| l.iter().map(|p| scene(p, k)).collect()).unwrap_or_default();
        let (Some(outline), Some(out)) = (outline.filter(|o| o.len() >= 3), scene(&n["direction"], 1.0)) else {
            return Err(Fail::new(format!("inlay {}: needs `outline` (3 or more [x, y, z] points) and `direction` [x, y, z]", i + 1)));
        };
        inlays.push(json!({ "outline": outline, "outward": out, "depth_mm": n["depth"].as_f64().unwrap_or(2.0), "peg_mm": n["peg"].as_f64().unwrap_or(4.0), "moves_with": n["moves_with"].as_f64().map(|x| x as u64), "welded": n["welded"].as_bool().unwrap_or(false) }));
    }
    if list.is_empty() && inlays.is_empty() {
        return Err(Fail::new("no joints given").hint("pass `joints`: [{\"point\": [x, y, z], \"direction\": [x, y, z]}]"));
    }
    let mut joints = Vec::new();
    for (i, j) in list.iter().enumerate() {
        let (Some(at), Some(dir)) = (scene(&j["point"], k), scene(&j["direction"], 1.0)) else {
            return Err(Fail::new(format!("joint {}: needs `point` and `direction` as [x, y, z]", i + 1)));
        };
        let mut req = json!({ "point": at, "normal": dir });
        if let Some(w) = j["width"].as_f64() {
            req["widthMm"] = json!(w);
        }
        let band = ctx.call("articulated_band_at", req).map_err(|e| e.hint(format!("joint {}: put `point` inside the limb", i + 1)))?;
        if let Some(issue) = band["issue"]["kind"].as_str() {
            let why = match issue {
                "RingsTouch" => "the band touches another part there",
                "NotSeparated" => "cutting there does not free the part (it is still attached elsewhere)",
                "BandLeaks" => "the band runs into the body",
                "OpenRing" => "the mesh has a hole there",
                _ => "the plane does not cross the limb there",
            };
            return Err(Fail::new(format!("joint {}: {why}", i + 1)).hint("move `point` a bit along the limb, tilt `direction`, or make `width` smaller"));
        }
        joints.push(json!({
            "band": band["band"],
            "kind": arg_str(j, "kind").unwrap_or("ball"),
            "size_mm": j["size"].as_f64().unwrap_or(0.0),
            "hinge_turn_deg": j["hinge_turn"].as_f64().unwrap_or(0.0),
            "bevel_deg": j["taper"].as_f64().unwrap_or(0.0),
            "hinge_one_way": arg_bool(j, "one_way").unwrap_or(false),
            "hinge_max_deg": j["stop"].as_f64().unwrap_or(0.0),
        }));
    }
    let fab = ctx.call("get_fab_tolerances", json!({ "printer": printer(ctx, args)?, "material": material(ctx, args)? }))?;
    let clearance = fab["normal"].as_f64().unwrap_or(0.3);
    let min_wall = fab["min_wall"].as_f64().unwrap_or(1.6).max(1.2);
    let in_place = arg_bool(args, "in_place").unwrap_or(false);
    let r = ctx.call("articulated_apply", json!({ "joints": joints, "inlays": inlays, "clearance": clearance, "minWall": min_wall, "inPlace": in_place }))?;
    let pieces = r["pieces"].as_array().cloned().unwrap_or_default();
    let mut lines = vec![format!("{} joint(s), {} plug-in piece(s), {} piece(s) in all (clearance {} mm):", joints.len(), inlays.len(), pieces.len(), num(clearance))];
    for piece in &pieces {
        lines.push(format!("  {}: {}", piece["label"].as_str().unwrap_or(""), dims(&piece["dimensions"])));
    }
    for n in r["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        lines.push(format!("  Note: {n}"));
    }
    if in_place {
        lines.push("Printed assembled: one piece, standing. Slice without supports (or supports from the build plate only).".into());
    }
    lines.push("Pieces are numbered for assembly. Next: `view` with `show: \"pieces\"` to look, `print_plates` to export (ball cups print mouth up).".into());
    Ok(Output::new(lines.join("\n"), r))
}

const ARTICULATE_SUGGEST: Tool = Tool {
    name: "print_articulate_suggest",
    title: "Suggest joints from the skeleton",
    description: "Looks at the model's skeleton (set in the app's Skeleton section) and suggests where joints go: \
ball joints at hips, shoulders and the head, hinges at knees and elbows (axis following how the limb bends), links \
along tails, tentacles and trunks; fingers and other thin parts are left out. Each suggestion was test-cut on the mesh \
and has room for a mechanism. Changes nothing: pass the returned `joints` (edit them if you like) to \
`print_articulate`. Example: {}.",
    input: || object(&[]),
    effect: Effect::Read,
    run: articulate_suggest,
};

/// Escena (Y arriba, unidades) → como se muestra (Z arriba, mm)
fn shown_mm(v: &Value, scale: f64) -> Value {
    let c = |i: usize| v[i].as_f64().unwrap_or(0.0);
    let r = |x: f64| (x * scale * 1000.0).round() / 1000.0;
    json!([r(c(0)), r(-c(2)), r(c(1))])
}

fn articulate_suggest(ctx: &Ctx, _args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let k = ctx.call("cad_mm_per_unit", json!({}))?.as_f64().unwrap_or(1.0);
    let r = ctx.call("articulated_suggest", json!({})).map_err(|e| e.hint("the model needs a skeleton: fit one in the app's Skeleton section"))?;
    let mut joints = Vec::new();
    let mut lines = Vec::new();
    for j in r["joints"].as_array().into_iter().flatten() {
        let kind = j["kind"].as_str().unwrap_or("ball");
        let mut out = json!({
            "point": shown_mm(&j["band"]["center"], k),
            "direction": shown_mm(&j["band"]["normal"], 1.0),
            "kind": kind,
            "width": (j["band"]["width_mm"].as_f64().unwrap_or(0.0) * 100.0).round() / 100.0,
        });
        if kind == "hinge" {
            out["hinge_turn"] = j["hinge_turn_deg"].clone();
        }
        lines.push(format!("  {} → {}: {kind}, room for a {} mm mechanism", j["bone"].as_str().unwrap_or(""), j["child"].as_str().unwrap_or(""), num(j["room_mm"].as_f64().unwrap_or(0.0))));
        joints.push(out);
    }
    let skipped: Vec<String> = r["skipped"].as_array().into_iter().flatten().map(|s| format!("{} ({})", s[0].as_str().unwrap_or(""), s[1].as_str().unwrap_or(""))).collect();
    let mut text = vec![format!("{} joint(s) suggested:", joints.len())];
    text.extend(lines);
    if !skipped.is_empty() {
        text.push(format!("Left out: {}", skipped.join(", ")));
    }
    text.push("Next: `print_articulate` with these `joints` (add `one_way`/`stop` to knees, `in_place` to print it assembled).".into());
    Ok(Output::new(text.join("\n"), json!({ "joints": joints, "skipped": skipped })))
}

const ARTICULATE_CHECK: Tool = Tool {
    name: "print_articulate_check",
    title: "How far the joints bend, and collisions in a pose",
    description: "After `print_articulate` (snap-together pieces, not `in_place`): measures how far each joint bends \
before the hanging piece hits the one it hangs from (ball and link joints in 8 directions, hinges to each side; a \
swivel turns all the way). With `pose`, also bends the joints you name (the rest stay straight; what hangs from a \
joint moves with it) and reports which pieces collide. `pose` items: `joint` (1-based, in the order they were \
applied), `angle` in degrees, and for ball joints `toward` in degrees around the limb. Example: {\"pose\": \
[{\"joint\": 1, \"angle\": 30, \"toward\": 90}, {\"joint\": 2, \"angle\": -60}]}.",
    input: || {
        object(&[(
            "pose",
            array(
                "Joints to bend for the collision check",
                object(&[
                    ("joint", integer("Joint number (1-based)", 1), true),
                    ("angle", number_in("Bend angle in degrees (hinges: the sign picks the side)", -180.0, 180.0), true),
                    ("toward", number_in("Ball joints: direction around the limb, degrees", -360.0, 360.0), false),
                ]),
            ),
            false,
        )])
    },
    effect: Effect::Read,
    run: articulate_check,
};

fn articulate_check(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let bends = ctx.call("articulated_bend_all", json!({})).map_err(|e| e.hint("apply joints first with `print_articulate` (without `in_place`)"))?;
    let mut lines = vec!["How far each joint bends before it collides:".to_string()];
    for b in bends.as_array().into_iter().flatten() {
        let limits: Vec<f64> = b["limits"].as_array().into_iter().flatten().filter_map(|l| l["max_deg"].as_f64()).collect();
        let what = match (b["kind"].as_str().unwrap_or(""), limits.as_slice()) {
            ("swivel", _) | (_, []) => "turns around, does not bend".to_string(),
            ("hinge", [a, b, ..]) => format!("{}° one way, {}° the other", num(*a), num(*b)),
            (_, l) => {
                let lo = l.iter().cloned().fold(f64::MAX, f64::min);
                let hi = l.iter().cloned().fold(f64::MIN, f64::max);
                format!("{}°–{}° depending on the side", num(lo), num(hi))
            }
        };
        lines.push(format!("  {} ({}, {} in {}): {what}", b["joint"], b["kind"].as_str().unwrap_or(""), b["child"].as_str().unwrap_or(""), b["parent"].as_str().unwrap_or("")));
    }
    let mut data = json!({ "bends": bends });
    if let Some(pose) = args.get("pose").and_then(Value::as_array) {
        let turns: Vec<Value> = pose
            .iter()
            .map(|t| json!({ "joint": t["joint"].as_u64().unwrap_or(0), "angle_deg": t["angle"].as_f64().unwrap_or(0.0), "toward_deg": t["toward"].as_f64().unwrap_or(0.0) }))
            .collect();
        let hits = ctx.call("articulated_pose_check", json!({ "pose": turns }))?;
        let pairs: Vec<String> = hits.as_array().into_iter().flatten().map(|p| format!("{} with {}", p[0].as_str().unwrap_or(""), p[1].as_str().unwrap_or(""))).collect();
        lines.push(if pairs.is_empty() { "In that pose nothing collides.".into() } else { format!("In that pose these collide: {}", pairs.join("; ")) });
        data["collisions"] = hits;
    }
    Ok(Output::new(lines.join("\n"), data))
}

const ASSEMBLY_SHEET: Tool = Tool {
    name: "print_assembly_sheet",
    title: "Write the assembly sheet",
    description: "After `print_articulate` (snap-together pieces): writes an HTML page (in Spanish, for the person \
who assembles it) with the numbered pieces and one step per joint (push the ball into the cup, put the tongue between \
the cheeks and push the pin through, push the shaft in). `path` absolute, ending in .html. Example: \
{\"path\": \"/home/me/armado.html\"}.",
    input: || object(&[("path", string("Absolute path of the .html file"), true), ("overwrite", boolean("Replace the file if it exists"), false)]),
    effect: Effect::Write,
    run: assembly_sheet,
};

fn assembly_sheet(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let path = output_path(args)?;
    let bytes = ctx.call("articulated_sheet", json!({ "path": path })).map_err(|e| e.hint("apply joints first with `print_articulate` (without `in_place`)"))?;
    Ok(Output::new(format!("Assembly sheet written to {} ({} bytes).", path.display(), bytes), json!({ "path": path, "bytes": bytes })))
}

// ─── Verificar ──────────────────────────────────────────────────────────────

const CHECK: Tool = Tool {
    name: "print_check",
    title: "Check if the model can be printed",
    description: "Checks the active mesh model (or its pieces, after `print_cut`) for FDM printing on a printer and \
material: watertight, walls too thin for the nozzle, overhangs that need support (area and support volume), whether \
it fits the bed (or how many pieces it needs), and the material it takes (grams and metres of filament at `infill`). \
Lists every problem with its severity. Example: {\"printer\": \"Prusa MK4\", \"material\": \"PETG\"}.",
    input: || object(&[printer_prop(), material_prop(), ("infill", number_in("Infill 0–1 for the material estimate (default 0.2)", 0.0, 1.0), false)]),
    effect: Effect::Read,
    run: check,
};

fn check(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let (p, m) = (printer(ctx, args)?, material(ctx, args)?);
    let r = ctx.call("check_print_readiness", json!({ "printer": p, "material": m }))?;
    let est = ctx.call("estimate_print_material", json!({ "material": m, "infill": args["infill"].as_f64().unwrap_or(0.2), "hollowWall": null }))?;
    let (line, analysis) = model_line(ctx)?;
    let pieces = r["subject"] != "modelo";
    let mut lines = vec![format!(
        "{} on {} with {}: {}.",
        if pieces { "The pieces" } else { "The model" },
        p["name"].as_str().unwrap_or(""),
        m["name"].as_str().unwrap_or(""),
        if r["printable"] == true { "printable" } else { "NOT printable as it is" }
    )];
    if !pieces {
        lines.push(format!("Model: {line}"));
    }
    let fit = &r["fit"];
    lines.push(if fit["fits"] == true {
        "Fits the bed.".into()
    } else if fit["fits_rotated"] == true {
        "Fits the bed turned 90° on Z.".into()
    } else {
        let n = fit["pieces_needed"].as_array().map(|a| a.iter().map(|x| x.as_u64().unwrap_or(1)).product::<u64>()).unwrap_or(1);
        format!("Too big for the bed (by {} mm): about {n} pieces with `print_cut`, or `print_scale`.", dims(&fit["excess"]))
    });
    lines.push(format!(
        "Overhangs: {} cm² need support (about {} cm³ of support); minimum wall {}.",
        num(r["overhang_area"].as_f64().unwrap_or(0.0) / 100.0),
        num(r["support_volume"].as_f64().unwrap_or(0.0) / 1000.0),
        r["min_thickness"].as_f64().map_or_else(|| "not measured".into(), |t| format!("{} mm", num(t)))
    ));
    lines.push(format!("Material: {} g, {} m of 1.75 mm filament.", num(est["mass_g"].as_f64().unwrap_or(0.0)), num(est["filament_m"].as_f64().unwrap_or(0.0))));
    for issue in r["issues"].as_array().into_iter().flatten() {
        lines.push(format!("  [{}] {}", issue["severity"].as_str().unwrap_or(""), issue["message"].as_str().unwrap_or("")));
    }
    if r["is_watertight"] == false {
        lines.push("It is not watertight: `mesh_repair` first.".into());
    }
    let mut report = r.clone();
    if let Some(o) = report.as_object_mut() {
        o.remove("thin_points");
    }
    Ok(Output::new(lines.join("\n"), json!({ "printer": p, "material": m, "report": report, "estimate": est, "analysis": analysis })))
}

// ─── Escalar ────────────────────────────────────────────────────────────────

const SCALE: Tool = Tool {
    name: "print_scale",
    title: "Scale the model",
    description: "Changes the size of the active mesh model. One of: `factor` (uniform, 2 = twice as big), `size` \
[x, y, z] in mm to fit inside (keeps proportions; 0 = any), `factors` [fx, fy, fz] per axis (stretches), or \
`volume_cm3`. Z is up. Example: {\"size\": [0, 0, 120]} makes it 120 mm tall.",
    input: || {
        object(&[
            ("factor", number_in("Uniform factor", 1e-4, 1e4), false),
            ("size", point("Fit inside this box [x, y, z] mm (0 = no limit on that axis)", 3), false),
            ("factors", point("Per-axis factors [fx, fy, fz]", 3), false),
            ("volume_cm3", number_in("Target volume in cm³ (closed models)", 1e-6, 1e9), false),
        ])
    },
    effect: Effect::Model,
    run: scale,
};

fn scale(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let given: Vec<&str> = ["factor", "size", "factors", "volume_cm3"].into_iter().filter(|k| args.get(*k).is_some()).collect();
    if given.len() != 1 {
        return Err(Fail::new("give exactly one of `factor`, `size`, `factors`, `volume_cm3`"));
    }
    let params = match given[0] {
        "factor" => json!({ "mode": "uniform", "factor": args["factor"] }),
        "factors" => json!({ "mode": "axes", "factors": args["factors"] }),
        "volume_cm3" => json!({ "mode": "volume", "target_volume": args["volume_cm3"].as_f64().unwrap_or(0.0) * 1000.0 }),
        _ => {
            // Factor uniforme para entrar en la caja (agranda o achica); 0 = sin límite en ese eje
            let now = ctx.call("analyze_print3d", json!({}))?;
            let factor = (0..3)
                .filter_map(|k| {
                    let want = args["size"][k].as_f64().unwrap_or(0.0);
                    let have = now["dimensions"][k].as_f64().unwrap_or(0.0);
                    (want > 0.0 && have > 1e-9).then(|| want / have)
                })
                .fold(f64::INFINITY, f64::min);
            if !factor.is_finite() {
                return Err(Fail::new("`size` needs at least one axis above 0"));
            }
            json!({ "mode": "uniform", "factor": factor })
        }
    };
    let before = ctx.call("analyze_print3d", json!({}))?;
    let after = ctx.call("scale_mesh_for_print", json!({ "params": params }))?;
    Ok(Output::new(format!("Scaled: {} → {}.", dims(&before["dimensions"]), dims(&after["dimensions"])), json!({ "before": before, "after": after })))
}

// ─── Orientar ───────────────────────────────────────────────────────────────

const ORIENT: Tool = Tool {
    name: "print_orient",
    title: "Lay the model on its best face for printing",
    description: "Finds the ways of resting the active mesh model on the bed with the least overhang and support, \
and lays it on the chosen one (default the best, `choice` 0): rotates it so that face is down, sits it on Z = 0 and \
centres it. Returns all the candidates with their support volume, contact area and height. \
Example: {} or {\"choice\": 1, \"material\": \"PETG\"}.",
    input: || object(&[printer_prop(), material_prop(), ("choice", integer("Candidate to use, 0 = best (default)", 0), false)]),
    effect: Effect::Model,
    run: orient,
};

fn orient(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let (p, m) = (printer(ctx, args)?, material(ctx, args)?);
    let found = ctx.call("suggest_print_orientation", json!({ "printer": p, "material": m }))?;
    let list = found.as_array().cloned().unwrap_or_default();
    let k = args["choice"].as_u64().unwrap_or(0) as usize;
    let chosen = list.get(k).ok_or_else(|| Fail::new(format!("there are {} candidates; `choice` {k} does not exist", list.len())))?;
    ctx.call("placement_floor", json!({ "down": chosen["down"] }))?;
    let mut lines = vec![format!(
        "Laid on the face that pointed {}: support {} cm³, contact {} cm², height {} mm.",
        shown_dir(&chosen["down"]),
        num(chosen["support_volume"].as_f64().unwrap_or(0.0) / 1000.0),
        num(chosen["contact_area"].as_f64().unwrap_or(0.0) / 100.0),
        num(chosen["height"].as_f64().unwrap_or(0.0))
    )];
    lines.push("Candidates:".into());
    let candidates: Vec<Value> = list
        .iter()
        .enumerate()
        .map(|(i, c)| {
            lines.push(format!(
                "  {i}: down {}, support {} cm³, contact {} cm², height {} mm{}",
                shown_dir(&c["down"]),
                num(c["support_volume"].as_f64().unwrap_or(0.0) / 1000.0),
                num(c["contact_area"].as_f64().unwrap_or(0.0) / 100.0),
                num(c["height"].as_f64().unwrap_or(0.0)),
                if i == k { " [used]" } else { "" }
            ));
            json!({ "down": shown(&c["down"]), "support_volume": c["support_volume"], "contact_area": c["contact_area"], "height": c["height"], "overhang_area": c["overhang_area"] })
        })
        .collect();
    Ok(Output::new(lines.join("\n"), json!({ "choice": k, "candidates": candidates })))
}

// ─── Cortar ─────────────────────────────────────────────────────────────────

const CUT: Tool = Tool {
    name: "print_cut",
    title: "Cut the model into pieces that fit the bed",
    description: "Splits the active mesh model into closed pieces that fit the printer bed, with flat cut faces \
(labelled 1A, 1B…). `strategy`: `grid` (even cuts on each axis; default), `optimal` (fewest pieces), `zlayers` \
(horizontal slices only), or `manual` with `planes` [{\"axis\": \"z\", \"at_mm\": 60}] measured from the model's \
lowest point on that axis (Z up), optionally tilted. Then `print_joints` adds pegs, `print_plates` exports. Running \
it again replaces the pieces. Example: {\"printer\": \"Prusa MINI\"}.",
    input: || {
        object(&[
            printer_prop(),
            ("strategy", one_of("How to split (default grid)", &["grid", "optimal", "zlayers", "manual"]), false),
            (
                "planes",
                array(
                    "manual: cutting planes",
                    object(&[
                        ("axis", one_of("Axis the plane is perpendicular to", &["x", "y", "z"]), true),
                        ("at_mm", number_in("Distance from the model's lowest point on that axis (mm)", 0.0, 1e6), true),
                        ("tilt_deg", number_in("Tilt of the plane (degrees, default 0)", -80.0, 80.0), false),
                    ]),
                ),
                false,
            ),
            ("margin", number_in("Space kept free at the bed edges (mm, default 5)", 0.0, 100.0), false),
        ])
    },
    effect: Effect::Model,
    run: cut,
};

fn cut(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let p = printer(ctx, args)?;
    let strategy = arg_str(args, "strategy").unwrap_or("grid");
    let planes: Vec<Value> = args["planes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|pl| {
            let axis = ["x", "y", "z"].iter().position(|a| pl["axis"] == *a).unwrap_or(2);
            json!({ "axis": axis, "position": pl["at_mm"], "tilt_deg": pl["tilt_deg"].as_f64().unwrap_or(0.0) })
        })
        .collect();
    if strategy == "manual" && planes.is_empty() {
        return Err(Fail::new("`manual` needs `planes`").hint("e.g. {\"strategy\": \"manual\", \"planes\": [{\"axis\": \"z\", \"at_mm\": 60}]}"));
    }
    let config = json!({ "build_volume": p["build_volume"], "strategy": strategy, "margin": args["margin"].as_f64(), "planes": planes });
    let r = ctx.call("subdivide_mesh", json!({ "config": config }))?;
    let pieces = r["pieces"].as_array().cloned().unwrap_or_default();
    let mut lines = vec![format!("Cut into {} piece(s) for {} ({}):", pieces.len(), p["name"].as_str().unwrap_or(""), dims(&p["build_volume"]))];
    for piece in &pieces {
        lines.push(format!("  {}: {}, {} triangles", piece["label"].as_str().unwrap_or(""), dims(&piece["dimensions"]), piece["face_count"]));
    }
    lines.push("Next: `print_joints` to add pegs between pieces, `view` with `show: \"pieces\"` to look, `print_plates` to export.".into());
    Ok(Output::new(lines.join("\n"), r))
}

// ─── Uniones ────────────────────────────────────────────────────────────────

const JOINTS: Tool = Tool {
    name: "print_joints",
    title: "Add pegs between the cut pieces",
    description: "Puts connectors on the flat cut faces between the pieces from `print_cut`: a peg on one piece and a \
matching hole on the other, with the clearance for the `fit` (tight, normal, loose) on the printer and material. \
`shape`: round (default), square, dovetail, bayonet (quarter-turn lock), rail (sliding dovetail), terrace, puzzle. \
`size` is the peg width in mm (default 6), `depth` the hole depth (default 10), `count` per cut face (default 2). \
Running it again replaces the joints. Example: {\"shape\": \"round\", \"size\": 8, \"fit\": \"tight\"}.",
    input: || {
        object(&[
            ("shape", one_of("Connector shape (default round)", &["round", "square", "dovetail", "bayonet", "rail", "terrace", "puzzle"]), false),
            ("size", number_in("Peg width in mm (default 6)", 1.0, 200.0), false),
            ("depth", number_in("Hole depth in mm (default 10)", 1.0, 200.0), false),
            ("count", integer("Connectors per cut face (default 2)", 1), false),
            ("fit", one_of("Clearance (default normal)", &["tight", "normal", "loose"]), false),
            printer_prop(),
            material_prop(),
        ])
    },
    effect: Effect::Model,
    run: joints,
};

fn joints(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let s = args["size"].as_f64().unwrap_or(6.0);
    let shape = match arg_str(args, "shape").unwrap_or("round") {
        "square" => json!({ "kind": "square", "size": s }),
        "dovetail" => json!({ "kind": "dovetail", "width_base": s, "width_top": s * 0.6, "length": s * 1.5 }),
        "bayonet" => json!({ "kind": "bayonet", "length": s * 1.6, "width": s * 0.5 }),
        "rail" => json!({ "kind": "rail", "width": s }),
        "terrace" => json!({ "kind": "terrace", "diameter": s }),
        "puzzle" => json!({ "kind": "puzzle", "size": s }),
        _ => json!({ "kind": "round", "diameter": s }),
    };
    let config = json!({
        "shape": shape,
        "depth": args["depth"].as_f64().unwrap_or(10.0),
        "tolerance": -0.4,
        "count": args["count"].as_u64().unwrap_or(2),
        "edge_margin": 2.0,
        "min_depth": 3.0,
        "min_contact_area": 50.0,
        "rotation_deg": 0.0,
    });
    let fit = json!({ "printer": printer(ctx, args)?, "material": material(ctx, args)?, "fit": arg_str(args, "fit").unwrap_or("normal") });
    let r = ctx.call("add_print_joints", json!({ "config": config, "fit": fit })).map_err(|e| e.hint("cut the model first with `print_cut`"))?;
    let mut lines = vec![format!("{} connector(s) placed.", r["joints_placed"])];
    for c in r["connections"].as_array().into_iter().flatten() {
        let notes: Vec<&str> = c["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        lines.push(format!(
            "  piece {} ↔ {}: {}/{} (contact {} cm²){}",
            c["piece_a"].as_u64().unwrap_or(0) + 1,
            c["piece_b"].as_u64().unwrap_or(0) + 1,
            c["placed"],
            c["requested"],
            num(c["contact_area"].as_f64().unwrap_or(0.0) / 100.0),
            if notes.is_empty() { String::new() } else { format!(" — {}", notes.join("; ")) }
        ));
    }
    Ok(Output::new(lines.join("\n"), r))
}

// ─── Placas ─────────────────────────────────────────────────────────────────

fn plate_props() -> Vec<Prop> {
    vec![
        ("path", crate::mcp::schema::string("Absolute output path; .stl, .3mf or .obj. With several plates a number is added (_1, _2…)"), true),
        ("overwrite", boolean("Replace existing files (default false)"), false),
        printer_prop(),
        material_prop(),
        ("spacing", number_in("Gap between pieces on the bed in mm (default 5)", 0.0, 100.0), false),
        ("orient", boolean("Turn each piece to its best resting face (default true)"), false),
        ("hollow_wall", number_in("Hollow each piece leaving this wall thickness in mm (saves material)", 0.4, 50.0), false),
        ("drain_mm", number_in("With hollow: drain hole of this diameter in the bottom (mm)", 0.5, 30.0), false),
        ("compensate_shrink", boolean("Enlarge by the material's cooling shrinkage (default false)"), false),
    ]
}

fn plate_input(ctx: &Ctx, args: &Value, path: &std::path::Path) -> Result<Value, Fail> {
    let format = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    if !["stl", "3mf", "obj"].contains(&format.as_str()) {
        return Err(Fail::new(format!(".{format} is not a plate format")).hint("use .stl, .3mf or .obj"));
    }
    Ok(json!({
        "printer": printer(ctx, args)?,
        "material": material(ctx, args)?,
        "format": format,
        "spacing": args["spacing"].as_f64().unwrap_or(5.0),
        "orient": arg_bool(args, "orient").unwrap_or(true),
        "contour": true,
        "hollow_wall": args["hollow_wall"].as_f64(),
        "drain": args["drain_mm"].as_f64(),
        "vent": args.get("drain_mm").is_some(),
        "compensate": arg_bool(args, "compensate_shrink").unwrap_or(false),
        "path": path,
    }))
}

fn describe_plates(info: &Value) -> Vec<String> {
    let files: Vec<&str> = info["files"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mut lines = vec![format!(
        "{} piece(s) on {} plate(s), {}: {}.",
        info["pieces"],
        info["plates"],
        size(info["total_bytes"].as_u64().unwrap_or(0)),
        files.join(", ")
    )];
    let names = |k: &str| info[k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    if !names("unplaced").is_empty() {
        lines.push(format!("Do not fit the bed even alone: {} — `print_cut` them.", names("unplaced")));
    }
    if !names("too_tall").is_empty() {
        lines.push(format!("Taller than the printer: {}.", names("too_tall")));
    }
    for n in info["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        lines.push(format!("Note: {n}"));
    }
    lines
}

const PLATES: Tool = Tool {
    name: "print_plates",
    title: "Export print plates",
    description: "Arranges the pieces (from `print_cut`, or the whole model) on as many beds as needed — each turned \
to its best face unless `orient: false` — and writes one file per plate (STL, 3MF or OBJ, mm, Z up). Optional \
hollowing with `hollow_wall` (and a `drain_mm` hole), and shrink compensation. Will not replace files without \
`overwrite: true`. Example: {\"path\": \"/home/me/print/plate.3mf\", \"printer\": \"Bambu Lab X1 / P1\"}.",
    input: || object(&plate_props()),
    effect: Effect::Write,
    run: plates,
};

fn plates(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let path = output_path(args)?;
    let input = plate_input(ctx, args, &path)?;
    let info = ctx.call("export_print_plates", json!({ "input": input }))?;
    Ok(Output::new(describe_plates(&info).join("\n"), info))
}

// ─── Todo en un paso ────────────────────────────────────────────────────────

const PREPARE: Tool = Tool {
    name: "print_prepare",
    title: "Prepare for printing in one step",
    description: "Does the whole print preparation of the active mesh model in order and reports each step: checks it \
(stops if it is not watertight — `mesh_repair` first), cuts it if it does not fit the bed (`strategy`, or \
`force_split`), adds pegs between the pieces if `joints` is given, hollows if `hollow_wall` is given, and writes the \
plates to `path`. Example: {\"path\": \"/home/me/print/dragon.3mf\", \"printer\": \"Prusa MK4\", \"joints\": \
{\"shape\": \"round\", \"size\": 6}}.",
    input: || {
        let mut props = plate_props();
        props.push(("strategy", one_of("How to split if it does not fit (default grid)", &["grid", "optimal", "zlayers"]), false));
        props.push(("force_split", boolean("Split even if it fits (default false)"), false));
        props.push((
            "joints",
            object(&[
                ("shape", one_of("Connector shape", &["round", "square", "dovetail", "bayonet", "rail", "terrace", "puzzle"]), false),
                ("size", number_in("Peg width in mm (default 6)", 1.0, 200.0), false),
                ("fit", one_of("Clearance (default normal)", &["tight", "normal", "loose"]), false),
            ]),
            false,
        ));
        object(&props)
    },
    effect: Effect::Model,
    run: prepare,
};

fn prepare(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let path = output_path(args)?;
    let plate = plate_input(ctx, args, &path)?;
    let joints = args.get("joints").map(|j| {
        let s = j["size"].as_f64().unwrap_or(6.0);
        let shape = match j["shape"].as_str().unwrap_or("round") {
            "square" => json!({ "kind": "square", "size": s }),
            "dovetail" => json!({ "kind": "dovetail", "width_base": s, "width_top": s * 0.6, "length": s * 1.5 }),
            "bayonet" => json!({ "kind": "bayonet", "length": s * 1.6, "width": s * 0.5 }),
            "rail" => json!({ "kind": "rail", "width": s }),
            "terrace" => json!({ "kind": "terrace", "diameter": s }),
            "puzzle" => json!({ "kind": "puzzle", "size": s }),
            _ => json!({ "kind": "round", "diameter": s }),
        };
        json!({ "shape": shape, "depth": 10.0, "tolerance": -0.4, "count": 2, "edge_margin": 2.0, "min_depth": 3.0, "min_contact_area": 50.0, "rotation_deg": 0.0 })
    });
    let fit = args.get("joints").map(|j| json!({ "printer": plate["printer"], "material": plate["material"], "fit": j["fit"].as_str().unwrap_or("normal") }));
    let input = json!({
        "plate": plate,
        "strategy": arg_str(args, "strategy"),
        "joints": joints,
        "fit": fit,
        "force_split": arg_bool(args, "force_split").unwrap_or(false),
    });
    let r = ctx.call("prepare_for_printing", json!({ "input": input }))?;
    let mut lines = Vec::new();
    for step in r["steps"].as_array().into_iter().flatten() {
        lines.push(format!("[{}] {}: {}", step["status"].as_str().unwrap_or(""), step["id"].as_str().unwrap_or(""), step["detail"].as_str().unwrap_or("")));
        for n in step["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            lines.push(format!("    {n}"));
        }
    }
    if let Some(info) = r["plates"].as_object() {
        lines.extend(describe_plates(&Value::Object(info.clone())));
    }
    if r["ok"] != true {
        return Err(Fail::new(lines.join("\n")).hint("fix what the failed step says (often `mesh_repair`) and call it again"));
    }
    Ok(Output::new(lines.join("\n"), r))
}

// ─── Pieles ─────────────────────────────────────────────────────────────────

const SKIN: Tool = Tool {
    name: "print_skin",
    title: "Printable skin texture",
    description: "Embosses a height-map pattern into part of the active mesh model so it comes out printed (grip, \
leather, lines…): white is raised, black is low, and the mesh is really displaced. Choose the faces with `zone`: \
`all`, or `directions` (\"sides\", \"top\", \"bottom\", \"+x\"…\"-z\", within `angle`°), optionally limited to a \
height band `z_min`–`z_max` (mm from the bottom of the model; whole faces are taken, so on a coarse mesh with long \
faces `mesh_remesh` it first). `pattern` is a built-in one (leather, lines, grid, \
dots, diamonds, hex) or the absolute path of a grey image. Holes, pins, threads and countersinks (1–30 mm) are \
protected (no texture) unless `protect_holes: false`. The model becomes plain geometry (no UVs or rig); `undo` brings it back. With `estimate: \
true` it only says how heavy it would be. Example: {\"pattern\": \"diamonds\", \"zone\": {\"directions\": \
[\"sides\"], \"z_min\": 5, \"z_max\": 40}, \"tile_mm\": 4, \"depth_mm\": 0.6}.",
    input: || {
        object(&[
            ("pattern", crate::mcp::schema::string("Built-in pattern (leather, lines, grid, dots, diamonds, hex) or the absolute path of an image"), true),
            (
                "zone",
                object(&[
                    ("all", boolean("Every face"), false),
                    ("directions", array("Faces facing these ways", one_of("Direction", &["sides", "top", "bottom", "+x", "-x", "+y", "-y", "+z", "-z"])), false),
                    ("angle", number_in("Tolerance for the directions in degrees (default 30)", 0.0, 90.0), false),
                    ("z_min", crate::mcp::schema::number("Only faces at least this high (mm from the bottom)"), false),
                    ("z_max", crate::mcp::schema::number("Only faces at most this high (mm from the bottom)"), false),
                ]),
                true,
            ),
            ("tile_mm", number_in("Size of one pattern tile on the surface in mm (default 5)", 0.5, 200.0), false),
            ("depth_mm", number_in("Relief height between black and white in mm (default 0.6)", 0.05, 5.0), false),
            ("offset", one_of("Where the original surface ends up (default outward: the relief sticks out)", &["outward", "centered", "inward"]), false),
            ("rotation_deg", number_in("Turn the pattern (degrees)", -360.0, 360.0), false),
            ("invert", boolean("Swap high and low"), false),
            ("mapping", one_of("box (default: no UVs needed) or uv (the model's own UVs)", &["box", "uv"]), false),
            ("protect_holes", boolean("Leave holes, pins, threads and countersinks of 1–30 mm untextured (default true)"), false),
            ("simplify_mm", number_in("Simplify the result keeping it within this many mm (lighter mesh)", 0.005, 1.0), false),
            ("estimate", boolean("Only estimate (triangles, warnings); do not change the model"), false),
        ])
    },
    effect: Effect::Model,
    run: skin,
};

fn skin(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let want = arg_str(args, "pattern").unwrap_or("");
    let library = ctx.call("skin_library", json!({}))?;
    let builtins: Vec<&str> = library.as_array().into_iter().flatten().filter(|p| p["builtin"] == true).filter_map(|p| p["id"].as_str()).collect();
    let image = if builtins.contains(&want) {
        want.to_string()
    } else if std::path::Path::new(want).is_absolute() {
        let info = ctx.call("skin_import_image", json!({ "path": want }))?;
        info["id"].as_str().unwrap_or("").to_string()
    } else {
        return Err(Fail::new(format!("no pattern \"{want}\"")).hint(format!("use one of {} or the absolute path of an image", builtins.join(", "))));
    };
    let zone = ctx.call("skin_zone_select", json!({ "criteria": args["zone"] }))?;
    let mut protected = 0;
    if arg_bool(args, "protect_holes").unwrap_or(true) {
        let r = ctx.call("skin_protect_holes", json!({ "minMm": 1.0, "maxMm": 30.0, "kinds": ["hole", "pin", "thread", "cone"] }))?;
        protected = r["found"].as_u64().unwrap_or(0);
    }
    let params = json!({
        "image": image,
        "ops": { "invert": arg_bool(args, "invert").unwrap_or(false) },
        "tile_mm": args["tile_mm"].as_f64().unwrap_or(5.0),
        "amplitude": args["depth_mm"].as_f64().unwrap_or(0.6),
        "offset": arg_str(args, "offset").unwrap_or("outward"),
        "rotation_deg": args["rotation_deg"].as_f64().unwrap_or(0.0),
        "mapping": arg_str(args, "mapping").unwrap_or("box"),
        "margin_mm": 0.5,
        "decimate_mm": args["simplify_mm"].as_f64(),
    });
    let zone_line = format!(
        "Zone: {} faces, {} mm² ({}% of the surface){}.",
        zone["count"].as_u64().unwrap_or(0),
        num(zone["area_mm2"].as_f64().unwrap_or(0.0)),
        num(zone["fraction"].as_f64().unwrap_or(0.0) * 100.0),
        if protected > 0 { format!(", {protected} hole(s), pin(s) or thread(s) protected") } else { String::new() }
    );
    if arg_bool(args, "estimate") == Some(true) {
        let e = ctx.call("skin_estimate", json!({ "params": params }))?;
        let mut lines = vec![zone_line, format!("Would give about {} triangles (edges of {} mm).", e["triangles"], num(e["edge_mm"].as_f64().unwrap_or(0.0)))];
        lines.extend(e["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|w| format!("Note: {w}")));
        return Ok(Output::new(lines.join("\n"), json!({ "zone": zone, "estimate": e })));
    }
    let r = ctx.call("apply_print_skin", json!({ "params": params }))?;
    let mut lines = vec![
        zone_line,
        format!(
            "Skin applied: {} → {} triangles, relief up to {} mm, edges of {} mm.",
            r["triangles_before"],
            r["triangles_after"],
            num(r["max_displacement_mm"].as_f64().unwrap_or(0.0)),
            num(r["edge_mm"].as_f64().unwrap_or(0.0))
        ),
    ];
    lines.extend(r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|w| format!("Note: {w}")));
    lines.push("Look at it with `view`; `undo` takes it back.".into());
    Ok(Output::new(lines.join("\n"), json!({ "zone": zone, "result": r })))
}
