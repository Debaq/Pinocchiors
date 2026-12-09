//! Ladrillos: convertir el objeto activo en un modelo armable con ladrillos de encaje (interior de
//! ladrillos estándar y cáscara de piezas a medida). Repartir y revisar, crear, lista de piezas,
//! pasos de armado, placas y tira de prueba de encaje.
//!
//! Los comandos de la app (`bricks_*`) guardan el reparto en la sesión: `print_bricks_plan` primero,
//! luego las demás.

use serde_json::{json, Map, Value};

use super::cad::num;
use super::mesh::{dims, need_model, output_path};
use super::printers::saved;
use super::{arg_bool, arg_str, Ctx, Effect, Fail, Output, Tool};
use crate::calibrations::CalTarget;
use crate::mcp::schema::{array, boolean, integer, number_in, object, one_of, point, string, Prop};
use pinocchio_print3d::{BrickFit, BrickJob, BrickSystem};

pub const TOOLS: &[Tool] = &[SIZES, PLAN, MIXED, BUILD, PARTS, PARTS_CSV, STEPS, BOOKLET, PLATES, FIT_STRIP, FIT_SAVE, PIECE_OPEN, PIECE_RETURN, PIECE_RELEASE];

const PLAN_FIRST: &str = "run `print_bricks_plan` first (it splits the active model into bricks)";

// ─── Ajustes ────────────────────────────────────────────────────────────────

const SYSTEM_HELP: &str = "Brick size: standard (8 mm between studs, fits bought bricks), double (16 mm, easier to print in \
filament with a 0.4 nozzle) or custom (`pitch`, 4 to 80 mm; no longer compatible with bought bricks). Default standard";

fn system_props() -> Vec<Prop> {
    vec![
        ("size", one_of(SYSTEM_HELP, &["standard", "double", "custom"]), false),
        ("pitch", number_in("size custom: distance between stud centers in mm (4 to 80)", 4.0, 80.0), false),
    ]
}

/// El sistema de medidas pedido (`size` y `pitch`)
fn system(args: &Value) -> Result<BrickSystem, Fail> {
    match arg_str(args, "size").unwrap_or("standard") {
        "standard" => Ok(BrickSystem::standard()),
        "double" => Ok(BrickSystem::double()),
        _ => {
            let pitch = args["pitch"].as_f64().ok_or_else(|| Fail::new("size custom needs `pitch` (mm between stud centers)"))?;
            BrickSystem::custom(pitch).map_err(|e| Fail::new(e.to_string()))
        }
    }
}

/// Mezcla `over` dentro de `base` (los objetos se mezclan, lo demás se reemplaza)
fn merge(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (b, o) => *b = o.clone(),
    }
}

fn set(job: &mut Value, path: &[&str], value: Value) {
    let mut at = job;
    for (i, key) in path.iter().enumerate() {
        if !at.is_object() {
            *at = Value::Object(Map::new());
        }
        if i + 1 == path.len() {
            at[*key] = value;
            return;
        }
        at = &mut at[*key];
    }
}

/// Los ajustes completos: valores por defecto, `job` del que llama y por último los parámetros simples
fn make_job(args: &Value) -> Result<Value, Fail> {
    let mut job = serde_json::to_value(BrickJob::default()).map_err(|e| Fail::new(e.to_string()))?;
    if arg_bool(args, "resin") == Some(true) {
        job["fit"] = serde_json::to_value(BrickFit::resin()).map_err(|e| Fail::new(e.to_string()))?;
    }
    if let Some(over) = args.get("job") {
        merge(&mut job, over);
    }
    if args.get("size").is_some() {
        set(&mut job, &["grid", "system"], serde_json::to_value(system(args)?).map_err(|e| Fail::new(e.to_string()))?);
    }
    match arg_bool(args, "hollow") {
        Some(false) => set(&mut job, &["layout", "hollow"], Value::Null),
        Some(true) => {
            let mut h = json!({ "wall_studs": 2, "floor_plates": 6, "column_every": 8 });
            if let Some(cur) = job["layout"]["hollow"].as_object() {
                merge(&mut h, &Value::Object(cur.clone()));
            }
            set(&mut job, &["layout", "hollow"], h);
        }
        None => {}
    }
    for (arg, key) in [("wall_studs", "wall_studs"), ("floor_plates", "floor_plates"), ("column_every", "column_every")] {
        if let Some(v) = args.get(arg) {
            if job["layout"]["hollow"].is_null() {
                set(&mut job, &["layout", "hollow"], json!({ "wall_studs": 2, "floor_plates": 6, "column_every": 8 }));
            }
            set(&mut job, &["layout", "hollow", key], v.clone());
        }
    }
    for (arg, key) in [("band_plates", "band_plates"), ("max_studs", "max_studs"), ("joint_gap", "joint_gap")] {
        if let Some(v) = args.get(arg) {
            set(&mut job, &["shell", key], v.clone());
        }
    }
    if let Some(v) = args.get("mode") {
        set(&mut job, &["mode"], v.clone());
    }
    if arg_bool(args, "colors") == Some(true) && job["palette"]["colors"].as_array().is_none_or(Vec::is_empty) {
        job["palette"] = serde_json::to_value(pinocchio_print3d::BrickPalette::basic()).map_err(|e| Fail::new(e.to_string()))?;
    }
    for key in ["slopes", "bricks_only", "core", "fuse_studs", "side_look", "symmetric"] {
        if let Some(v) = args.get(key) {
            set(&mut job, &["blocks", key], v.clone());
        }
    }
    if let Some(v) = args.get("min_fill") {
        set(&mut job, &["blocks", "min_fill"], v.clone());
    }
    if let Some(v) = args.get("grip") {
        set(&mut job, &["fit", "grip"], v.clone());
    }
    if let Some(v) = args.get("stud_clearance") {
        set(&mut job, &["fit", "stud_clearance"], v.clone());
    }
    if let Some(v) = args.get("forgiving") {
        set(&mut job, &["fit", "forgiving"], v.clone());
    }
    // Que el conjunto sea válido antes de mandarlo
    serde_json::from_value::<BrickJob>(job.clone()).map_err(|e| Fail::new(format!("invalid `job`: {e}")).hint("`job` is a partial BrickJob: grid, layout, shell, fit, palette"))?;
    Ok(job)
}

