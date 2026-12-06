//! Ladrillos (PLAN_LADRILLOS L7): convertir el objeto en un modelo armable
//!
//! La lógica vive en `pinocchio_print3d` (módulo `bricks`, Y arriba, milímetros). Aquí se toma la
//! malla del objeto activo (unidades de la escena, Y arriba), se escala a milímetros y se guarda el
//! reparto en piezas en el estado de la sesión. «Crear ladrillos» deja las piezas como piezas de
//! Fabricar (igual que Articulados), así que las placas, la vista de piezas y el laminador las usan.
//!
//! Retocar en Diseñar (L9): `bricks_open_piece` abre una pieza en una pestaña de diseño nueva (un
//! ladrillo estándar como pieza de la biblioteca con sus medidas; una de la cáscara como malla) y
//! `bricks_return_piece` revisa cómo calza lo retocado. La malla retocada vive en esa pestaña del
//! proyecto: el `BrickJob` solo guarda su número (`retouched`) y se lee al crear los ladrillos.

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

/// El color de la superficie del objeto, en las mismas medidas que la malla escalada (`f` = mm por
/// unidad × escala): color de vértice × color del material × textura (leída en el centro de cada cara)
fn surface_colors(state: &AppState, f: f64) -> Option<p3d::SurfaceColors> {
    let guard = state.scene.lock().unwrap();
    let scene = guard.as_ref()?;
    let to_linear = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    let to_srgb = |c: f32| (if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }).clamp(0.0, 1.0);
    let mut images: HashMap<usize, Option<image::RgbaImage>> = HashMap::new();
    let (mut positions, mut triangles, mut colors) = (Vec::new(), Vec::new(), Vec::new());
    for prim in scene.world_primitives() {
        let material = prim.material.and_then(|i| scene.materials.get(i));
        let factor = material.map_or([1.0; 4], |m| m.base_color_factor);
        let texture = material.and_then(|m| m.base_color_texture.as_ref()).filter(|t| t.tex_coord_set == 0).and_then(|t| {
            images.entry(t.texture_index).or_insert_with(|| scene.textures.get(t.texture_index).and_then(|x| image::load_from_memory(&x.data).ok()).map(|i| i.to_rgba8())).as_ref()
        });
        let base = positions.len() as u32;
        positions.extend(prim.positions.iter().map(|p| [p[0] as f64 * f, p[1] as f64 * f, p[2] as f64 * f]));
        for t in &prim.triangles {
            let mut rgb = [factor[0], factor[1], factor[2]];
            if let Some(vc) = &prim.colors {
                for (c, out) in rgb.iter_mut().enumerate() {
                    *out *= t.iter().map(|&i| vc[i as usize][c]).sum::<f32>() / 3.0;
                }
            }
            if let (Some(img), Some(uvs)) = (texture, &prim.uvs) {
                let (u, v) = t.iter().fold((0.0, 0.0), |(u, v), &i| (u + uvs[i as usize][0] / 3.0, v + uvs[i as usize][1] / 3.0));
                let px = ((u.rem_euclid(1.0) * img.width() as f32) as u32).min(img.width() - 1);
                let py = ((v.rem_euclid(1.0) * img.height() as f32) as u32).min(img.height() - 1);
                let texel = img.get_pixel(px, py);
                for (c, out) in rgb.iter_mut().enumerate() {
                    *out *= to_linear(texel[c] as f32 / 255.0);
                }
            }
            triangles.push(t.map(|i| i + base));
            colors.push(rgb.map(|c| (to_srgb(c) * 255.0).round() as u8));
        }
    }
    if triangles.is_empty() {
        return None;
    }
    p3d::SurfaceColors::new(positions, triangles, p3d::SurfaceColorData::PerTriangle(colors)).ok()
}

// ═══════════════════════════════════════════════════════════════════════════
// REJILLA: AYUDAS
// ═══════════════════════════════════════════════════════════════════════════

