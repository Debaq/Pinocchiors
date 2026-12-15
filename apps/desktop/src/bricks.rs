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
    /// Escala con que se repartió (para volver a repartir con el mismo tamaño)
    pub scale: f64,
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

/// Tamaños posibles para armar el objeto con bloques: piezas estimadas y parecido al modelo en cada ancho
#[tauri::command]
pub async fn bricks_sizes(app: AppHandle, job: p3d::BrickJob, widths: Option<Vec<u32>>) -> Result<Vec<p3d::SizeOption>, String> {
    in_background(app, move |state| bricks_sizes_impl(state, job, widths)).await
}

pub(crate) fn bricks_sizes_impl(state: &AppState, job: p3d::BrickJob, widths: Option<Vec<u32>>) -> Result<Vec<p3d::SizeOption>, String> {
    let (mesh, _) = scaled_mesh(state, 1.0)?;
    let widths = widths.filter(|w| !w.is_empty()).unwrap_or_else(|| vec![12, 16, 24, 32, 40, 48, 64]);
    p3d::size_options(&mesh, &job, &widths).map_err(|e| e.to_string())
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
// MODELO MEZCLADO
// ═══════════════════════════════════════════════════════════════════════════

/// Una pieza especial como la manda la interfaz: medidas en mm del modelo como se ve (Z arriba)
#[derive(Debug, Clone, Deserialize)]
pub struct SpecialInput {
    /// Cajas `[mínimo, máximo]`: la pieza es lo del modelo dentro de ellas
    pub boxes: Vec<[[f64; 3]; 2]>,
    /// Punto sobre la cara plana que toca el cuerpo
    pub grip: [f64; 3],
    /// El ladrillo de enganche sale hacia arriba (pata) o hacia abajo (cabeza)
    pub up: bool,
    /// Tamaño del ladrillo de enganche, en botones
    #[serde(default)]
    pub studs: Option<[u32; 2]>,
}

/// Lo que quedó de separar un modelo mezclado
#[derive(Debug, Clone, Serialize)]
pub struct MixedResult {
    /// El cuerpo, para repartirlo en ladrillos (escala 1, con este corrimiento)
    pub body: String,
    pub offset: [f64; 2],
    /// Las piezas especiales, cada una con su ladrillo de enganche
    pub specials: Vec<String>,
    pub sizes: Vec<[f64; 3]>,
}

/// Separa el modelo en cuerpo (para ladrillos) y piezas especiales con la forma real, y los
/// guarda como STL en `folder`, ya del tamaño final
pub(crate) fn bricks_mixed_split_impl(state: &AppState, job: p3d::BrickJob, scale: f64, specials: Vec<SpecialInput>, folder: String, symmetric: bool) -> Result<MixedResult, String> {
    let (mesh, k) = scaled_mesh(state, scale)?;
    // Como se ve (Z arriba) → interno (Y arriba), al tamaño final
    let conv = |p: &[f64; 3]| [p[0] * scale, p[2] * scale, -p[1] * scale];
    let list: Vec<p3d::SpecialSpec> = specials
        .iter()
        .map(|s| p3d::SpecialSpec {
            boxes: s
                .boxes
                .iter()
                .map(|b| {
                    let (a, c) = (conv(&b[0]), conv(&b[1]));
                    [std::array::from_fn(|i| a[i].min(c[i])), std::array::from_fn(|i| a[i].max(c[i]))]
                })
                .collect(),
            grip: conv(&s.grip),
            up: s.up,
            studs: s.studs.unwrap_or([2, 2]),
        })
        .collect();
    let split = p3d::mixed_split(&mesh, &job.grid.system, &job.fit, job.grid.offset, &list, symmetric).map_err(|e| e.to_string())?;
    let dir = std::path::Path::new(&folder);
    std::fs::create_dir_all(dir).map_err(|e| format!("No se pudo crear la carpeta: {e}"))?;
    let save = |m: &Mesh, name: &str| -> Result<String, String> {
        let mut unit = m.clone();
        for v in &mut unit.vertices {
            v.position *= 1.0 / k.max(1e-12);
        }
        let scene = {
            let base = state.scene.lock().unwrap();
            mesh_to_scene(&unit, name, base.as_ref())
        };
        let path = dir.join(format!("{name}.stl"));
        converter_stl::export_stl(&scene, &path).map_err(|e| format!("Error exportando STL: {e:?}"))?;
        Ok(path.to_string_lossy().into_owned())
    };
    let body = save(&split.body, "cuerpo")?;
    let (mut paths, mut sizes) = (Vec::new(), Vec::new());
    for (i, m) in split.specials.iter().enumerate() {
        paths.push(save(m, &format!("especial_{}", i + 1))?);
        let d = m.bounding_box();
        let e = d.max - d.min;
        sizes.push([e.x(), e.z(), e.y()]);
    }
    Ok(MixedResult { body, offset: split.offset, specials: paths, sizes })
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
    /// De bloques o forma exacta
    pub mode: p3d::BrickMode,
    /// Modo de bloques: qué tan bueno quedó el armado
    pub quality: Option<p3d::BlocksQuality>,
    /// Modo de bloques: celdas llenas, partes finas conservadas y migas quitadas
    pub blocks: p3d::BlocksReport,
}

fn summarize(planned: &BrickPlanned, job: &p3d::BrickJob, scale: f64, mesh: &Mesh) -> PlanSummary {
    let mut notes = Vec::new();
    let mut colors = Vec::new();
    let blocks_mode = job.mode == p3d::BrickMode::Blocks;
    let quality = blocks_mode.then(|| p3d::blocks_quality(mesh, planned));
    if blocks_mode {
        // todas las piezas son de catálogo: se cuentan por el color que llevan
        for c in &job.palette.colors {
            let n = planned.interior.iter().filter(|p| p.color == Some(c.rgb)).count() + planned.lumps.iter().filter(|l| l.color == Some(c.rgb)).count();
            if n > 0 {
                colors.push(ColorCount { name: c.name.clone(), rgb: c.rgb, pieces: n });
            }
        }
        if !job.palette.colors.is_empty() && planned.cell_colors.is_empty() {
            notes.push("No se pudo leer el color del objeto: las piezas salen de un solo color.".to_string());
        }
        if planned.blocks.thin_kept > 0 {
            notes.push(format!("{} celdas de partes finas se engrosaron a una pieza para no perderlas", planned.blocks.thin_kept));
        }
        if let Some(q) = &quality {
            if q.volume_ratio < 0.85 || q.volume_ratio > 1.15 {
                notes.push("A este tamaño el armado se aleja de la forma del modelo: conviene hacerlo más grande.".to_string());
            }
            if q.tiny_share >= 1.0 / 3.0 {
                notes.push("Más de un tercio de las piezas son placas 1×1: conviene un tamaño mayor o menos colores.".to_string());
            }
        }
    } else if !job.palette.colors.is_empty() {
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
        mode: job.mode,
        quality,
        blocks: planned.blocks,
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
        let summary = summarize(&planned, &job, scale, &mesh);
        *state.bricks.lock().unwrap() = Some(BricksState { job, k, mesh_mm: mesh, planned, model: None, scale });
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
    /// Separación de las piezas desde el centro del modelo (0 = armado, 1 = el doble de abierto)
    #[serde(default)]
    pub explode: f64,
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
            let blocks_mode = job.mode == p3d::BrickMode::Blocks;
            for (i, p) in planned.interior.iter().enumerate() {
                for c in p.cells().filter(layer_ok) {
                    owner.insert(c, p.id);
                }
                // De bloques: cada pieza con su color; sin paleta, tonos alternados para distinguirlas
                let base = match p.color {
                    Some(c) => c,
                    None if blocks_mode => SHELL_TONES[i % SHELL_TONES.len()],
                    None => rgb,
                };
                tone.insert(p.id, if highlight.contains(&p.id) { HIGHLIGHT } else { base });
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
        let offsets = piece_offsets(planned, opts.explode);
        for (&cell, &id) in &owner {
            let m = planned.grid.cell_min(cell);
            let mut lo = [m.x(), m.y(), m.z()];
            if let Some(o) = offsets.get(&id) {
                for a in 0..3 {
                    lo[a] += o[a];
                }
            }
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

/// Cuánto se corre cada pieza (mm) en la vista separada: crece con su distancia al centro del modelo
/// (más en vertical, para que se vea el orden de armado por capas). Vacío sin separación.
fn piece_offsets(planned: &BrickPlanned, explode: f64) -> HashMap<u32, [f64; 3]> {
    let mut out = HashMap::new();
    if explode <= 0.0 {
        return out;
    }
    let mut cents: Vec<(u32, [f64; 3])> = Vec::new();
    let mut centroid = |id: u32, cells: &mut dyn Iterator<Item = CellPos>| {
        let (mut sum, mut n) = ([0.0; 3], 0.0);
        for c in cells {
            let m = planned.grid.cell_center(c);
            sum[0] += m.x();
            sum[1] += m.y();
            sum[2] += m.z();
            n += 1.0;
        }
        if n > 0.0 {
            cents.push((id, [sum[0] / n, sum[1] / n, sum[2] / n]));
        }
    };
    for p in &planned.interior {
        centroid(p.id, &mut p.cells());
    }
    for d in &planned.plan.pieces {
        centroid(d.id, &mut d.cells.iter().chain(&d.slivers).copied());
    }
    if cents.is_empty() {
        return out;
    }
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for (_, c) in &cents {
        for a in 0..3 {
            lo[a] = lo[a].min(c[a]);
            hi[a] = hi[a].max(c[a]);
        }
    }
    let mid = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5, (lo[2] + hi[2]) * 0.5];
    const WEIGHT: [f64; 3] = [1.0, 1.6, 1.0];
    for (id, c) in cents {
        out.insert(id, [0, 1, 2].map(|a| explode * (c[a] - mid[a]) * WEIGHT[a]));
    }
    out
}

/// La pieza que se tocó en el visor y sus datos
#[derive(Debug, Clone, Serialize)]
pub struct PickedPiece {
    pub id: u32,
    /// Ladrillo estándar del interior (si no, pieza a medida de la cáscara)
    pub standard: bool,
    /// Botones (ancho × largo) de un ladrillo estándar
    pub studs: Option<[u32; 2]>,
    /// Alto en placas de un ladrillo estándar
    pub plates: Option<u32>,
    pub cells: usize,
    /// Capa (de placas, desde 0) de su celda más baja
    pub layer: i32,
    pub color: Option<[u8; 3]>,
    pub locked: bool,
    pub loose: bool,
    pub blocked: bool,
    pub retouched: bool,
}

fn piece_info(st: &BricksState, id: u32) -> Option<PickedPiece> {
    let pl = &st.planned;
    let retouched = st.job.retouched.iter().any(|r| r.id == id);
    if let Some(p) = pl.interior.iter().find(|p| p.id == id) {
        let cells: Vec<CellPos> = p.cells().collect();
        return Some(PickedPiece {
            id,
            standard: true,
            studs: Some(p.shape.studs),
            plates: Some(p.shape.plates),
            cells: cells.len(),
            layer: cells.iter().map(|c| c[1]).min().unwrap_or(0),
            color: p.color.or((!st.job.palette.colors.is_empty()).then_some(st.job.interior_color)),
            locked: p.locked,
            loose: false,
            blocked: false,
            retouched,
        });
    }
    let (i, d) = pl.plan.pieces.iter().enumerate().find(|(_, d)| d.id == id)?;
    let color = pl.piece_colors.iter().find(|c| c.id == id).and_then(|c| st.job.palette.colors.get(c.color)).map(|c| c.rgb).or_else(|| {
        st.job.palette.colors.is_empty().then_some(SHELL_TONES[i % SHELL_TONES.len()])
    });
    Some(PickedPiece {
        id,
        standard: false,
        studs: None,
        plates: None,
        cells: d.cells.len() + d.slivers.len(),
        layer: d.cells.iter().chain(&d.slivers).map(|c| c[1]).min().unwrap_or(0),
        color,
        locked: st.job.shell_locked.iter().any(|l| l.id == id),
        loose: pl.plan.loose.contains(&id),
        blocked: pl.plan.blocked.contains(&id),
        retouched,
    })
}

/// Qué pieza hay en un punto de la superficie de la vista previa (`point`, en la escena; `normal`
/// es la de la cara tocada, para entrar un poco hacia adentro; `explode` la separación con que se
/// dibuja). Usa el reparto guardado: las celdas de cada pieza, corridas lo mismo que en la vista.
pub(crate) fn bricks_pick_impl(state: &AppState, point: [f64; 3], normal: Option<[f64; 3]>, options: &ViewOptions) -> Result<Option<PickedPiece>, String> {
    with_state(state, |st| {
        let pl = &st.planned;
        let cs = pl.grid.system.cell_size();
        let eps = 0.02 * cs[0].min(cs[1]).min(cs[2]);
        let n = normal.unwrap_or([0.0; 3]);
        let q = [0, 1, 2].map(|a| point[a] * st.k - n[a] * eps);
        let offsets = piece_offsets(pl, options.explode);
        let layer_ok = |c: &CellPos| options.max_layer.is_none_or(|m| c[1] <= m);
        let hit = |id: u32, cells: &mut dyn Iterator<Item = CellPos>| {
            let o = offsets.get(&id).copied().unwrap_or([0.0; 3]);
            let cell = [0, 1, 2].map(|a| ((q[a] - o[a] - pl.grid.origin[a]) / cs[a]).floor() as i32);
            for c in cells {
                if c == cell && layer_ok(&c) {
                    return true;
                }
            }
            false
        };
        if options.interior
            && let Some(p) = pl.interior.iter().find(|p| hit(p.id, &mut p.cells()))
        {
            return Ok(piece_info(st, p.id));
        }
        if options.shell
            && let Some(d) = pl.plan.pieces.iter().find(|d| hit(d.id, &mut d.cells.iter().chain(&d.slivers).copied()))
        {
            return Ok(piece_info(st, d.id));
        }
        Ok(None)
    })
}

/// Los datos de una pieza por su número
#[tauri::command]
pub async fn bricks_piece_info(app: AppHandle, id: u32) -> Result<Option<PickedPiece>, String> {
    in_background(app, move |state| with_state(state, |st| Ok(piece_info(st, id)))).await
}

/// Qué pieza se tocó en el visor (`None`: se tocó el vacío)
#[tauri::command]
pub async fn bricks_pick(app: AppHandle, point: [f64; 3], normal: Option<[f64; 3]>, options: ViewOptions) -> Result<Option<PickedPiece>, String> {
    in_background(app, move |state| bricks_pick_impl(state, point, normal, &options)).await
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
            // de bloques no hay cáscara: lo que va aquí son las piezas unidas
            let kind = if model.grid.count(p3d::CellState::Border) == 0 { "pieza unida" } else { "cáscara" };
            add(format!("{} {kind}", p.id), remap(&p.mesh, |q| q * inv_k));
        }
    }
    out.sort_by_key(|p| p.label.split(' ').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX));
    for (i, p) in out.iter_mut().enumerate() {
        p.id = i;
    }
    Ok(out)
}

/// Anota en cada pieza el nombre de su color (si la paleta lo tiene) y, con `by_color`, las deja juntas por color
/// (el número de armado manda dentro de cada color); así las placas y la lista de piezas salen agrupadas por color.
fn tag_colors(pieces: &mut Vec<p3d::LabeledPiece>, model: &BrickModel, palette: &p3d::BrickPalette, by_color: bool) {
    if palette.colors.is_empty() {
        return;
    }
    let mut color_of: HashMap<u32, [u8; 3]> = HashMap::new();
    for p in &model.interior {
        if let Some(c) = p.color {
            color_of.insert(p.id, c);
        }
    }
    for p in &model.shell {
        if let Some(c) = p.color {
            color_of.insert(p.id, c);
        }
    }
    let index_of = |c: [u8; 3]| palette.colors.iter().position(|pc| pc.rgb == c);
    let id_of = |label: &str| label.split(' ').next().and_then(|n| n.parse::<u32>().ok());
    for p in pieces.iter_mut() {
        if let Some(c) = id_of(&p.label).and_then(|id| color_of.get(&id).copied()) {
            if let Some(i) = index_of(c) {
                p.label = format!("{} · {}", p.label, palette.colors[i].name);
            }
        }
    }
    if by_color {
        let key = |p: &p3d::LabeledPiece| {
            let ci = id_of(&p.label).and_then(|id| color_of.get(&id).copied()).and_then(index_of).unwrap_or(usize::MAX);
            (ci, id_of(&p.label).unwrap_or(u32::MAX))
        };
        pieces.sort_by_key(|p| key(p));
        for (i, p) in pieces.iter_mut().enumerate() {
            p.id = i;
        }
    }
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
    let ups = pieces.iter().map(|p| (!p.label.contains("cáscara")).then_some([0.0, 0.0, 1.0])).collect();
    *state.articulated_rig.lock().unwrap() = Some(crate::articulated::ArticulatedRig::only_ups(&pieces, ups));
    *state.print3d_pieces_plain.lock().unwrap() = Some(pieces.clone());
    *state.print3d_pieces.lock().unwrap() = Some(pieces);
    SubdivideResultInfo { piece_count: infos.len(), pieces: infos }
}

/// Color (lineal, para el visor) de cada pieza de Fabricar cuando son las de un modelo de ladrillos con
/// colores: `None` en las que no lo son. Así las vistas de piezas muestran el armado con sus colores reales
pub(crate) fn fab_piece_colors(state: &AppState, pieces: &[p3d::LabeledPiece]) -> Vec<Option<[f32; 4]>> {
    let lin = |c: u8| {
        let v = c as f32 / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    fab_piece_rgb(state, pieces).into_iter().map(|c| c.map(|c| [lin(c[0]), lin(c[1]), lin(c[2]), 1.0])).collect()
}

/// Lo mismo, en el color tal como se ve (para las imágenes del conector)
pub(crate) fn fab_colors_impl(state: &AppState) -> Vec<Option<[u8; 3]>> {
    let pieces = state.print3d_pieces.lock().unwrap().clone().unwrap_or_default();
    fab_piece_rgb(state, &pieces)
}

fn fab_piece_rgb(state: &AppState, pieces: &[p3d::LabeledPiece]) -> Vec<Option<[u8; 3]>> {
    let guard = state.bricks.lock().unwrap();
    let Some(model) = guard.as_ref().and_then(|st| st.model.as_ref()) else { return vec![None; pieces.len()] };
    let mut known: HashMap<u32, (String, Option<[u8; 3]>)> = HashMap::new();
    for p in &model.interior {
        known.insert(p.id, (p.shape.label(), p.color));
    }
    let custom = if model.grid.count(p3d::CellState::Border) == 0 { "pieza unida" } else { "cáscara" };
    for p in &model.shell {
        known.insert(p.id, (custom.to_string(), p.color));
    }
    pieces
        .iter()
        .map(|p| {
            let (id, rest) = p.label.split_once(' ')?;
            let (kind, color) = known.get(&id.parse::<u32>().ok()?)?;
            // la etiqueta es «número forma…»: si no coincide, estas piezas son de otra cosa
            rest.starts_with(kind.as_str()).then_some(())?;
            *color
        })
        .collect()
}

/// Graba el número de armado en una cara escondida de cada pieza de la cáscara (las estándar son
/// intercambiables: se reconocen por su forma). Devuelve cuántas quedaron sin número.
fn engrave_numbers(model: &mut BrickModel, retouched: &HashMap<u32, Mesh>) -> usize {
    let mut occupied: std::collections::HashSet<p3d::CellPos> = model.interior.iter().flat_map(|p| p.cells()).collect();
    occupied.extend(model.shell.iter().flat_map(|p| p.cells.iter().copied()));
    let cfg = p3d::EngraveConfig::default();
    let grid = model.grid.clone();
    let mut missing = 0;
    for p in model.shell.iter_mut() {
        if p.mesh.vertices.is_empty() || retouched.contains_key(&p.id) {
            continue;
        }
        match p3d::engrave_shell_number(p, &grid, &occupied, &cfg) {
            Ok(Some(m)) => p.mesh = m,
            _ => missing += 1,
        }
    }
    missing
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
        let (mut model, report) = p3d::build_bricks_with(&mesh, &planned, &job, &retouched).map_err(|e| e.to_string())?;
        let unnumbered = engrave_numbers(&mut model, &retouched);
        if unnumbered > 0 {
            notes.push(format!("{unnumbered} piezas de la cáscara quedaron sin número grabado (no hay cara escondida donde quepa)"));
        }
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
        let mut pieces = build_pieces(&model, &job.fit, k, true, true, &retouched)?;
        tag_colors(&mut pieces, &model, &job.palette, false);
        let info = install_pieces(state, pieces);
        if let Some(st) = state.bricks.lock().unwrap().as_mut() {
            st.model = Some(model);
        }
        Ok(BuildResult { pieces: info, report, colors, notes })
    }
}

/// Cambia las piezas de Fabricar para imprimir: con o sin los ladrillos estándar (si se compran, solo la cáscara)
#[tauri::command]
pub async fn bricks_plates(app: AppHandle, include_standard: bool, by_color: Option<bool>) -> Result<SubdivideResultInfo, String> {
    in_background(app, move |state| bricks_plates_colored_impl(state, include_standard, by_color.unwrap_or(false))).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_plates_impl(state: &AppState, include_standard: bool) -> Result<SubdivideResultInfo, String> {
    bricks_plates_colored_impl(state, include_standard, false)
}

/// Como `bricks_plates_impl`; con `by_color` las piezas quedan juntas por color (y con su nombre en la etiqueta)
pub(crate) fn bricks_plates_colored_impl(state: &AppState, include_standard: bool, by_color: bool) -> Result<SubdivideResultInfo, String> {
    {
        let (model, job, k) = with_state(state, |st| Ok((st.model.clone().ok_or("Primero crea los ladrillos")?, st.job.clone(), st.k)))?;
        let (retouched, _) = retouched_meshes(state, &job);
        let mut pieces = build_pieces(&model, &job.fit, k, include_standard, true, &retouched)?;
        tag_colors(&mut pieces, &model, &job.palette, by_color);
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
    in_background(app, move |state| bricks_open_piece_impl(state, id, known)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_open_piece_impl(state: &AppState, id: u32, known: Option<cad_model::TabId>) -> Result<OpenedPiece, String> {
    {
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
            let f = doc.add(cad_model::FeatureKind::Import { format: cad_model::ImportFormat::Mesh, data: cad_model::mesh_import_data(&pos, &tris), op: cad_model::BodyOp::New, names: vec![] });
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
    }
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
    in_background(app, move |state| bricks_return_piece_impl(state, tab, interior, shell)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_return_piece_impl(state: &AppState, tab: cad_model::TabId, interior: Option<BrickPiece>, shell: Option<p3d::LockedShell>) -> Result<ReturnedPiece, String> {
    {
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
    }
}

/// La pieza `id` tal como está en el reparto de ahora: la que se pasa a `bricks_return_piece`
fn piece_as_opened(state: &AppState, id: u32) -> Result<(Option<BrickPiece>, Option<p3d::LockedShell>), String> {
    with_state(state, |st| {
        if let Some(p) = st.planned.interior.iter().find(|p| p.id == id) {
            return Ok((Some(BrickPiece { locked: true, ..p.clone() }), None));
        }
        let lk = p3d::LockedShell::from_plan(&st.planned.plan, id).ok_or_else(|| format!("No hay una pieza {id} en el modelo de ladrillos"))?;
        Ok((None, Some(lk)))
    })
}

/// Devuelve al modelo la pieza `id` retocada en la pestaña `tab` y la deja fijada (lo que hace el
/// panel con «Devolver al modelo»): revisa cómo calza, la fija en el reparto guardado y lo vuelve
/// a repartir con la misma escala. Los ladrillos creados antes se pierden: hay que crearlos otra vez.
pub(crate) fn bricks_fix_piece_impl(state: &AppState, id: u32, tab: cad_model::TabId) -> Result<ReturnedPiece, String> {
    let (interior, shell) = piece_as_opened(state, id)?;
    let r = bricks_return_piece_impl(state, tab, interior.clone(), shell.clone())?;
    let (mut job, scale) = with_state(state, |st| Ok((st.job.clone(), st.scale)))?;
    job.layout.locked.retain(|p| p.id != id);
    job.shell_locked.retain(|p| p.id != id);
    job.retouched.retain(|x| x.id != id);
    if let Some(p) = interior {
        job.layout.locked.push(p);
    }
    if let Some(s) = shell {
        job.shell_locked.push(s);
    }
    job.retouched.push(p3d::Retouched { id, source: tab as _ });
    bricks_plan_impl(state, job, scale)?;
    Ok(r)
}

/// Suelta la pieza `id`: vuelve a armarse sola (lo retocado deja de usarse) y se reparte otra vez
pub(crate) fn bricks_release_piece_impl(state: &AppState, id: u32) -> Result<PlanSummary, String> {
    let (mut job, scale) = with_state(state, |st| Ok((st.job.clone(), st.scale)))?;
    job.layout.locked.retain(|p| p.id != id);
    job.shell_locked.retain(|p| p.id != id);
    job.retouched.retain(|x| x.id != id);
    bricks_plan_impl(state, job, scale)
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
    // en el modo de bloques las piezas ya traen su color del reparto
    if !st.job.palette.colors.is_empty() && st.job.mode == p3d::BrickMode::Exact {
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

/// Guarda el instructivo de armado en PDF: portada, lista de piezas y un paso por página.
/// `max_pieces` son las piezas nuevas por paso (sin dar: las que dejen el cuadernillo en unas 60 páginas)
#[tauri::command]
pub async fn bricks_booklet(app: AppHandle, path: String, text: Option<p3d::BookletText>, max_pieces: Option<usize>) -> Result<usize, String> {
    in_background(app, move |state| bricks_booklet_impl(state, path, text, max_pieces)).await
}

/// Lo mismo que el comando, para el conector con IA. Devuelve las páginas escritas
pub(crate) fn bricks_booklet_impl(state: &AppState, path: String, text: Option<p3d::BookletText>, max_pieces: Option<usize>) -> Result<usize, String> {
    let cfg = p3d::BookletConfig { text: text.unwrap_or_default(), ..Default::default() };
    let pages = with_state(state, |st| {
        let model = model_for_lists(st);
        let total = model.interior.len() + model.shell.len();
        let per = max_pieces.filter(|&n| n > 0).unwrap_or_else(|| total.div_ceil(60).max(6));
        let steps = p3d::build_steps(&model, &st.planned.order, &p3d::StepConfig { max_pieces: per });
        Ok(p3d::booklet_pages(&model, &steps, &cfg))
    })?;
    let pdf = svg_pages_to_pdf(&pages, cfg.page)?;
    std::fs::write(&path, pdf).map_err(|e| format!("Error guardando el instructivo: {e}"))?;
    Ok(pages.len())
}

/// Varias páginas SVG (todas de `page` mm) a un solo PDF
fn svg_pages_to_pdf(pages: &[String], page: [f64; 2]) -> Result<Vec<u8>, String> {
    use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref};
    use svg2pdf::usvg;
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let (w, h) = ((page[0] * 72.0 / 25.4) as f32, (page[1] * 72.0 / 25.4) as f32);
    let mut alloc = Ref::new(1);
    let (catalog, tree_id) = (alloc.bump(), alloc.bump());
    let mut pdf = Pdf::new();
    let mut kids = Vec::with_capacity(pages.len());
    let name = Name(b"S1");
    for svg in pages {
        let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| format!("Página inválida: {e}"))?;
        let (chunk, svg_id) = svg2pdf::to_chunk(&tree, svg2pdf::ConversionOptions::default()).map_err(|e| format!("No se pudo armar el PDF: {e:?}"))?;
        let mut map = HashMap::new();
        let chunk = chunk.renumber(|old| *map.entry(old).or_insert_with(|| alloc.bump()));
        let svg_id = *map.get(&svg_id).ok_or("No se pudo armar el PDF")?;
        let (page_id, content_id) = (alloc.bump(), alloc.bump());
        let mut pg = pdf.page(page_id);
        pg.media_box(Rect::new(0.0, 0.0, w, h));
        pg.parent(tree_id);
        pg.contents(content_id);
        let mut res = pg.resources();
        res.x_objects().pair(name, svg_id);
        res.finish();
        pg.finish();
        let mut content = Content::new();
        content.transform([w, 0.0, 0.0, h, 0.0, 0.0]).x_object(name);
        pdf.stream(content_id, &content.finish());
        pdf.extend(&chunk);
        kids.push(page_id);
    }
    pdf.catalog(catalog).pages(tree_id);
    pdf.pages(tree_id).kids(kids.iter().copied()).count(kids.len() as i32);
    Ok(pdf.finish())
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

pub(crate) fn strip_config(system: BrickSystem, resin: bool, contour: f64) -> p3d::FitStrip {
    let mut cfg = if resin { p3d::FitStrip::resin(system) } else { p3d::FitStrip::range(system, -0.10, 0.05, 7) };
    cfg.base.contour_comp = if contour.is_finite() { contour.clamp(-0.08, 0.30) } else { 0.0 };
    cfg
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
pub async fn bricks_fit_strip(app: AppHandle, system: BrickSystem, resin: bool, add: bool, contour: Option<f64>) -> Result<StripView, String> {
    in_background(app, move |state| bricks_fit_strip_impl(state, system, resin, add, contour)).await
}

/// Lo mismo que el comando, para el conector con IA
/// (`contour`: lo que engordan los contornos, ya medido; la tira sale compensada igual que los ladrillos)
pub(crate) fn bricks_fit_strip_impl(state: &AppState, system: BrickSystem, resin: bool, add: bool, contour: Option<f64>) -> Result<StripView, String> {
    {
        let cfg = strip_config(system, resin, contour.unwrap_or(0.0));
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

/// El ajuste que sale de la posición de la tira de huecos redondos (los de la cáscara) que calzó;
/// con `target` queda guardado junto al encaje de esa impresora y filamento
#[tauri::command]
pub async fn bricks_solve_fit_round(app: AppHandle, system: BrickSystem, resin: bool, fit: BrickFit, chosen: usize, target: Option<crate::calibrations::CalTarget>) -> Result<SolvedFit, String> {
    in_background(app, move |state| bricks_solve_fit_round_impl(state, system, resin, fit, chosen, target)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_solve_fit_round_impl(_state: &AppState, system: BrickSystem, resin: bool, fit: BrickFit, chosen: usize, target: Option<crate::calibrations::CalTarget>) -> Result<SolvedFit, String> {
    let cfg = strip_config(system, resin, 0.0);
    let fit = p3d::solve_fit_round(&cfg, &fit, chosen).map_err(|e| e.to_string())?;
    let saved = match target {
        Some(t) if !t.printer_id.trim().is_empty() && !t.filament.trim().is_empty() => crate::calibrations::set_value(&t, "brick_round_extra", fit.round_extra, "brick_fit", "").is_ok(),
        _ => false,
    };
    Ok(SolvedFit { fit, saved })
}

#[derive(Debug, Clone, Serialize)]
pub struct SolvedContour {
    /// Lo que engordan los contornos, por lado (mm)
    pub contour_comp: f64,
    pub saved: bool,
}

/// Lo que engordan los contornos, a partir del diámetro de un botón de la tira medido con el calibre
/// (`printed_with`: la compensación con que se imprimió esa tira). Con `target` queda guardado
#[tauri::command]
pub async fn bricks_solve_contour(app: AppHandle, system: BrickSystem, measured: f64, printed_with: Option<f64>, target: Option<crate::calibrations::CalTarget>) -> Result<SolvedContour, String> {
    in_background(app, move |state| bricks_solve_contour_impl(state, system, measured, printed_with, target)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_solve_contour_impl(_state: &AppState, system: BrickSystem, measured: f64, printed_with: Option<f64>, target: Option<crate::calibrations::CalTarget>) -> Result<SolvedContour, String> {
    let contour_comp = p3d::solve_contour(&system, measured, printed_with.unwrap_or(0.0)).map_err(|e| e.to_string())?;
    let saved = match target {
        Some(t) if !t.printer_id.trim().is_empty() && !t.filament.trim().is_empty() => crate::calibrations::set_value(&t, "brick_contour_comp", contour_comp, "brick_fit", "").is_ok(),
        _ => false,
    };
    Ok(SolvedContour { contour_comp, saved })
}

/// Piezas de confirmación: tres ladrillos de verdad con el encaje elegido (2×2, 2×4 y una placa 2×2), como
/// piezas de Fabricar. Se imprimen, se arman entre sí y contra un ladrillo comprado
#[tauri::command]
pub async fn bricks_fit_check(app: AppHandle, system: BrickSystem, fit: BrickFit) -> Result<SubdivideResultInfo, String> {
    in_background(app, move |state| bricks_fit_check_impl(state, system, fit)).await
}

/// Lo mismo que el comando, para el conector con IA
pub(crate) fn bricks_fit_check_impl(state: &AppState, system: BrickSystem, fit: BrickFit) -> Result<SubdivideResultInfo, String> {
    let inv_k = 1.0 / mm_per_unit(state);
    let mut pieces = Vec::new();
    let mut x = 0.0;
    for (i, shape) in [BrickShape::block(2, 2, 3), BrickShape::block(2, 4, 3), BrickShape::block(2, 2, 1)].into_iter().enumerate() {
        let m = p3d::brick_mesh(&system, &shape, &fit).map_err(|e| e.to_string())?;
        let mesh = remap(&m, |q| Vector3::new((q.x() + x) * inv_k, q.y() * inv_k, q.z() * inv_k));
        x += shape.studs[0] as f64 * system.pitch + 6.0;
        let c = p3d::compute_bounding_box(&mesh).center();
        pieces.push(p3d::LabeledPiece { mesh, id: i, label: format!("{} {} de prueba", i + 1, shape.label()), original_position: [c.x(), c.y(), c.z()], neighbors: Vec::new() });
    }
    Ok(install_pieces(state, pieces))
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
        let cfg = strip_config(system, resin, 0.0);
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
