//! Ladrillos (PLAN_LADRILLOS L7): convertir el objeto en un modelo armable
//!
//! La lógica vive en `pinocchio_print3d` (módulo `bricks`, Y arriba, milímetros). Aquí se toma la
//! malla del objeto activo (unidades de la escena, Y arriba), se escala a milímetros y se guarda el
//! reparto en piezas en el estado de la sesión. «Crear ladrillos» deja las piezas como piezas de
//! Fabricar (igual que Articulados), así que las placas, la vista de piezas y el laminador las usan.

use std::collections::HashMap;

use crate::commands::{PieceInfo, SubdivideResultInfo, in_background, mesh_to_scene, mm_per_unit, scene_mesh_data};
use crate::state::AppState;
use pinocchio_math::Vector3;
use pinocchio_mesh::Mesh;
use pinocchio_print3d::{self as p3d, BrickFit, BrickModel, BrickPiece, BrickPlanned, BrickShape, BrickSystem, CellPos};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

/// Lo que se guarda de la sesión: el objeto escalado, sus ajustes y el reparto en piezas
pub struct BricksState {
    pub job: p3d::BrickJob,
    /// Milímetros por unidad de la escena
    pub k: f64,
    /// La malla del objeto ya escalada (mm, Y arriba)
    pub mesh_mm: Mesh,
    pub planned: BrickPlanned,
    /// El modelo con la cáscara ya construida (después de «Crear ladrillos»)
    pub model: Option<BrickModel>,
}

fn scaled_mesh(state: &AppState, scale: f64) -> Result<(Mesh, f64), String> {
    let k = mm_per_unit(state);
    let guard = state.mesh.lock().unwrap();
    let mesh = guard.as_ref().ok_or("No hay malla cargada")?;
    let mut out = mesh.clone();
    let f = k * scale.max(1e-9);
    for v in &mut out.vertices {
        v.position *= f;
    }
    Ok((out, k))
}

// ═══════════════════════════════════════════════════════════════════════════
// REJILLA: AYUDAS
// ═══════════════════════════════════════════════════════════════════════════

/// Factor de escala que hace que el objeto mida lo pedido (alto en placas, en mm o ancho en botones)
#[tauri::command]
pub async fn bricks_fit_scale(app: AppHandle, system: BrickSystem, target: p3d::GridTarget) -> Result<f64, String> {
    in_background(app, move |state| {
        let (mesh, _) = scaled_mesh(state, 1.0)?;
        Ok(p3d::fit_scale(&mesh, &system, target))
    })
    .await
}

/// El corrimiento (0 o medio botón en X y Z) que deja la rejilla más justa con la forma
#[tauri::command]
pub async fn bricks_best_offset(app: AppHandle, system: BrickSystem, scale: f64) -> Result<[f64; 2], String> {
    in_background(app, move |state| {
        let (mesh, _) = scaled_mesh(state, scale)?;
        Ok(p3d::best_offset(&mesh, &system))
    })
    .await
}