// ─── Repartir ───────────────────────────────────────────────────────────────

const PLAN: Tool = Tool {
    name: "print_bricks_plan",
    title: "Split the model into bricks (preview)",
    description: "Turns the active mesh model into a brick-built model. `mode` blocks (default): the whole model is \
approximated with standard catalogue pieces, studs showing, nothing smaller than a 1x1 plate (bigger models look \
better: 30+ studs long). `mode` exact: standard bricks inside plus custom shell pieces that follow the real surface. \
`colors: true` takes the model's colors with the basic palette (or give `job.palette`); a piece never mixes two \
visible colors. This step only splits it and reports (nothing is made yet; run it \
again with other settings as often as needed; the last one stays for the other `print_bricks_*` tools). Size of the \
model: `height_plates` (3 plates = 1 brick tall), `height_mm` or `width_studs` (the larger of X and Z), or `scale` (a \
factor over the current size; default 1). `best_fit` picks the grid shift (0 or half a stud) that follows the shape \
best, or give `offset` [x, z] as fractions of a stud. `size`: standard (8 mm studs), double (16 mm: easier in filament) \
or custom with `pitch`. `hollow` leaves the inside empty with walls, floor/ceiling and columns (use it for big models: \
fewer pieces and less weight). `band_plates` is the height of each shell band (3 = one brick), `max_studs` the longest \
side of a shell piece, `joint_gap` the gap between shell pieces in mm. `resin` starts from the resin fit. `job` is the \
full settings object (grid, layout, shell, fit, palette) for total control; the simple parameters win over it. Reports \
size in studs and mm, pieces, in blocks mode a `quality` check (interlocked, weak grips, share of 1x1 plates, volume \
against the model, `ok`), interior and shell pieces, loose groups, weak-grip pieces, `loose` shell pieces (little grip: \
glue them) and `blocked` ones (cannot drop straight down), stability and notes. Example: {\"height_plates\": 36, \
\"size\": \"double\", \"hollow\": true}.",
    input: || {
        let mut props = system_props();
        props.extend([
            ("mode", one_of("blocks: catalogue pieces only (default). exact: bricks inside + custom shell", &["blocks", "exact"]), false),
            ("colors", boolean("Use the model's colors with the basic palette (default false = one color)"), false),
            ("min_fill", number_in("Blocks: how full a surface cell must be to get a piece, 0-1 (default 0.5; lower = fatter model)", 0.05, 0.95), false),
            ("slopes", boolean("Blocks: put slope bricks on the steps so curves look less like stairs (default true)"), false),
            ("bricks_only", boolean("Blocks: full-height bricks only, the shape snaps to brick floors and plates are used only to interlock; far fewer pieces (default true)"), false),
            ("core", boolean("Blocks: fill the hidden middle with a few big own pieces (cores, printed) instead of many bricks (default true)"), false),
            ("fuse_studs", integer("Blocks: join neighbouring same-color bricks into big printed pieces up to this many studs wide (default 16; 0 = every brick is its own piece). Each joined piece prints flat, without supports, and still snaps on studs", 0), false),
            ("symmetric", boolean("Blocks: the same bricks on both sides of the middle plane across the width (X); needs a symmetric model and grid (default false)"), false),
            ("side_look", boolean("Blocks: joined pieces get decorative studs and seam lines on their sides, like plates built sideways (default true)"), false),
            ("height_plates", integer("Final height in plates (3 plates = 1 brick)", 1), false),
            ("height_mm", number_in("Final height in mm", 1.0, 5000.0), false),
            ("width_studs", integer("Final width in studs (the larger of X and Z)", 1), false),
            ("scale", number_in("Factor over the model's current size (when no target size is given; default 1)", 0.001, 1000.0), false),
            ("best_fit", boolean("Choose the grid shift that follows the shape best (default false)"), false),
            ("offset", array("Grid shift [x, z], each 0 to 1 of a stud (0.5 = half a stud)", number_in("Fraction of a stud", 0.0, 1.0)), false),
            ("hollow", boolean("Hollow interior (default false = solid)"), false),
            ("wall_studs", integer("Hollow: wall thickness in studs (default 2)", 1), false),
            ("floor_plates", integer("Hollow: floor and ceiling thickness in plates (default 6)", 1), false),
            ("column_every", integer("Hollow: a column every this many studs (0 = none; default 8)", 0), false),
            ("band_plates", integer("Shell: height of each band in plates (default 3)", 1), false),
            ("max_studs", integer("Shell: longest side of a piece in studs (default 4)", 1), false),
            ("joint_gap", number_in("Shell: gap between pieces in mm (default 0.1)", 0.0, 2.0), false),
            ("resin", boolean("Start from the resin fit instead of the filament one (default false)"), false),
            ("job", json!({ "type": "object", "description": "Full BrickJob settings (partial is fine; grid, layout, shell, fit, palette). The simple parameters override it" }), false),
        ]);
        object(&props)
    },
    effect: Effect::Read,
    run: plan,
};