/// Factor de escala que hace que el objeto mida lo pedido (alto en placas, en mm o ancho en botones)
#[tauri::command]
pub async fn bricks_fit_scale(app: AppHandle, system: BrickSystem, target: p3d::GridTarget) -> Result<f64, String> {
    in_background(app, move |state| bricks_fit_scale_impl(state, system, target)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_fit_scale_impl(state: &AppState, system: BrickSystem, target: p3d::GridTarget) -> Result<f64, String> {
    {
        let (mesh, _) = scaled_mesh(state, 1.0)?;
        Ok(p3d::fit_scale(&mesh, &system, target))
    }
}

/// El corrimiento (0 o medio botón en X y Z) que deja la rejilla más justa con la forma
#[tauri::command]
pub async fn bricks_best_offset(app: AppHandle, system: BrickSystem, scale: f64) -> Result<[f64; 2], String> {
    in_background(app, move |state| bricks_best_offset_impl(state, system, scale)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_best_offset_impl(state: &AppState, system: BrickSystem, scale: f64) -> Result<[f64; 2], String> {
    {
        let (mesh, _) = scaled_mesh(state, scale)?;
        Ok(p3d::best_offset(&mesh, &system))
    }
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
    /// Piezas fijadas que esta vez no se usaron (la rejilla cambió)
    pub stale: Vec<u32>,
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
            notes.push("No se pudo leer el color del objeto: la cáscara sale sin colores.".to_string());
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
    if !planned.stale.is_empty() {
        notes.push(format!("{} piezas fijadas ya no calzan con la rejilla: esta vez se armaron solas", planned.stale.len()));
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
        stale: planned.stale.clone(),
        scale,
        colors,
        notes,
    }
}

/// Reparte el objeto activo en piezas (rápido: sin darle forma a la cáscara) y guarda el reparto
#[tauri::command]
pub async fn bricks_plan(app: AppHandle, job: p3d::BrickJob, scale: f64) -> Result<PlanSummary, String> {
    in_background(app, move |state| bricks_plan_impl(state, job, scale)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_plan_impl(state: &AppState, job: p3d::BrickJob, scale: f64) -> Result<PlanSummary, String> {
    {
        let (mesh, k) = scaled_mesh(state, scale)?;
        let surface = if job.palette.colors.is_empty() { None } else { surface_colors(state, k * scale.max(1e-9)) };
        let planned = p3d::plan_bricks(&mesh, surface.as_ref(), &job).map_err(|e| e.to_string())?;
        let summary = summarize(&planned, &job, scale);
        *state.bricks.lock().unwrap() = Some(BricksState { job, k, mesh_mm: mesh, planned, model: None });
        Ok(summary)
    }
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

/// Las piezas del modelo como piezas de Fabricar (escena, Y arriba), numeradas con su número de armado.
/// Los ladrillos del interior que están en `retouched` (mm, en su lugar) salen con esa malla.
fn build_pieces(model: &BrickModel, fit: &BrickFit, k: f64, standard: bool, shell: bool, retouched: &HashMap<u32, Mesh>) -> Result<Vec<p3d::LabeledPiece>, String> {
    let inv_k = 1.0 / k;
    let mut out: Vec<p3d::LabeledPiece> = Vec::new();
    let mut add = |label: String, mesh: Mesh| {
        let c = p3d::compute_bounding_box(&mesh).center();
        out.push(p3d::LabeledPiece { mesh, id: 0, label, original_position: [c.x(), c.y(), c.z()], neighbors: Vec::new() });
    };
    if standard {
        let mut cache: HashMap<BrickShape, Mesh> = HashMap::new();
        for p in &model.interior {
            if let Some(m) = retouched.get(&p.id) {
                add(format!("{} {} retocado", p.id, p.shape.label()), remap(m, |q| q * inv_k));
                continue;
            }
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
    in_background(app, move |state| bricks_build_impl(state)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_build_impl(state: &AppState) -> Result<BuildResult, String> {
    {
        let (mesh, planned, job, k) = with_state(state, |st| Ok((st.mesh_mm.clone(), st.planned.clone(), st.job.clone(), st.k)))?;
        let (retouched, mut notes) = retouched_meshes(state, &job);
        let (model, report) = p3d::build_bricks_with(&mesh, &planned, &job, &retouched).map_err(|e| e.to_string())?;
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
        let pieces = build_pieces(&model, &job.fit, k, true, true, &retouched)?;
        let info = install_pieces(state, pieces);
        if let Some(st) = state.bricks.lock().unwrap().as_mut() {
            st.model = Some(model);
        }
        Ok(BuildResult { pieces: info, report, colors, notes })
    }
}

/// Cambia las piezas de Fabricar para imprimir: con o sin los ladrillos estándar (si se compran, solo la cáscara)
#[tauri::command]
pub async fn bricks_plates(app: AppHandle, include_standard: bool) -> Result<SubdivideResultInfo, String> {
    in_background(app, move |state| bricks_plates_impl(state, include_standard)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_plates_impl(state: &AppState, include_standard: bool) -> Result<SubdivideResultInfo, String> {
    {
        let (model, job, k) = with_state(state, |st| Ok((st.model.clone().ok_or("Primero crea los ladrillos")?, st.job.clone(), st.k)))?;
        let (retouched, _) = retouched_meshes(state, &job);
        let pieces = build_pieces(&model, &job.fit, k, include_standard, true, &retouched)?;
        if pieces.is_empty() {
            return Err("No hay piezas para imprimir".into());
        }
        Ok(install_pieces(state, pieces))
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// RETOCAR EN DISEÑAR (L9)
// ═══════════════════════════════════════════════════════════════════════════

/// Punto de Ladrillos (Y arriba, mm) en Diseñar (Z arriba, mm)
fn to_design(p: [f64; 3]) -> [f64; 3] {
    [p[0], -p[2], p[1]]
}

/// Vértices y triángulos de una malla
fn mesh_arrays(m: &Mesh) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let pos = m.vertices.iter().map(|v| [v.position.x(), v.position.y(), v.position.z()]).collect();
    let tris = m
        .faces
        .iter()
        .map(|&e0| {
            let e1 = m.edges[e0].next;
            let e2 = m.edges[e1].next;
            [m.edges[e0].vertex as u32, m.edges[e1].vertex as u32, m.edges[e2].vertex as u32]
        })
        .collect();
    (pos, tris)
}

/// Un punto del ladrillo (coordenadas de `brick_mesh`) en su lugar del modelo (mm)
fn brick_point(p: &BrickPiece, grid: &p3d::BrickGrid, q: [f64; 3]) -> [f64; 3] {
    let s = &grid.system;
    let (sx, sz) = (p.shape.studs[0] as f64 * s.pitch, p.shape.studs[1] as f64 * s.pitch);
    let (x, z) = match p.turns % 4 {
        0 => (q[0], q[2]),
        1 => (q[2], sx - q[0]),
        2 => (sx - q[0], sz - q[2]),
        _ => (sz - q[2], q[0]),
    };
    let o = grid.cell_min(p.cell);
    [o.x() + x, o.y() + q[1], o.z() + z]
}

/// Las piezas retocadas que siguen fijadas: su malla (mm, en su lugar) leída de su pestaña de
/// Diseñar, y avisos de las que no se pudieron leer (esas se rehacen solas)
fn retouched_meshes(state: &AppState, job: &p3d::BrickJob) -> (HashMap<u32, Mesh>, Vec<String>) {
    let mut out = HashMap::new();
    let mut notes = Vec::new();
    let fixed: std::collections::HashSet<u32> = job.layout.locked.iter().map(|p| p.id).chain(job.shell_locked.iter().map(|p| p.id)).collect();
    for r in job.retouched.iter().filter(|r| fixed.contains(&r.id)) {
        let tab = r.source as cad_model::TabId;
        if !crate::cad::design_tab_exists(state, tab) {
            notes.push(format!("La pestaña de Diseñar de la pieza {} ya no está: la pieza se rehace sola", r.id));
            continue;
        }
        match crate::cad::tab_mesh_y_up(state, tab) {
            Ok(m) if m.num_faces() > 0 => {
                out.insert(r.id, m);
            }
            Ok(_) => notes.push(format!("La pieza {} quedó vacía en Diseñar: se rehace sola", r.id)),
            Err(e) => notes.push(format!("No se pudo leer la pieza {} de Diseñar ({e}): se rehace sola", r.id)),
        }
    }
    (out, notes)
}

/// Una pieza abierta en Diseñar
#[derive(Debug, Clone, Serialize)]
pub struct OpenedPiece {
    /// Pestaña de diseño donde se retoca
    pub tab: cad_model::TabId,
    pub name: String,
    /// La pieza tal como estaba al abrirla (se devuelve con `bricks_return_piece`): un ladrillo del
    /// interior o una pieza de la cáscara
    pub interior: Option<BrickPiece>,
    pub shell: Option<p3d::LockedShell>,
}

/// La pieza de la cáscara `id` ya construida (mm): la de «Crear ladrillos» o, si todavía no se
/// creó, solo esa con el reparto de ahora
fn shell_piece_mesh(st: &BricksState, id: u32) -> Result<Mesh, String> {
    if let Some(p) = st.model.as_ref().and_then(|m| m.shell.iter().find(|p| p.id == id)) {
        return Ok(p.mesh.clone());
    }
    let pl = &st.planned;
    let (pieces, _) = p3d::build_shell_with(&st.mesh_mm, &pl.grid, &pl.interior, &pl.plan, &st.job.fit, &st.job.shell, &HashMap::new(), Some(&[id])).map_err(|e| e.to_string())?;
    pieces.into_iter().next().map(|p| p.mesh).ok_or_else(|| format!("La pieza {id} quedó sin material"))
}

/// Abre una pieza del modelo en Diseñar, en una pestaña nueva (si ya se está retocando en una
/// pestaña que sigue, `known`, abre esa). Un ladrillo estándar llega como la pieza de la biblioteca
/// con sus medidas y el encaje del modelo; una de la cáscara, como malla para diseñar encima.
/// Las dos quedan en su lugar del modelo (mm, Z arriba).
#[tauri::command]
pub async fn bricks_open_piece(app: AppHandle, id: u32, known: Option<cad_model::TabId>) -> Result<OpenedPiece, String> {
    in_background(app, move |state| {
        let (doc, interior, shell) = with_state(state, |st| {
            let pl = &st.planned;
            let mut doc = cad_model::Document::new();
            if let Some(p) = pl.interior.iter().find(|p| p.id == id) {
                let s = &pl.grid.system;
                let q0 = [p.shape.studs[0] as f64 * s.pitch * 0.5, 0.0, p.shape.studs[1] as f64 * s.pitch * 0.5];
                let at = |d: [f64; 3]| to_design(brick_point(p, &pl.grid, [q0[0] + d[0], q0[1] + d[1], q0[2] + d[2]]));
                let o = at([0.0; 3]);
                let (x, z) = (at([1.0, 0.0, 0.0]), at([0.0, 1.0, 0.0]));
                let item = match p.shape.kind {
                    p3d::BrickKind::Block if p.shape.plates == 1 => "brick_plate",
                    p3d::BrickKind::Block => "brick_block",
                    p3d::BrickKind::Tile => "brick_tile",
                    p3d::BrickKind::Slope => "brick_slope",
                    p3d::BrickKind::SlopeInverted => "brick_slope_inverted",
                    p3d::BrickKind::Round => "brick_round",
                    p3d::BrickKind::Corner => "brick_corner",
                };
                let mut part = cad_model::library::LibraryPart::new(item, &format!("{}x{}x{}", p.shape.studs[0], p.shape.studs[1], p.shape.plates));
                part.brick = Some(cad_model::library::bricks::BrickSetup { system: *s, fit: st.job.fit });
                let f = doc.add(cad_model::FeatureKind::Primitive(cad_model::Primitive {
                    shape: cad_model::PrimitiveShape::Library(part.clone()),
                    origin: o,
                    z: [z[0] - o[0], z[1] - o[1], z[2] - o[2]],
                    x: [x[0] - o[0], x[1] - o[1], x[2] - o[2]],
                    op: cad_model::BodyOp::New,
                    link: None,
                    on: None,
                }));
                if let Some(feat) = doc.get_mut(f) {
                    feat.name = cad_model::library::describe(&part);
                }
                return Ok((doc, Some(BrickPiece { locked: true, ..p.clone() }), None));
            }
            let lk = p3d::LockedShell::from_plan(&pl.plan, id).ok_or_else(|| format!("No hay una pieza {id} en el modelo de ladrillos"))?;
            let mesh = shell_piece_mesh(st, id)?;
            let (pos, tris) = mesh_arrays(&mesh);
            let pos: Vec<[f64; 3]> = pos.into_iter().map(to_design).collect();
            let f = doc.add(cad_model::FeatureKind::Import { format: cad_model::ImportFormat::Mesh, data: cad_model::mesh_import_data(&pos, &tris), op: cad_model::BodyOp::New });
            if let Some(feat) = doc.get_mut(f) {
                feat.name = format!("Pieza {id} de la cáscara");
            }
            Ok((doc, None, Some(lk)))
        })?;
        let name = format!("Pieza {id} de ladrillos");
        let tab = match known.filter(|t| crate::cad::design_tab_exists(state, *t)) {
            Some(t) => t,
            None => crate::cad::add_design_tab(state, &name, doc)?,
        };
        Ok(OpenedPiece { tab, name, interior, shell })
    })
    .await
}

/// Cómo calza una pieza retocada al devolverla
#[derive(Debug, Clone, Serialize)]
pub struct ReturnedPiece {
    pub check: p3d::RetouchCheck,
    /// Lo que conviene revisar (no impide fijarla)
    pub warnings: Vec<String>,
}

/// Devuelve una pieza retocada en Diseñar (pestaña `tab`): revisa que no pise a sus vecinas y que
/// conserve sus botones y huecos. `interior` o `shell` es la pieza que dio `bricks_open_piece`.
/// No cambia nada: la interfaz la fija en el `BrickJob` (`layout.locked` o `shell_locked`, y
/// `retouched` con la pestaña).
#[tauri::command]
pub async fn bricks_return_piece(app: AppHandle, tab: cad_model::TabId, interior: Option<BrickPiece>, shell: Option<p3d::LockedShell>) -> Result<ReturnedPiece, String> {
    in_background(app, move |state| {
        let mesh = crate::cad::tab_mesh_y_up(state, tab)?;
        if mesh.num_faces() == 0 {
            return Err("La pieza quedó vacía en Diseñar".into());
        }
        let job = with_state(state, |st| Ok(st.job.clone()))?;
        let (retouched, _) = retouched_meshes(state, &job);
        with_state(state, |st| {
            let pl = &st.planned;
            let grid = &pl.grid;
            let (id, cells, studs, sockets): (u32, Vec<CellPos>, Vec<CellPos>, Vec<CellPos>) = match (&interior, &shell) {
                (Some(p), _) => {
                    let cells: Vec<CellPos> = p.cells().collect();
                    let top = p.top();
                    let studs = cells.iter().filter(|c| c[1] == top - 1).map(|c| [c[0], top, c[2]]).collect();
                    let sockets = cells.iter().filter(|c| c[1] == p.cell[1] && grid.get([c[0], c[1] - 1, c[2]]) != p3d::CellState::Outside).copied().collect();
                    (p.id, cells, studs, sockets)
                }
                (None, Some(s)) => (s.id, s.cells.iter().chain(&s.slivers).copied().collect(), s.studs.clone(), s.sockets.clone()),
                _ => return Err("Falta la pieza que se retocó".into()),
            };
            let mine: std::collections::HashSet<CellPos> = cells.iter().copied().collect();
            // Quién ocupa cada celda hoy; las piezas que pisan celdas de la retocada se reemplazan por ella
            let mut owner: HashMap<CellPos, u32> = HashMap::new();
            let mut overlapping: std::collections::HashSet<u32> = std::collections::HashSet::new();
            for p in &pl.interior {
                for c in p.cells() {
                    owner.insert(c, p.id);
                    if mine.contains(&c) {
                        overlapping.insert(p.id);
                    }
                }
            }
            for d in &pl.plan.pieces {
                for &c in d.cells.iter().chain(&d.slivers) {
                    owner.insert(c, d.id);
                    if mine.contains(&c) {
                        overlapping.insert(d.id);
                    }
                }
            }
            let mut near: Vec<u32> = Vec::new();
            for c in &cells {
                for k in 0..27 {
                    let n = [c[0] + k % 3 - 1, c[1] + k / 3 % 3 - 1, c[2] + k / 9 - 1];
                    if let Some(&o) = owner.get(&n)
                        && o != id
                        && !overlapping.contains(&o)
                        && !near.contains(&o)
                    {
                        near.push(o);
                    }
                }
            }
            near.sort_unstable();
            // Malla de cada vecina, en su lugar (mm)
            let mut meshes: Vec<(u32, Mesh)> = Vec::new();
            let mut missing_shell: Vec<u32> = Vec::new();
            let mut bricks: HashMap<BrickShape, Mesh> = HashMap::new();
            for &n in &near {
                if let Some(m) = retouched.get(&n) {
                    meshes.push((n, m.clone()));
                } else if let Some(b) = pl.interior.iter().find(|b| b.id == n) {
                    if !bricks.contains_key(&b.shape) {
                        bricks.insert(b.shape, p3d::brick_mesh(&grid.system, &b.shape, &st.job.fit).map_err(|e| e.to_string())?);
                    }
                    meshes.push((n, placed_brick(&bricks[&b.shape], b, &grid.system, grid, 1.0)));
                } else if let Some(sp) = st.model.as_ref().and_then(|m| m.shell.iter().find(|p| p.id == n)) {
                    meshes.push((n, sp.mesh.clone()));
                } else {
                    missing_shell.push(n);
                }
            }
            if !missing_shell.is_empty() {
                let (built, _) = p3d::build_shell_with(&st.mesh_mm, grid, &pl.interior, &pl.plan, &st.job.fit, &st.job.shell, &HashMap::new(), Some(&missing_shell)).map_err(|e| e.to_string())?;
                meshes.extend(built.into_iter().map(|p| (p.id, p.mesh)));
            }
            let check = p3d::check_retouched(grid, &mesh, &meshes, &studs, &sockets, &st.job.fit).map_err(|e| e.to_string())?;
            let mut warnings = Vec::new();
            if !check.overlaps.is_empty() {
                let list = check.overlaps.iter().map(|o| o.0.to_string()).collect::<Vec<_>>().join(", ");
                warnings.push(format!("Pisa a las piezas vecinas: {list}"));
            }
            if !check.missing_studs.is_empty() {
                warnings.push(format!("Le faltan {} botones donde apoyan las piezas de arriba", check.missing_studs.len()));
            }
            if !check.blocked_sockets.is_empty() {
                warnings.push(format!("Quedaron tapados {} huecos donde entran botones de las piezas de abajo", check.blocked_sockets.len()));
            }
            Ok(ReturnedPiece { check, warnings })
        })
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
    in_background(app, move |state| bricks_parts_impl(state)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_parts_impl(state: &AppState) -> Result<PartsView, String> {
    {
        with_state(state, |st| {
            let model = model_for_lists(st);
            let lines = p3d::parts_list(&model);
            let summary = p3d::parts_summary(&lines);
            let colors = if st.job.palette.colors.is_empty() { Vec::new() } else { p3d::color_usage(&model, &st.job.palette) };
            Ok(PartsView { lines, summary, colors })
        })
    }
}

/// Guarda la lista de piezas como CSV
#[tauri::command]
pub async fn bricks_parts_csv(app: AppHandle, path: String) -> Result<usize, String> {
    in_background(app, move |state| bricks_parts_csv_impl(state, path)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_parts_csv_impl(state: &AppState, path: String) -> Result<usize, String> {
    {
        let (csv, n) = with_state(state, |st| {
            let lines = p3d::parts_list(&model_for_lists(st));
            Ok((p3d::parts_csv(&lines), lines.len()))
        })?;
        std::fs::write(&path, csv).map_err(|e| format!("Error guardando la lista: {e}"))?;
        Ok(n)
    }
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
    in_background(app, move |state| bricks_steps_impl(state, max_pieces)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_steps_impl(state: &AppState, max_pieces: usize) -> Result<Vec<StepView>, String> {
    {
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
    }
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
    in_background(app, move |state| bricks_fit_strip_impl(state, system, resin, add)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_fit_strip_impl(state: &AppState, system: BrickSystem, resin: bool, add: bool) -> Result<StripView, String> {
    {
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
    }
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
    in_background(app, move |state| bricks_solve_fit_impl(state, system, resin, chosen, hole_comp, target)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_solve_fit_impl(_state: &AppState, system: BrickSystem, resin: bool, chosen: usize, hole_comp: Option<f64>, target: Option<crate::calibrations::CalTarget>) -> Result<SolvedFit, String> {
    {
        let cfg = strip_config(system, resin);
        let fit = p3d::solve_fit(&cfg, chosen, hole_comp).map_err(|e| e.to_string())?;
        let saved = match target {
            Some(t) if !t.printer_id.trim().is_empty() && !t.filament.trim().is_empty() => {
                crate::calibrations::set_value(&t, "brick_stud_clearance", fit.stud_clearance, "brick_fit", "").is_ok()
            }
            _ => false,
        };
        Ok(SolvedFit { fit, saved })
    }
}