// ═══════════════════════════════════════════════════════════════════════════
// VISTA PREVIA (PLAN)
// ═══════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize)]
pub struct ColorCount {
    pub name: String,
    pub rgb: [u8; 3],
    pub pieces: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanSummary {
    pub grid: p3d::GridStats,
    pub layout: p3d::LayoutReport,
    pub interior_pieces: usize,
    pub shell_pieces: usize,
    /// Piezas de la cáscara con poco agarre (van pegadas)
    pub loose: Vec<u32>,
    /// Piezas que no se pueden poner bajando en vertical
    pub blocked: Vec<u32>,
    /// Piezas que hubo que partir para poder armar
    pub splits: usize,
    /// Compatible con ladrillos comprados
    pub compatible: bool,
    /// Escala aplicada al objeto
    pub scale: f64,
    /// Piezas de la cáscara por color de la paleta (vacío sin colores)
    pub colors: Vec<ColorCount>,
    pub notes: Vec<String>,
}

fn summarize(planned: &BrickPlanned, job: &p3d::BrickJob, scale: f64) -> PlanSummary {
    let mut notes = Vec::new();
    let mut colors = Vec::new();
    if !job.palette.colors.is_empty() {
        if planned.piece_colors.is_empty() {
            notes.push("Los colores del objeto todavía no se leen: la cáscara sale sin colores. Se pueden pintar piezas a mano.".to_string());
        } else {
            for (i, c) in job.palette.colors.iter().enumerate() {
                let n = planned.piece_colors.iter().filter(|p| p.color == i).count();
                if n > 0 {
                    colors.push(ColorCount { name: c.name.clone(), rgb: c.rgb, pieces: n });
                }
            }
        }
    }
    if !job.grid.system.is_compatible() {
        notes.push("Con esta medida los ladrillos no calzan con los que se compran.".to_string());
    }
    PlanSummary {
        grid: p3d::grid_stats(&planned.grid),
        layout: planned.layout.clone(),
        interior_pieces: planned.interior.len(),
        shell_pieces: planned.plan.pieces.len(),
        loose: planned.plan.loose.clone(),
        blocked: planned.plan.blocked.clone(),
        splits: planned.plan.splits,
        compatible: job.grid.system.is_compatible(),
        scale,
        colors,
        notes,
    }
}

/// Reparte el objeto activo en piezas (rápido: sin darle forma a la cáscara) y guarda el reparto
#[tauri::command]
pub async fn bricks_plan(app: AppHandle, job: p3d::BrickJob, scale: f64) -> Result<PlanSummary, String> {
    in_background(app, move |state| {
        let (mesh, k) = scaled_mesh(state, scale)?;
        let planned = p3d::plan_bricks(&mesh, None, &job).map_err(|e| e.to_string())?;
        let summary = summarize(&planned, &job, scale);
        *state.bricks.lock().unwrap() = Some(BricksState { job, k, mesh_mm: mesh, planned, model: None });
        Ok(summary)
    })
    .await
}

fn with_state<T>(state: &AppState, f: impl FnOnce(&BricksState) -> Result<T, String>) -> Result<T, String> {
    let guard = state.bricks.lock().unwrap();
    f(guard.as_ref().ok_or("Primero haz la vista previa de los ladrillos")?)
}

/// Lo que se ve de la vista previa
#[derive(Debug, Clone, Deserialize)]
pub struct ViewOptions {
    pub interior: bool,
    pub shell: bool,
    /// Hasta qué capa (de placas) se dibuja; `None` = todas
    #[serde(default)]
    pub max_layer: Option<i32>,
    /// Piezas que se resaltan (el paso de armado)
    #[serde(default)]
    pub highlight: Vec<u32>,
}

/// Seis tonos para distinguir las piezas de la cáscara sin colores
const SHELL_TONES: [[u8; 3]; 6] = [[226, 130, 98], [226, 178, 84], [150, 200, 110], [96, 190, 190], [120, 150, 225], [190, 130, 220]];
const INTERIOR_TONE: [u8; 3] = [118, 128, 148];
const HIGHLIGHT: [u8; 3] = [255, 140, 20];
const BLOCKED_TONE: [u8; 3] = [214, 60, 60];
const LOOSE_TONE: [u8; 3] = [236, 200, 40];

type Group = (Vec<Vector3>, Vec<[usize; 3]>);

fn push_face(group: &mut Group, lo: [f64; 3], size: [f64; 3], axis: usize, sign: i32, inv_k: f64) {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut base = lo;
    if sign > 0 {
        base[axis] += size[axis];
    }
    let mut p = [base; 4];
    p[1][u] += size[u];
    p[2][u] += size[u];
    p[2][v] += size[v];
    p[3][v] += size[v];
    let n = group.0.len();
    for q in p {
        group.0.push(Vector3::new(q[0] * inv_k, q[1] * inv_k, q[2] * inv_k));
    }
    if sign > 0 {
        group.1.push([n, n + 1, n + 2]);
        group.1.push([n, n + 2, n + 3]);
    } else {
        group.1.push([n, n + 2, n + 1]);
        group.1.push([n, n + 3, n + 2]);
    }
}

fn preview_bytes(state: &AppState, opts: &ViewOptions) -> Result<Vec<u8>, String> {
    with_state(state, |st| {
        let planned = &st.planned;
        let job = &st.job;
        let inv_k = 1.0 / st.k;
        let cs = planned.grid.system.cell_size();
        let layer_ok = |c: &CellPos| opts.max_layer.is_none_or(|m| c[1] <= m);
        let highlight: std::collections::HashSet<u32> = opts.highlight.iter().copied().collect();
        // Qué pieza ocupa cada celda dibujada y de qué color es
        let mut owner: HashMap<CellPos, u32> = HashMap::new();
        let mut tone: HashMap<u32, [u8; 3]> = HashMap::new();
        if opts.interior {
            let rgb = if job.palette.colors.is_empty() { INTERIOR_TONE } else { job.interior_color };
            for p in &planned.interior {
                for c in p.cells().filter(layer_ok) {
                    owner.insert(c, p.id);
                }
                tone.insert(p.id, if highlight.contains(&p.id) { HIGHLIGHT } else { rgb });
            }
        }
        if opts.shell {
            let by_color: HashMap<u32, usize> = planned.piece_colors.iter().map(|c| (c.id, c.color)).collect();
            for (i, d) in planned.plan.pieces.iter().enumerate() {
                for c in d.cells.iter().chain(&d.slivers).copied().filter(layer_ok) {
                    owner.insert(c, d.id);
                }
                let base = by_color
                    .get(&d.id)
                    .and_then(|&ci| job.palette.colors.get(ci))
                    .map(|c| c.rgb)
                    .unwrap_or(SHELL_TONES[i % SHELL_TONES.len()]);
                let rgb = if highlight.contains(&d.id) {
                    HIGHLIGHT
                } else if planned.plan.blocked.contains(&d.id) {
                    BLOCKED_TONE
                } else if planned.plan.loose.contains(&d.id) {
                    LOOSE_TONE
                } else {
                    base
                };
                tone.insert(d.id, rgb);
            }
        }
        if owner.is_empty() {
            return Err("No hay nada que mostrar".into());
        }
        let mut groups: HashMap<[u8; 3], Group> = HashMap::new();
        for (&cell, &id) in &owner {
            let m = planned.grid.cell_min(cell);
            let lo = [m.x(), m.y(), m.z()];
            let group = groups.entry(tone[&id]).or_default();
            for axis in 0..3 {
                for sign in [-1, 1] {
                    let mut n = cell;
                    n[axis] += sign;
                    if owner.get(&n) != Some(&id) {
                        push_face(group, lo, cs, axis, sign, inv_k);
                    }
                }
            }
        }
        let base = state.scene.lock().unwrap().clone();
        let mut scene = converter_scene::Scene::new();
        if let Some(b) = &base {
            scene.meters_per_unit = b.meters_per_unit;
            scene.y_up = b.y_up;
        }
        let mut keys: Vec<[u8; 3]> = groups.keys().copied().collect();
        keys.sort_unstable();
        for (i, key) in keys.into_iter().enumerate() {
            let (pos, idx) = &groups[&key];
            let mesh = Mesh::from_triangles(pos, idx);
            let name = format!("ladrillos_{i}");
            let mut part = mesh_to_scene(&mesh, &name, None);
            for m in &mut part.meshes {
                for p in &mut m.primitives {
                    p.material = Some(i);
                }
            }
            scene.materials.push(converter_scene::Material { name, base_color_factor: [key[0] as f32 / 255.0, key[1] as f32 / 255.0, key[2] as f32 / 255.0, 1.0], ..Default::default() });
            scene.merge(part);
        }
        Ok(scene_mesh_data(&scene).to_bytes())
    })
}

/// La vista previa para el visor (en la escena): interior y cáscara por piezas, con color
#[tauri::command]
pub async fn bricks_view(app: AppHandle, options: ViewOptions) -> Result<tauri::ipc::Response, String> {
    in_background(app, move |state| preview_bytes(state, &options).map(tauri::ipc::Response::new)).await
}

// ═══════════════════════════════════════════════════════════════════════════
// CREAR
// ═══════════════════════════════════════════════════════════════════════════

/// Malla `m` con cada punto pasado por `f` (la orientación de las caras se conserva)
fn remap(m: &Mesh, f: impl Fn(Vector3) -> Vector3) -> Mesh {
    let pos: Vec<Vector3> = m.vertices.iter().map(|v| f(v.position)).collect();
    let mut idx = Vec::with_capacity(m.faces.len());
    for &e0 in &m.faces {
        let e1 = m.edges[e0].next;
        let e2 = m.edges[e1].next;
        idx.push([m.edges[e0].vertex, m.edges[e1].vertex, m.edges[e2].vertex]);
    }
    Mesh::from_triangles(&pos, &idx)
}

/// El ladrillo estándar en su celda del modelo (girado `turns` cuartos de vuelta), en la escena
fn placed_brick(base: &Mesh, p: &BrickPiece, system: &BrickSystem, grid: &p3d::BrickGrid, inv_k: f64) -> Mesh {
    let sx = p.shape.studs[0] as f64 * system.pitch;
    let sz = p.shape.studs[1] as f64 * system.pitch;
    let o = grid.cell_min(p.cell);
    remap(base, |q| {
        let (x, z) = match p.turns % 4 {
            0 => (q.x(), q.z()),
            1 => (q.z(), sx - q.x()),
            2 => (sx - q.x(), sz - q.z()),
            _ => (sz - q.z(), q.x()),
        };
        Vector3::new((o.x() + x) * inv_k, (o.y() + q.y()) * inv_k, (o.z() + z) * inv_k)
    })
}

/// Las piezas del modelo como piezas de Fabricar (escena, Y arriba), numeradas con su número de armado
fn build_pieces(model: &BrickModel, fit: &BrickFit, k: f64, standard: bool, shell: bool) -> Result<Vec<p3d::LabeledPiece>, String> {
    let inv_k = 1.0 / k;
    let mut out: Vec<p3d::LabeledPiece> = Vec::new();
    let mut add = |label: String, mesh: Mesh| {
        let c = p3d::compute_bounding_box(&mesh).center();
        out.push(p3d::LabeledPiece { mesh, id: 0, label, original_position: [c.x(), c.y(), c.z()], neighbors: Vec::new() });
    };
    if standard {
        let mut cache: HashMap<BrickShape, Mesh> = HashMap::new();
        for p in &model.interior {
            if !cache.contains_key(&p.shape) {
                cache.insert(p.shape, p3d::brick_mesh(&model.grid.system, &p.shape, fit).map_err(|e| e.to_string())?);
            }
            add(format!("{} {}", p.id, p.shape.label()), placed_brick(&cache[&p.shape], p, &model.grid.system, &model.grid, inv_k));
        }
    }
    if shell {
        for p in &model.shell {
            if p.mesh.vertices.is_empty() {
                continue;
            }
            add(format!("{} cáscara", p.id), remap(&p.mesh, |q| q * inv_k));
        }
    }
    out.sort_by_key(|p| p.label.split(' ').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX));
    for (i, p) in out.iter_mut().enumerate() {
        p.id = i;
    }
    Ok(out)
}