fn target(args: &Value) -> Result<Option<Value>, Fail> {
    let mut found = Vec::new();
    if let Some(v) = args.get("height_plates") {
        found.push(json!({ "height_plates": v }));
    }
    if let Some(v) = args.get("height_mm") {
        found.push(json!({ "height_mm": v }));
    }
    if let Some(v) = args.get("width_studs") {
        found.push(json!({ "width_studs": v }));
    }
    if found.len() > 1 {
        return Err(Fail::new("give only one of `height_plates`, `height_mm`, `width_studs`"));
    }
    Ok(found.pop())
}

fn plan(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let mut job = make_job(args)?;
    let sys = job["grid"]["system"].clone();
    let mut scale = args["scale"].as_f64().unwrap_or(1.0);
    if let Some(t) = target(args)? {
        scale = ctx.call("bricks_fit_scale", json!({ "system": sys, "target": t }))?.as_f64().unwrap_or(1.0);
    }
    if let Some(o) = args.get("offset") {
        if o.as_array().is_none_or(|a| a.len() != 2) {
            return Err(Fail::new("`offset` is [x, z]"));
        }
        set(&mut job, &["grid", "offset"], o.clone());
    } else if arg_bool(args, "best_fit") == Some(true) {
        let o = ctx.call("bricks_best_offset", json!({ "system": sys, "scale": scale }))?;
        set(&mut job, &["grid", "offset"], o);
    }
    ctx.progress(0.1, "splitting into bricks");
    let r = ctx.call("bricks_plan", json!({ "job": job, "scale": scale }))?;
    let g = &r["grid"];
    let f = |v: &Value| v.as_f64().unwrap_or(0.0);
    let plates = g["plates"].as_u64().unwrap_or(0);
    let mut lines = vec![
        format!(
            "Brick model: {} x {} studs, {} plates ({} bricks) tall; {} x {} x {} mm; scale {}.",
            g["studs"][0], g["studs"][1], plates, num(plates as f64 / 3.0), num(f(&g["size_mm"][0])), num(f(&g["size_mm"][1])), num(f(&g["size_mm"][2])), num(scale)
        ),
        if r["mode"] == "blocks" {
            let q = &r["quality"];
            format!(
                "Blocks: {} pieces to print and assemble ({} joined pieces made of {} bricks, plus {} single bricks; {} slopes). Quality: {}; {:.0}% are 1x1 plates; built volume {:.0}% of the model.",
                q["pieces"],
                r["blocks"]["fused"],
                r["blocks"]["fused_bricks"],
                r["interior_pieces"],
                r["blocks"]["slopes"],
                if q["ok"] == true { "OK" } else { "needs work" },
                f(&q["tiny_share"]) * 100.0,
                f(&q["volume_ratio"]) * 100.0
            )
        } else {
            format!("Interior: {} standard pieces. Shell: {} custom pieces ({} split to be assemblable).", r["interior_pieces"], r["shell_pieces"], r["splits"])
        },
    ];
    for c in r["colors"].as_array().into_iter().flatten() {
        lines.push(format!("  color {}: {} pieces", c["name"].as_str().unwrap_or("?"), c["pieces"]));
    }
    let layout = &r["layout"];
    let mut warnings = Vec::new();
    let n = |v: &Value| v.as_array().map_or(0, Vec::len);
    if layout["loose_groups"].as_u64().unwrap_or(0) > 0 {
        warnings.push(format!("{} loose group(s) in the interior (not interlocked)", layout["loose_groups"]));
    }
    if n(&layout["weak"]) > 0 {
        warnings.push(format!("{} interior piece(s) with weak grip: {}", n(&layout["weak"]), layout["weak"]));
    }
    if n(&r["loose"]) > 0 {
        warnings.push(format!("{} loose shell piece(s) (little grip, glue them): {}", n(&r["loose"]), r["loose"]));
    }
    if n(&r["blocked"]) > 0 {
        warnings.push(format!("{} blocked shell piece(s) (cannot be placed straight down): {}", n(&r["blocked"]), r["blocked"]));
    }
    if layout["stable"] == false {
        warnings.push("not stable: the center of weight falls outside the base (it would tip over)".into());
    }
    if r["compatible"] == false {
        warnings.push("custom size: not compatible with bought bricks".into());
    }
    for note in r["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        warnings.push(note.to_string());
    }
    if layout["hollowed_cells"].as_u64().unwrap_or(0) > 0 {
        lines.push(format!("Hollow: {} cells left empty.", layout["hollowed_cells"]));
    }
    if warnings.is_empty() {
        lines.push("No warnings.".into());
    } else {
        lines.push("Warnings:".into());
        lines.extend(warnings.iter().map(|w| format!("  - {w}")));
    }
    lines.push("Next: adjust and repeat, or `print_bricks_build` to make the pieces.".into());
    let mut data = r.clone();
    data["warnings"] = json!(warnings);
    Ok(Output::new(lines.join("\n"), data))
}