/// Deja las piezas en el estado como las de Fabricar; los ladrillos estándar van con los botones arriba
fn install_pieces(state: &AppState, pieces: Vec<p3d::LabeledPiece>) -> SubdivideResultInfo {
    let k = mm_per_unit(state);
    let infos: Vec<PieceInfo> = pieces
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let d = p3d::compute_bounding_box(&p.mesh).dimensions();
            PieceInfo { index: i, label: p.label.clone(), vertex_count: p.mesh.num_vertices(), face_count: p.mesh.num_faces(), dimensions: [d[0] * k, d[1] * k, d[2] * k] }
        })
        .collect();
    // Los botones de un ladrillo estándar van hacia arriba (Z arriba al imprimir); la cáscara se orienta sola
    let ups = pieces.iter().map(|p| (!p.label.ends_with("cáscara")).then_some([0.0, 0.0, 1.0])).collect();
    *state.articulated_rig.lock().unwrap() = Some(crate::articulated::ArticulatedRig::only_ups(&pieces, ups));
    *state.print3d_pieces_plain.lock().unwrap() = Some(pieces.clone());
    *state.print3d_pieces.lock().unwrap() = Some(pieces);
    SubdivideResultInfo { piece_count: infos.len(), pieces: infos }
}

#[derive(Debug, Clone, Serialize)]
pub struct BuildResult {
    #[serde(flatten)]
    pub pieces: SubdivideResultInfo,
    pub report: p3d::ShellReport,
    pub colors: Vec<p3d::ColorUsage>,
    pub notes: Vec<String>,
}

/// Da forma a la cáscara y deja todas las piezas (ladrillos estándar y de cáscara) como piezas de Fabricar
#[tauri::command]
pub async fn bricks_build(app: AppHandle) -> Result<BuildResult, String> {
    in_background(app, move |state| {
        let (mesh, planned, job, k) = with_state(state, |st| Ok((st.mesh_mm.clone(), st.planned.clone(), st.job.clone(), st.k)))?;
        let (model, report) = p3d::build_bricks(&mesh, &planned, &job).map_err(|e| e.to_string())?;
        let mut notes = Vec::new();
        if report.empty > 0 {
            notes.push(format!("{} piezas de la cáscara quedaron sin material", report.empty));
        }
        if !report.blocked.is_empty() {
            notes.push(format!("{} piezas no entran bajando en vertical", report.blocked.len()));
        }
        if !report.fragmented.is_empty() {
            notes.push(format!("{} piezas de la cáscara salieron en más de un pedazo", report.fragmented.len()));
        }
        let colors = if job.palette.colors.is_empty() { Vec::new() } else { p3d::color_usage(&model, &job.palette) };
        let pieces = build_pieces(&model, &job.fit, k, true, true)?;
        let info = install_pieces(state, pieces);
        if let Some(st) = state.bricks.lock().unwrap().as_mut() {
            st.model = Some(model);
        }
        Ok(BuildResult { pieces: info, report, colors, notes })
    })
    .await
}