// ─── Crear ──────────────────────────────────────────────────────────────────

const SIZES: Tool = Tool {
    name: "print_bricks_sizes",
    title: "Which size to build the brick model",
    description: "Before `print_bricks_plan` (blocks mode): measures the active mesh model built at several widths \
(in studs, the longer side) without laying out the pieces, so it is fast. For each: size in mm, estimated pieces, \
likeness to the model (100% = same volume in the same place) and whether thin parts had to be thickened. Marks the \
recommended one: the smallest that already looks like the model. Use its width as `width_studs` in the plan. \
Example: {\"widths\": [16, 24, 32, 48]}.",
    input: || {
        let mut props = system_props();
        props.extend([
            ("widths", array("Widths to try, in studs (default 12, 16, 24, 32, 40, 48, 64)", integer("Studs", 2)), false),
            ("min_fill", number_in("How full a surface cell must be to get a piece, 0-1 (default 0.5)", 0.05, 0.95), false),
        ]);
        object(&props)
    },
    effect: Effect::Read,
    run: sizes,
};

fn sizes(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let job = make_job(args)?;
    let r = ctx.call("bricks_sizes", json!({ "job": job, "widths": args.get("widths").cloned().unwrap_or(Value::Null) }))?;
    let list = r.as_array().cloned().unwrap_or_default();
    let f = |v: &Value| v.as_f64().unwrap_or(0.0);
    let mut lines = vec![format!("{} sizes measured (pieces are an estimate).", list.len())];
    for o in &list {
        lines.push(format!(
            "  {} studs wide: {:.0} x {:.0} x {:.0} mm (X, height, Z), about {} pieces, likeness {:.0}%{}{}",
            o["width_studs"],
            f(&o["size_mm"][0]),
            f(&o["size_mm"][1]),
            f(&o["size_mm"][2]),
            o["pieces"],
            f(&o["likeness"]) * 100.0,
            if o["thin_kept"].as_u64().unwrap_or(0) > 0 { ", thin parts thickened" } else { "" },
            if o["recommended"] == true { "  <- recommended" } else { "" }
        ));
    }
    lines.push("Next: `print_bricks_plan` with the chosen `width_studs`.".into());
    Ok(Output::new(lines.join("\n"), json!({ "sizes": list })))
}

const BUILD: Tool = Tool {
    name: "print_bricks_build",
    title: "Make the bricks",
    description: "After `print_bricks_plan`: shapes the shell pieces to the model and leaves every piece (standard \
bricks and custom shell) as printable pieces numbered for assembly, replacing the current pieces. Standard bricks lie \
studs up, ready for `print_plates`. Slow on big models. Reports pieces made, shell pieces left empty, blocked or in \
several fragments. Then use `print_bricks_parts`, `print_bricks_steps` and `print_bricks_plates`. Example: {}.",
    input: || object(&[]),
    effect: Effect::Model,
    run: build,
};

fn build(ctx: &Ctx, _args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    ctx.progress(0.1, "shaping the shell");
    let r = ctx.call("bricks_build", json!({})).map_err(|e| e.hint(PLAN_FIRST))?;
    let mut text = vec![format!("Made {} pieces.", r["piece_count"])];
    for note in r["notes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        text.push(format!("  - {note}"));
    }
    text.push("Next: `print_bricks_parts`, `print_bricks_steps`, then `print_bricks_plates` and `print_plates`.".into());
    Ok(Output::new(text.join("\n"), r))
}

// ─── Lista de piezas ────────────────────────────────────────────────────────

const PARTS: Tool = Tool {
    name: "print_bricks_parts",
    title: "Parts list of the brick model",
    description: "After `print_bricks_plan`: how many pieces of each kind and color. Standard pieces (bought or \
printed) are listed apart from the custom shell pieces, with their numbers. `csv: true` also returns the list as CSV \
text. Example: {\"csv\": true}.",
    input: || object(&[("csv", boolean("Also return the list as CSV text (default false)"), false)]),
    effect: Effect::Read,
    run: parts,
};