/// Cambia las piezas de Fabricar para imprimir: con o sin los ladrillos estándar (si se compran, solo la cáscara)
#[tauri::command]
pub async fn bricks_plates(app: AppHandle, include_standard: bool) -> Result<SubdivideResultInfo, String> {
    in_background(app, move |state| {
        let (model, fit, k) = with_state(state, |st| Ok((st.model.clone().ok_or("Primero crea los ladrillos")?, st.job.fit, st.k)))?;
        let pieces = build_pieces(&model, &fit, k, include_standard, true)?;
        if pieces.is_empty() {
            return Err("No hay piezas para imprimir".into());
        }
        Ok(install_pieces(state, pieces))
    })
    .await
}

// ═══════════════════════════════════════════════════════════════════════════
// SALIDA: LISTA Y PASOS
// ═══════════════════════════════════════════════════════════════════════════

/// El modelo para las listas: el construido o, si aún no se crea, el reparto sin la forma de la cáscara
fn model_for_lists(st: &BricksState) -> BrickModel {
    if let Some(m) = &st.model {
        return m.clone();
    }
    let shell = st
        .planned
        .plan
        .pieces
        .iter()
        .map(|d| p3d::ShellPiece { id: d.id, cells: d.cells.iter().chain(&d.slivers).copied().collect(), mesh: Mesh::new(), color: None, locked: false })
        .collect();
    let mut model = BrickModel { grid: st.planned.grid.clone(), interior: st.planned.interior.clone(), shell };
    if !st.job.palette.colors.is_empty() {
        p3d::apply_colors_with(&mut model, &st.planned.piece_colors, &st.job.palette, st.job.interior_color, &st.job.overrides);
    }
    model
}

#[derive(Debug, Clone, Serialize)]
pub struct PartsView {
    pub lines: Vec<p3d::PartLine>,
    pub summary: p3d::PartsSummary,
    pub colors: Vec<p3d::ColorUsage>,
}

/// Lista de piezas: cuántas de cada tipo y color, las estándar aparte de las propias
#[tauri::command]
pub async fn bricks_parts(app: AppHandle) -> Result<PartsView, String> {
    in_background(app, move |state| {
        with_state(state, |st| {
            let model = model_for_lists(st);
            let lines = p3d::parts_list(&model);
            let summary = p3d::parts_summary(&lines);
            let colors = if st.job.palette.colors.is_empty() { Vec::new() } else { p3d::color_usage(&model, &st.job.palette) };
            Ok(PartsView { lines, summary, colors })
        })
    })
    .await
}