/// La lista como texto CSV (el comando de la app escribe un archivo: se usa uno temporal)
fn csv_text(ctx: &Ctx) -> Result<String, Fail> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = std::env::temp_dir().join(format!("pinocchio-bricks-{}-{nanos}.csv", std::process::id()));
    let path = tmp.to_string_lossy().into_owned();
    ctx.call("bricks_parts_csv", json!({ "path": path })).map_err(|e| e.hint(PLAN_FIRST))?;
    let text = std::fs::read_to_string(&tmp).map_err(|e| Fail::new(format!("could not read the parts list: {e}")));
    let _ = std::fs::remove_file(&tmp);
    text
}

fn parts(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let r = ctx.call("bricks_parts", json!({})).map_err(|e| e.hint(PLAN_FIRST))?;
    let s = &r["summary"];
    let mut lines = vec![format!("{} standard pieces ({} shapes), {} custom shell pieces.", s["standard"], s["shapes"], s["custom"])];
    for l in r["lines"].as_array().into_iter().flatten() {
        let kind = if l["standard"] == true { "standard" } else { "custom" };
        lines.push(format!("  {} x {} ({kind})", l["count"], l["label"].as_str().unwrap_or("")));
    }
    let mut data = r.clone();
    if arg_bool(args, "csv") == Some(true) {
        data["csv"] = json!(csv_text(ctx)?);
    }
    Ok(Output::new(lines.join("\n"), data))
}

const MIXED: Tool = Tool {
    name: "print_mixed_split",
    title: "Split a model into a brick body and special pieces",
    description: "For a mixed model: a body built from standard bricks plus special pieces with the real shape (a head, \
the legs). Each special piece is what lies inside its `boxes` ([[x, y, z] min, [x, y, z] max] in mm of the model as \
shown, Z up; use big numbers for an open side); the box faces snap to the brick grid. A standard brick is welded to \
the piece at `grip` (a point on its flat face against the body) and goes into the body, `up: true` for a piece under \
the body (a leg) and `up: false` for one resting on it (a head); `studs` is that brick's size (default [2, 2]). Give the \
final size like `print_bricks_plan` (`width_studs`, `height_plates`, `height_mm` or `scale`). Writes `cuerpo.stl` and \
`especial_N.stl` to `folder`, already at the final size. Then import `cuerpo.stl` and run `print_bricks_plan` with \
`scale: 1` and the `offset` this reports.",
    input: || {
        object(&[
            ("folder", string("Absolute path of the folder for the STL files"), true),
            (
                "specials",
                array(
                    "Special pieces",
                    object(&[
                        ("boxes", array("Boxes [[min], [max]]", array("min and max corner", point("[x, y, z] mm", 3))), true),
                        ("grip", point("Point on the flat face against the body [x, y, z] mm", 3), true),
                        ("up", boolean("The welded brick goes up into the body (true) or down into it (false)"), true),
                        ("studs", array("Welded brick size [x, y] in studs (default [2, 2])", integer("Studs", 1)), false),
                    ]),
                ),
                true,
            ),
            ("symmetric", boolean("Make the body the same on both sides of the X = 0 plane, grid centred on it (default false)"), false),
            ("height_plates", integer("Model height in plates", 1), false),
            ("height_mm", number_in("Model height in mm", 1.0, 100000.0), false),
            ("width_studs", integer("Model width in studs (the larger of X and Y)", 1), false),
            ("scale", number_in("Factor over the model's current size (default 1)", 0.001, 1000.0), false),
            ("size", one_of("Brick size (default standard)", &["standard", "double"]), false),
        ])
    },
    effect: Effect::Write,
    run: mixed,
};

fn mixed(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    need_model(ctx)?;
    let mut job = make_job(args)?;
    let sys = job["grid"]["system"].clone();
    let mut scale = args["scale"].as_f64().unwrap_or(1.0);
    if let Some(t) = target(args)? {
        scale = ctx.call("bricks_fit_scale", json!({ "system": sys, "target": t }))?.as_f64().unwrap_or(1.0);
    }
    let o = ctx.call("bricks_best_offset", json!({ "system": sys, "scale": scale }))?;
    set(&mut job, &["grid", "offset"], o);
    let folder = args["folder"].as_str().ok_or_else(|| Fail::new("`folder` is required"))?;
    let r = ctx.call("bricks_mixed_split", json!({ "job": job, "scale": scale, "specials": args["specials"], "folder": folder, "symmetric": arg_bool(args, "symmetric").unwrap_or(false) }))?;
    let mut lines = vec![format!("Body: {} (plan it with scale 1 and offset {}).", r["body"].as_str().unwrap_or(""), r["offset"])];
    for (p, d) in r["specials"].as_array().into_iter().flatten().zip(r["sizes"].as_array().into_iter().flatten()) {
        lines.push(format!("  {}: {}", p.as_str().unwrap_or(""), dims(d)));
    }
    Ok(Output::new(lines.join("\n"), r))
}

const PARTS_CSV: Tool = Tool {
    name: "print_bricks_parts_csv",
    title: "Save the parts list as CSV",
    description: "After `print_bricks_plan`: writes the parts list of the brick model to a CSV file. Will not replace \
a file without `overwrite: true`. Example: {\"path\": \"/home/me/print/parts.csv\"}.",
    input: || object(&[("path", string("Absolute path of the .csv file"), true), ("overwrite", boolean("Replace the file if it exists (default false)"), false)]),
    effect: Effect::Write,
    run: parts_csv,
};

fn parts_csv(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let path = output_path(args)?;
    let n = ctx.call("bricks_parts_csv", json!({ "path": path.to_string_lossy() })).map_err(|e| e.hint(PLAN_FIRST))?;
    Ok(Output::new(format!("Wrote {} lines to {}.", n, path.display()), json!({ "path": path.to_string_lossy(), "lines": n })))
}

const BOOKLET: Tool = Tool {
    name: "print_bricks_booklet",
    title: "Save the building instructions as PDF",
    description: "After `print_bricks_plan`: writes the building instructions like those of a boxed set: cover with the \
finished model, the parts list with a drawing of each piece and how many, and one page per step with the new pieces \
in full colour over the model so far. `max_pieces` is the new pieces per step (default: whatever keeps it near 60 \
pages). Will not replace a file without `overwrite: true`. Example: {\"path\": \"/home/me/print/elephant.pdf\", \
\"title\": \"Elephant\"}.",
    input: || {
        object(&[
            ("path", string("Absolute path of the .pdf file"), true),
            ("title", string("Title on the cover"), false),
            ("max_pieces", integer("New pieces per step", 1), false),
            ("overwrite", boolean("Replace the file if it exists (default false)"), false),
        ])
    },
    effect: Effect::Write,
    run: booklet,
};

fn booklet(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let path = output_path(args)?;
    let text = json!({ "title": args["title"].as_str().unwrap_or("Brick model"), "step": "Step", "parts": "Parts", "pieces": "pieces", "custom": "custom" });
    let n = ctx
        .call("bricks_booklet", json!({ "path": path.to_string_lossy(), "text": text, "maxPieces": args.get("max_pieces").cloned().unwrap_or(Value::Null) }))
        .map_err(|e| e.hint(PLAN_FIRST))?;
    Ok(Output::new(format!("Wrote {} pages to {}.", n, path.display()), json!({ "path": path.to_string_lossy(), "pages": n })))
}

// ─── Pasos ──────────────────────────────────────────────────────────────────

const STEPS: Tool = Tool {
    name: "print_bricks_steps",
    title: "Assembly steps",
    description: "After `print_bricks_plan`: the assembly order, bottom to top, in steps of at most `max_pieces` new \
pieces each (default 6): layer, piece numbers (the same as in the pieces and the parts list) and how many are placed \
so far. Example: {\"max_pieces\": 8}.",
    input: || object(&[("max_pieces", integer("New pieces per step (default 6)", 1), false)]),
    effect: Effect::Read,
    run: steps,
};

fn steps(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let max = args["max_pieces"].as_u64().unwrap_or(6);
    let r = ctx.call("bricks_steps", json!({ "maxPieces": max })).map_err(|e| e.hint(PLAN_FIRST))?;
    let list = r.as_array().cloned().unwrap_or_default();
    let mut lines = vec![format!("{} steps.", list.len())];
    for s in list.iter().take(40) {
        let ids: Vec<String> = s["pieces"].as_array().into_iter().flatten().map(|p| p.to_string()).collect();
        lines.push(format!("  Step {} (layer {}): pieces {}", s["number"], s["layer"], ids.join(", ")));
    }
    if list.len() > 40 {
        lines.push(format!("  ... {} more steps in the data", list.len() - 40));
    }
    Ok(Output::new(lines.join("\n"), json!({ "steps": list })))
}

// ─── Placas ─────────────────────────────────────────────────────────────────

const PLATES: Tool = Tool {
    name: "print_bricks_plates",
    title: "Choose which brick pieces to print",
    description: "After `print_bricks_build`: sets the pieces to print, replacing the current ones. By default all of \
them (standard bricks and shell); `shell_only: true` leaves just the custom shell pieces (when the standard bricks are \
bought). This only chooses; `print_plates` then arranges them on beds and writes the files. Example: \
{\"shell_only\": true}.",
    input: || object(&[("shell_only", boolean("Only the custom shell pieces (default false = everything)"), false)]),
    effect: Effect::Model,
    run: plates,
};

fn plates(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let shell_only = arg_bool(args, "shell_only") == Some(true);
    let r = ctx.call("bricks_plates", json!({ "includeStandard": !shell_only })).map_err(|e| e.hint("run `print_bricks_build` first"))?;
    let text = format!(
        "{} pieces ready to print{}. Next: `print_plates` {{\"path\": \"/abs/plate.3mf\"}}.",
        r["piece_count"],
        if shell_only { " (shell only)" } else { "" }
    );
    Ok(Output::new(text, r))
}