/// Guarda la lista de piezas como CSV
#[tauri::command]
pub async fn bricks_parts_csv(app: AppHandle, path: String) -> Result<usize, String> {
    in_background(app, move |state| {
        let (csv, n) = with_state(state, |st| {
            let lines = p3d::parts_list(&model_for_lists(st));
            Ok((p3d::parts_csv(&lines), lines.len()))
        })?;
        std::fs::write(&path, csv).map_err(|e| format!("Error guardando la lista: {e}"))?;
        Ok(n)
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
pub struct StepView {
    pub number: usize,
    pub layer: i32,
    pub pieces: Vec<u32>,
    pub so_far: usize,
    /// Caja de las piezas del paso, en la escena
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// Pasos de armado: piezas nuevas por paso (de a `max_pieces`), de abajo hacia arriba
#[tauri::command]
pub async fn bricks_steps(app: AppHandle, max_pieces: usize) -> Result<Vec<StepView>, String> {
    in_background(app, move |state| {
        with_state(state, |st| {
            let model = model_for_lists(st);
            let steps = p3d::build_steps(&model, &st.planned.order, &p3d::StepConfig { max_pieces: max_pieces.max(1) });
            let inv = 1.0 / st.k;
            Ok(steps
                .into_iter()
                .map(|s| {
                    let (lo, hi) = p3d::step_bounds(&model, &s);
                    StepView { number: s.number, layer: s.layer, pieces: s.pieces, so_far: s.so_far, min: lo.map(|v| v * inv), max: hi.map(|v| v * inv) }
                })
                .collect())
        })
    })
    .await
}

// ═══════════════════════════════════════════════════════════════════════════
// ENCAJE: TIRA DE PRUEBA
// ═══════════════════════════════════════════════════════════════════════════

fn strip_config(system: BrickSystem, resin: bool) -> p3d::FitStrip {
    if resin { p3d::FitStrip::resin(system) } else { p3d::FitStrip::range(system, -0.10, 0.05, 7) }
}

#[derive(Debug, Clone, Serialize)]
pub struct StripView {
    /// Número de cada posición y su holgura (mm)
    pub positions: Vec<(usize, f64)>,
    /// Cuántas piezas puso en Fabricar (0 si solo se pidió la tabla)
    pub pieces: Option<SubdivideResultInfo>,
}

/// La tabla de posiciones de la tira de prueba y, con `add`, la tira como piezas de Fabricar
#[tauri::command]
pub async fn bricks_fit_strip(app: AppHandle, system: BrickSystem, resin: bool, add: bool) -> Result<StripView, String> {
    in_background(app, move |state| {
        let cfg = strip_config(system, resin);
        let positions = p3d::fit_strip_labels(&cfg);
        if !add {
            return Ok(StripView { positions, pieces: None });
        }
        let k = mm_per_unit(state);
        let parts = p3d::fit_strip(&cfg).map_err(|e| e.to_string())?;
        let mut pieces = Vec::new();
        for (i, (label, m)) in parts.into_iter().enumerate() {
            let scene = crate::print_prep::from_print_space(&m, k);
            let c = p3d::compute_bounding_box(&scene).center();
            pieces.push(p3d::LabeledPiece { mesh: scene, id: i, label, original_position: [c.x(), c.y(), c.z()], neighbors: Vec::new() });
        }
        // Se imprime como salió: con los botones hacia arriba
        let ups = pieces.iter().map(|_| Some([0.0, 0.0, 1.0])).collect();
        *state.articulated_rig.lock().unwrap() = Some(crate::articulated::ArticulatedRig::only_ups(&pieces, ups));
        let infos = pieces
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let d = p3d::compute_bounding_box(&p.mesh).dimensions();
                PieceInfo { index: i, label: p.label.clone(), vertex_count: p.mesh.num_vertices(), face_count: p.mesh.num_faces(), dimensions: [d[0] * k, d[1] * k, d[2] * k] }
            })
            .collect::<Vec<_>>();
        *state.print3d_pieces_plain.lock().unwrap() = Some(pieces.clone());
        *state.print3d_pieces.lock().unwrap() = Some(pieces);
        Ok(StripView { positions, pieces: Some(SubdivideResultInfo { piece_count: infos.len(), pieces: infos }) })
    })
    .await
}

#[derive(Debug, Clone, Serialize)]
pub struct SolvedFit {
    pub fit: BrickFit,
    /// Quedó guardado como ajuste «Encajes» de la impresora y el filamento
    pub saved: bool,
}

/// El ajuste que sale de la posición de la tira que calzó. Con `target` (impresora + filamento) queda
/// guardado como ajuste «Encajes» en lo calibrado de esa impresora
#[tauri::command]
pub async fn bricks_solve_fit(app: AppHandle, system: BrickSystem, resin: bool, chosen: usize, hole_comp: Option<f64>, target: Option<crate::calibrations::CalTarget>) -> Result<SolvedFit, String> {
    in_background(app, move |_| {
        let cfg = strip_config(system, resin);
        let fit = p3d::solve_fit(&cfg, chosen, hole_comp).map_err(|e| e.to_string())?;
        let saved = match target {
            Some(t) if !t.printer_id.trim().is_empty() && !t.filament.trim().is_empty() => {
                crate::calibrations::set_value(&t, "brick_stud_clearance", fit.stud_clearance, "brick_fit", "").is_ok()
            }
            _ => false,
        };
        Ok(SolvedFit { fit, saved })
    })
    .await
}