// ─── Encaje ─────────────────────────────────────────────────────────────────

const FIT_STRIP: Tool = Tool {
    name: "print_bricks_fit_strip",
    title: "Fit test strip",
    description: "Before printing a big brick model: a short strip of test pieces with the stud hole at different \
clearances, numbered. Print it, try the numbered positions on a standard brick and note the one that holds firmly but \
comes off by hand; then `print_bricks_fit_save` with that number. Returns the table position to clearance (mm) and, \
unless `table_only`, replaces the current pieces with the strip (print it with `print_plates`). `resin` uses the finer \
resin range. Same `size` as the model. Example: {\"size\": \"double\"}.",
    input: || {
        let mut props = system_props();
        props.push(("resin", boolean("Resin range (default false = filament)"), false));
        props.push(("table_only", boolean("Only return the table; do not make the pieces (default false)"), false));
        object(&props)
    },
    effect: Effect::Model,
    run: fit_strip,
};

fn fit_strip(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let sys = serde_json::to_value(system(args)?).map_err(|e| Fail::new(e.to_string()))?;
    let add = arg_bool(args, "table_only") != Some(true);
    let r = ctx.call("bricks_fit_strip", json!({ "system": sys, "resin": arg_bool(args, "resin") == Some(true), "add": add }))?;
    let mut lines = vec!["Position -> stud clearance (mm):".to_string()];
    let mut table = Vec::new();
    for p in r["positions"].as_array().into_iter().flatten() {
        let (i, c) = (p[0].as_u64().unwrap_or(0), p[1].as_f64().unwrap_or(0.0));
        lines.push(format!("  {i}: {}", num(c)));
        table.push(json!({ "position": i, "clearance_mm": c }));
    }
    if add {
        lines.push(format!("{} pieces added: print them with `print_plates`.", r["pieces"]["piece_count"]));
    }
    lines.push("Then `print_bricks_fit_save` with the position that fits best.".into());
    let mut data = r.clone();
    data["table"] = json!(table);
    Ok(Output::new(lines.join("\n"), data))
}

const FIT_SAVE: Tool = Tool {
    name: "print_bricks_fit_save",
    title: "Register which strip position fit",
    description: "Tells which position of the fit test strip fit (see `print_bricks_fit_strip`) and returns the fit \
settings it gives (stud clearance and hole compensation). With `printer` and `filament` the value is also saved as the \
\"brick fit\" of that printer and filament (like `calibration_save`; only when the user confirmed the position). To use \
it in a model, pass the returned `stud_clearance` to `print_bricks_plan`. `size`/`resin` must match the strip. \
`hole_comp` overrides the hole compensation. Example: {\"position\": 4, \"printer\": \"K1-436A\", \"filament\": \"PETG\"}.",
    input: || {
        let mut props = system_props();
        props.extend([
            ("position", integer("Number of the position that fit", 1), true),
            ("resin", boolean("The strip was the resin one (default false)"), false),
            ("hole_comp", number_in("Hole compensation in mm (default the one of the fit)", -1.0, 1.0), false),
            ("printer", string("Physical printer (name or address) to save the fit for"), false),
            ("filament", string("Filament profile to save the fit for"), false),
        ]);
        object(&props)
    },
    effect: Effect::Write,
    run: fit_save,
};

fn fit_save(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let sys = serde_json::to_value(system(args)?).map_err(|e| Fail::new(e.to_string()))?;
    let printer = arg_str(args, "printer").unwrap_or("").trim().to_string();
    let filament = arg_str(args, "filament").unwrap_or("").trim().to_string();
    if printer.is_empty() != filament.is_empty() {
        return Err(Fail::new("to save the fit give both `printer` and `filament`"));
    }
    let target = (!printer.is_empty()).then(|| {
        let w = printer.to_lowercase();
        let list = saved(ctx);
        let found = list.iter().find(|p| p["name"].as_str().is_some_and(|n| n.to_lowercase() == w) || p["address"].as_str() == Some(printer.as_str()));
        let name = found.and_then(|p| p["name"].as_str()).unwrap_or(&printer).to_string();
        let id = found.and_then(|p| p["id"].as_str()).filter(|i| !i.is_empty()).unwrap_or(&name).to_string();
        CalTarget { printer_id: id, printer_name: name, machine: String::new(), filament, nozzle: None }
    });
    let r = ctx.call(
        "bricks_solve_fit",
        json!({ "system": sys, "resin": arg_bool(args, "resin") == Some(true), "chosen": args["position"], "holeComp": args.get("hole_comp").cloned().unwrap_or(Value::Null), "target": target }),
    )?;
    let fit = &r["fit"];
    let mut text = format!(
        "Fit from position {}: stud clearance {} mm, hole compensation {} mm.",
        args["position"],
        num(fit["stud_clearance"].as_f64().unwrap_or(0.0)),
        num(fit["hole_comp"].as_f64().unwrap_or(0.0))
    );
    if r["saved"] == true {
        text += " Saved for that printer and filament.";
    } else if target.is_some() {
        text += " It could not be saved for that printer.";
    }
    text += " Use it with `print_bricks_plan` {\"stud_clearance\": ...}.";
    Ok(Output::new(text, r))
}

// ─── Retocar piezas ─────────────────────────────────────────────────────────

const PIECE_OPEN: Tool = Tool {
    name: "print_bricks_piece_open",
    title: "Open a brick piece to touch it up",
    description: "After `print_bricks_plan` (and `print_bricks_build` to see the real shell shape): opens piece number \
`piece` in a new design tab so it can be edited with the design tools (sketches, cuts, holes...). A standard brick \
arrives as the library brick with its measures and the model's fit; a shell piece arrives as a mesh to design over. \
Both sit in their place of the model (mm, Z up). Piece numbers come from `print_bricks_parts` and `print_bricks_steps`. \
Returns the `tab` id (use it with `cad_tab_activate`, then the design tools) and what the piece is. When done, give it \
back with `print_bricks_piece_return`. Example: {\"piece\": 12}.",
    input: || object(&[("piece", integer("Piece number", 1), true), ("tab", integer("A design tab already opened for this piece (to reuse it)", 0), false)]),
    effect: Effect::Change,
    run: piece_open,
};

fn piece_number(args: &Value) -> Result<u32, Fail> {
    args["piece"].as_u64().map(|n| n as u32).ok_or_else(|| Fail::new("`piece` is the piece number (from `print_bricks_parts`)"))
}

fn piece_open(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let id = piece_number(args)?;
    let r = ctx.call("bricks_open_piece", json!({ "id": id, "known": args.get("tab") })).map_err(|e| e.hint(PLAN_FIRST))?;
    let what = if r["interior"].is_null() { "a shell piece (mesh)" } else { "a standard brick (library part)" };
    let text = format!(
        "Piece {id} is open in design tab {} as {what}. Edit it with the design tools, then `print_bricks_piece_return` {{\"piece\": {id}, \"tab\": {}}}.",
        r["tab"], r["tab"]
    );
    Ok(Output::new(text, json!({ "piece": id, "tab": r["tab"], "name": r["name"], "standard": !r["interior"].is_null() })))
}

const PIECE_RETURN: Tool = Tool {
    name: "print_bricks_piece_return",
    title: "Give a touched-up piece back to the brick model",
    description: "Gives back the piece opened with `print_bricks_piece_open` (design tab `tab`): checks that it does not \
overlap its neighbors and that it keeps its studs and sockets, then pins it: the model uses this shape and it is not \
rebuilt when the settings change. The model is split again with the same size, so the pieces made before are dropped: \
run `print_bricks_build` again. Reports the fit warnings (they do not stop the pin). `print_bricks_piece_release` \
undoes it. Example: {\"piece\": 12, \"tab\": 3}.",
    input: || object(&[("piece", integer("Piece number", 1), true), ("tab", integer("Design tab id returned by `print_bricks_piece_open`", 0), true)]),
    effect: Effect::Change,
    run: piece_return,
};

fn piece_return(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let id = piece_number(args)?;
    let tab = args["tab"].as_u64().ok_or_else(|| Fail::new("`tab` is the design tab id from `print_bricks_piece_open`"))?;
    let r = ctx.call("bricks_fix_piece", json!({ "id": id, "tab": tab })).map_err(|e| e.hint(PLAN_FIRST))?;
    let warnings: Vec<String> = r["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    let mut lines = vec![format!("Piece {id} pinned.")];
    if warnings.is_empty() {
        lines.push("It fits with its neighbors.".into());
    } else {
        lines.push("Fit warnings:".into());
        lines.extend(warnings.iter().map(|w| format!("  - {w}")));
    }
    lines.push("Next: `print_bricks_build` to make the pieces with the touched-up one.".into());
    Ok(Output::new(lines.join("\n"), json!({ "piece": id, "warnings": warnings, "check": r["check"] })))
}

const PIECE_RELEASE: Tool = Tool {
    name: "print_bricks_piece_release",
    title: "Release a pinned brick piece",
    description: "Releases piece `piece` that was pinned (touched up and given back): it is built again by itself with \
the model's settings and the touched-up shape is no longer used (its design tab stays). The model is split again with \
the same size: run `print_bricks_build` again. Example: {\"piece\": 12}.",
    input: || object(&[("piece", integer("Piece number", 1), true)]),
    effect: Effect::Change,
    run: piece_release,
};

fn piece_release(ctx: &Ctx, args: &Value) -> Result<Output, Fail> {
    let id = piece_number(args)?;
    let r = ctx.call("bricks_release_piece", json!({ "id": id })).map_err(|e| e.hint(PLAN_FIRST))?;
    Ok(Output::new(
        format!("Piece {id} released: {} standard and {} shell pieces now. Run `print_bricks_build` again.", r["interior_pieces"], r["shell_pieces"]),
        r,
    ))
}
