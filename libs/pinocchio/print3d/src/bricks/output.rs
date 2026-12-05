//! Salida del modelo de ladrillos: lista de piezas, pasos de armado y placas de impresión
//!
//! Parte de un [`BrickModel`] ya armado (interior de ladrillos estándar más cáscara de
//! piezas a medida) y entrega:
//!
//! - [`parts_list`]: cuántas piezas de cada forma y color, y una línea por pieza propia.
//! - [`build_steps`]: el orden de armado cortado en pasos de pocas piezas.
//! - [`print_plates`]: las piezas acomodadas en placas de impresión.
//!
//! ## Ejes
//!
//! El modelo usa **Y arriba**; el resto de la librería para imprimir (`nesting.rs`,
//! `orientation.rs`) usa **Z arriba**, con la cama en XY y la esquina de la cama en el
//! origen. Las piezas se pasan del modelo a la cama con la rotación propia
//! `(x, y, z) → (x, −z, y)` (un cuarto de vuelta sobre X, sin espejo): los botones
//! que miran a `+Y` en el modelo miran a `+Z` en la cama.
//!
//! ## Orientación de las piezas de cáscara
//!
//! Se prueba «tal como va en el modelo» (botones arriba) y las orientaciones que
//! sugiere [`crate::suggest_orientations`]; gana la que deja más área apoyada en la
//! cama (caras que miran hacia abajo a ras de la cama). Si empatan (diferencia de
//! menos de 1 %), gana la de botones arriba.
//!
//! ## Acomodo y rendimiento
//!
//! Las piezas estándar son cajas casi iguales y pueden ser miles: se acomodan en filas
//! simples (de más fondo a menos, de izquierda a derecha), sin girar. El acomodo fino
//! por contorno ([`crate::nest_contour`]) se deja para las piezas de cáscara. Las
//! placas de piezas estándar van antes que las de cáscara dentro de cada color.
//!
//! No se graba el número de la pieza en la malla (pendiente).

use std::collections::{BTreeMap, HashMap, HashSet};

use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::parts::brick_mesh;
use super::types::{BrickColor, BrickFit, BrickKind, BrickModel, BrickPiece, BrickShape, CellPos};
use crate::analysis::compute_bounding_box;
use crate::error::Result;
use crate::geom::normal_area;
use crate::nesting::{apply_nesting, nest_contour};
use crate::orientation::{orient_with_down, settle_on_bed, suggest_orientations};
use crate::printability::PrintabilityConfig;

// ═══════════════════════════════════════════════════════════════════════════
// LISTA DE PIEZAS
// ═══════════════════════════════════════════════════════════════════════════

/// Una línea de la lista de piezas
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PartLine {
    /// Pieza estándar (se compra o se imprime igual) o propia de la cáscara
    pub standard: bool,
    /// Forma, solo en las estándar
    pub shape: Option<BrickShape>,
    /// Nombre para mostrar
    pub label: String,
    /// Color, si se eligió
    pub color: Option<BrickColor>,
    /// Cuántas son
    pub count: usize,
    /// Números de las piezas
    pub ids: Vec<u32>,
}

/// Resumen de la lista
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PartsSummary {
    /// Piezas estándar en total
    pub standard: usize,
    /// Piezas propias
    pub custom: usize,
    /// Formas estándar distintas
    pub shapes: usize,
    /// Colores distintos
    pub colors: usize,
}

/// Forma sin importar el sentido: un 2×4 y un 4×2 son la misma pieza (salvo las
/// pendientes, que bajan hacia un lado)
fn normal_shape(s: &BrickShape) -> BrickShape {
    let mut s = *s;
    if !matches!(s.kind, BrickKind::Slope | BrickKind::SlopeInverted) && s.studs[0] > s.studs[1] {
        s.studs.swap(0, 1);
    }
    s
}

/// La lista de piezas: estándar agrupadas por forma y color (de más a menos), después
/// una línea por pieza de la cáscara
pub fn parts_list(model: &BrickModel) -> Vec<PartLine> {
    let mut groups: BTreeMap<(BrickShape, Option<BrickColor>), Vec<u32>> = BTreeMap::new();
    for p in &model.interior {
        groups.entry((normal_shape(&p.shape), p.color)).or_default().push(p.id);
    }
    let mut lines: Vec<PartLine> = groups
        .into_iter()
        .map(|((shape, color), mut ids)| {
            ids.sort_unstable();
            PartLine { standard: true, shape: Some(shape), label: shape.label(), color, count: ids.len(), ids }
        })
        .collect();
    // estable: a igual cantidad queda el orden por forma y color
    lines.sort_by_key(|l| std::cmp::Reverse(l.count));
    let mut shell: Vec<&_> = model.shell.iter().collect();
    shell.sort_by_key(|p| p.id);
    lines.extend(shell.into_iter().map(|p| PartLine { standard: false, shape: None, label: format!("pieza {}", p.id), color: p.color, count: 1, ids: vec![p.id] }));
    lines
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

/// La lista en CSV: `tipo,pieza,color,cantidad,numeros` (color `#rrggbb` o vacío,
/// números separados por espacios)
pub fn parts_csv(lines: &[PartLine]) -> String {
    let mut out = String::from("tipo,pieza,color,cantidad,numeros\n");
    for l in lines {
        let color = l.color.map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).unwrap_or_default();
        let ids: Vec<String> = l.ids.iter().map(|i| i.to_string()).collect();
        let kind = if l.standard { "estándar" } else { "propia" };
        out.push_str(&format!("{},{},{},{},{}\n", kind, csv_field(&l.label), color, l.count, csv_field(&ids.join(" "))));
    }
    out
}

/// Cuenta de la lista
pub fn parts_summary(lines: &[PartLine]) -> PartsSummary {
    let standard = lines.iter().filter(|l| l.standard).map(|l| l.count).sum();
    let custom = lines.iter().filter(|l| !l.standard).map(|l| l.count).sum();
    let shapes = lines.iter().filter_map(|l| l.shape).collect::<HashSet<_>>().len();
    let colors = lines.iter().filter_map(|l| l.color).collect::<HashSet<_>>().len();
    PartsSummary { standard, custom, shapes, colors }
}

// ═══════════════════════════════════════════════════════════════════════════
// PASOS DE ARMADO
// ═══════════════════════════════════════════════════════════════════════════

/// Un paso de armado
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BuildStep {
    /// Número del paso, desde 1
    pub number: usize,
    /// Capa de placas más baja de las piezas del paso
    pub layer: i32,
    /// Piezas nuevas de este paso
    pub pieces: Vec<u32>,
    /// Piezas puestas hasta aquí, contando las de este paso
    pub so_far: usize,
}

/// Ajustes de los pasos
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StepConfig {
    /// Piezas por paso, como mucho
    pub max_pieces: usize,
}

impl Default for StepConfig {
    fn default() -> Self {
        Self { max_pieces: 8 }
    }
}

/// Celdas de una pieza (estándar o de cáscara) por número
fn cells_of(model: &BrickModel) -> HashMap<u32, Vec<CellPos>> {
    let mut m: HashMap<u32, Vec<CellPos>> = HashMap::new();
    for p in &model.interior {
        m.insert(p.id, p.cells().collect());
    }
    for p in &model.shell {
        m.insert(p.id, p.cells.clone());
    }
    m
}

fn layer_of(cells: &[CellPos]) -> i32 {
    cells.iter().map(|c| c[1]).min().unwrap_or(0)
}

/// Corta el orden de armado en pasos: un paso junta piezas seguidas que empiezan en la
/// misma capa, hasta `max_pieces`, sin que una apoye sobre otra del mismo paso. Los
/// números de `order` que no existen se ignoran; las piezas que no están en `order` van
/// en pasos al final (de abajo hacia arriba)
pub fn build_steps(model: &BrickModel, order: &[u32], cfg: &StepConfig) -> Vec<BuildStep> {
    let max = cfg.max_pieces.max(1);
    let cells = cells_of(model);
    let mut owner: HashMap<CellPos, u32> = HashMap::new();
    for (&id, cs) in &cells {
        for &c in cs {
            owner.insert(c, id);
        }
    }
    // qué piezas tiene justo debajo cada una
    let below = |id: u32| -> HashSet<u32> { cells[&id].iter().filter_map(|c| owner.get(&[c[0], c[1] - 1, c[2]]).copied()).filter(|&o| o != id).collect() };

    let mut seen = HashSet::new();
    let mut seq: Vec<u32> = order.iter().copied().filter(|id| cells.contains_key(id) && seen.insert(*id)).collect();
    let mut missing: Vec<u32> = cells.keys().copied().filter(|id| !seen.contains(id)).collect();
    missing.sort_by_key(|&id| (layer_of(&cells[&id]), id));
    seq.extend(missing);

    let mut steps: Vec<BuildStep> = Vec::new();
    let mut cur: Vec<u32> = Vec::new();
    let mut cur_below: HashSet<u32> = HashSet::new();
    let mut cur_layer = 0;
    let mut total = 0usize;
    let flush = |cur: &mut Vec<u32>, cur_below: &mut HashSet<u32>, total: usize, steps: &mut Vec<BuildStep>, layer: i32| {
        if !cur.is_empty() {
            steps.push(BuildStep { number: steps.len() + 1, layer, pieces: std::mem::take(cur), so_far: total });
            cur_below.clear();
        }
    };
    for id in seq {
        let layer = layer_of(&cells[&id]);
        let b = below(id);
        let fits = !cur.is_empty() && layer == cur_layer && cur.len() < max && !cur.iter().any(|c| b.contains(c)) && !cur_below.contains(&id);
        if !fits {
            flush(&mut cur, &mut cur_below, total, &mut steps, cur_layer);
        }
        if cur.is_empty() {
            cur_layer = layer;
        }
        cur.push(id);
        cur_below.extend(b);
        total += 1;
    }
    flush(&mut cur, &mut cur_below, total, &mut steps, cur_layer);
    steps
}

/// Caja en mm (mínimo, máximo; Y arriba, ejes del modelo) de las piezas de un paso
pub fn step_bounds(model: &BrickModel, step: &BuildStep) -> ([Real; 3], [Real; 3]) {
    let cs = model.grid.system.cell_size();
    let (mut lo, mut hi) = ([Real::INFINITY; 3], [Real::NEG_INFINITY; 3]);
    let mut add = |a: [Real; 3], b: [Real; 3]| {
        for k in 0..3 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(b[k]);
        }
    };
    let by_id: HashMap<u32, &BrickPiece> = model.interior.iter().map(|p| (p.id, p)).collect();
    for id in &step.pieces {
        if let Some(p) = by_id.get(id) {
            let m = model.grid.cell_min(p.cell);
            let [fx, fz] = p.footprint();
            add([m.x(), m.y(), m.z()], [m.x() + fx as Real * cs[0], m.y() + p.shape.plates as Real * cs[1], m.z() + fz as Real * cs[2]]);
        } else if let Some(p) = model.shell.iter().find(|p| p.id == *id) {
            if !p.mesh.vertices.is_empty() {
                let bb = compute_bounding_box(&p.mesh);
                add(bb.min, bb.max);
            } else {
                for &c in &p.cells {
                    let m = model.grid.cell_min(c);
                    add([m.x(), m.y(), m.z()], [m.x() + cs[0], m.y() + cs[1], m.z() + cs[2]]);
                }
            }
        }
    }
    if lo[0].is_finite() { (lo, hi) } else { ([0.0; 3], [0.0; 3]) }
}

// ═══════════════════════════════════════════════════════════════════════════
// PLACAS DE IMPRESIÓN
// ═══════════════════════════════════════════════════════════════════════════

/// Ajustes de las placas
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlateConfig {
    /// Cama: ancho y fondo (mm)
    pub bed: [Real; 2],
    /// Separación entre piezas (mm)
    pub spacing: Real,
    /// Imprimir también las piezas estándar (si se compran, solo la cáscara)
    pub include_standard: bool,
    /// Una placa por color (nunca mezcla colores)
    pub by_color: bool,
}

impl Default for PlateConfig {
    fn default() -> Self {
        Self { bed: [220.0, 220.0], spacing: 3.0, include_standard: true, by_color: true }
    }
}

/// Una pieza ya puesta en su lugar de la placa
#[derive(Debug, Clone)]
pub struct PlateItem {
    /// Número de la pieza
    pub id: u32,
    /// Malla en la cama (Z arriba, base en Z = 0, dentro de `[0, cama]` en X e Y)
    pub mesh: Mesh,
}

/// Una placa de impresión
#[derive(Debug, Clone)]
pub struct Plate {
    /// Color de todas sus piezas (`None` si no se separa por color o no tienen)
    pub color: Option<BrickColor>,
    /// Piezas
    pub items: Vec<PlateItem>,
}

/// Resumen de las placas
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlatesReport {
    /// Cuántas placas
    pub plates: usize,
    /// Piezas puestas
    pub pieces: usize,
    /// Piezas que no caben ni en una placa vacía
    pub unplaced: Vec<u32>,
}

/// Del modelo (Y arriba) a la cama (Z arriba): `(x, y, z) → (x, −z, y)`
fn to_print_frame(mesh: &mut Mesh) {
    let r = |q: Vector3| Vector3::new(q.x(), -q.z(), q.y());
    for v in &mut mesh.vertices {
        v.position = r(v.position);
        v.normal = r(v.normal);
    }
}

/// Lleva la caja de la malla a que su esquina mínima quede en el origen
fn to_origin(mesh: &mut Mesh) {
    if mesh.vertices.is_empty() {
        return;
    }
    let bb = compute_bounding_box(mesh);
    let shift = Vector3::new(-bb.min[0], -bb.min[1], -bb.min[2]);
    for v in &mut mesh.vertices {
        v.position += shift;
    }
}

/// Área de las caras que miran hacia abajo a ras de la base (mm²)
fn bed_contact(mesh: &Mesh) -> Real {
    if mesh.vertices.is_empty() {
        return 0.0;
    }
    let zmin = compute_bounding_box(mesh).min[2];
    (0..mesh.num_faces())
        .filter_map(|f| {
            let [a, b, c] = mesh.get_face_positions(f);
            if [a, b, c].iter().any(|p| p.z() > zmin + 0.05) {
                return None;
            }
            normal_area(a, b, c).filter(|(n, _)| n.z() < -0.98).map(|(_, area)| area)
        })
        .sum()
}

/// Orienta una pieza de cáscara (ya en el marco de la cama) según la regla del módulo;
/// la deja con la base en Z = 0 y la esquina mínima en el origen
fn orient_shell(mesh: &Mesh) -> Option<Mesh> {
    if mesh.vertices.is_empty() || mesh.num_faces() == 0 {
        return None;
    }
    let mut best = mesh.clone();
    settle_on_bed(&mut best);
    let mut best_area = bed_contact(&best);
    if let Ok(cands) = suggest_orientations(mesh, &PrintabilityConfig::default(), 4) {
        for c in cands {
            let mut m = mesh.clone();
            if orient_with_down(&mut m, c.down).is_err() {
                continue;
            }
            let area = bed_contact(&m);
            // solo cambia si apoya claramente más que los botones arriba
            if area > best_area * 1.01 + 1e-9 {
                best = m;
                best_area = area;
            }
        }
    }
    to_origin(&mut best);
    Some(best)
}

/// Placas con piezas estándar en filas: `items` son (número, malla en el origen)
fn shelf_pack(items: Vec<(u32, Mesh)>, cfg: &PlateConfig, unplaced: &mut Vec<u32>) -> Vec<Vec<PlateItem>> {
    let dims = |m: &Mesh| {
        let bb = compute_bounding_box(m);
        [bb.max[0] - bb.min[0], bb.max[1] - bb.min[1]]
    };
    let mut items: Vec<(u32, Mesh, [Real; 2])> = items
        .into_iter()
        .filter_map(|(id, m)| {
            let d = dims(&m);
            if d[0] > cfg.bed[0] + 1e-9 || d[1] > cfg.bed[1] + 1e-9 {
                unplaced.push(id);
                None
            } else {
                Some((id, m, d))
            }
        })
        .collect();
    // más fondo primero; a igual fondo, más ancho primero (iguales juntas)
    items.sort_by(|a, b| b.2[1].total_cmp(&a.2[1]).then(b.2[0].total_cmp(&a.2[0])).then(a.0.cmp(&b.0)));
    let sp = cfg.spacing.max(0.0);
    let mut plates: Vec<Vec<PlateItem>> = Vec::new();
    let (mut x, mut y, mut row_d) = (0.0, 0.0, 0.0);
    for (id, mut mesh, d) in items {
        if plates.is_empty() {
            plates.push(Vec::new());
        }
        if x > 0.0 && x + d[0] > cfg.bed[0] + 1e-9 {
            x = 0.0;
            y += row_d + sp;
            row_d = 0.0;
        }
        if y + d[1] > cfg.bed[1] + 1e-9 {
            plates.push(Vec::new());
            (x, y, row_d) = (0.0, 0.0, 0.0);
        }
        let shift = Vector3::new(x, y, 0.0);
        for v in &mut mesh.vertices {
            v.position += shift;
        }
        row_d = row_d.max(d[1]);
        x += d[0] + sp;
        plates.last_mut().unwrap().push(PlateItem { id, mesh });
    }
    plates
}

/// Arma las placas de impresión (Z arriba, esquina de la cama en el origen, base en
/// Z = 0). Las piezas estándar van siempre con los botones arriba; las de cáscara con
/// la orientación descrita en el módulo. Con `by_color`, cada placa lleva un solo color
pub fn print_plates(model: &BrickModel, fit: &BrickFit, cfg: &PlateConfig) -> Result<(Vec<Plate>, PlatesReport)> {
    // grupos por color: (estándar, cáscara)
    type Group = (Vec<(u32, Mesh)>, Vec<(u32, Mesh)>);
    let mut groups: BTreeMap<Option<BrickColor>, Group> = BTreeMap::new();
    let key = |c: Option<BrickColor>| if cfg.by_color { c } else { None };
    let mut unplaced: Vec<u32> = Vec::new();

    if cfg.include_standard {
        let mut cache: HashMap<BrickShape, Mesh> = HashMap::new();
        for p in &model.interior {
            let shape = normal_shape(&p.shape);
            if !cache.contains_key(&shape) {
                let mut m = brick_mesh(&model.grid.system, &shape, fit)?;
                to_print_frame(&mut m);
                to_origin(&mut m);
                cache.insert(shape, m);
            }
            groups.entry(key(p.color)).or_default().0.push((p.id, cache[&shape].clone()));
        }
    }
    for p in &model.shell {
        let mut m = p.mesh.clone();
        to_print_frame(&mut m);
        match orient_shell(&m) {
            Some(m) => groups.entry(key(p.color)).or_default().1.push((p.id, m)),
            None => unplaced.push(p.id),
        }
    }

    let mut plates: Vec<Plate> = Vec::new();
    for (color, (standard, shell)) in groups {
        for items in shelf_pack(standard, cfg, &mut unplaced) {
            plates.push(Plate { color, items });
        }
        if shell.is_empty() {
            continue;
        }
        let (ids, mut meshes): (Vec<u32>, Vec<Mesh>) = shell.into_iter().unzip();
        let refs: Vec<&Mesh> = meshes.iter().collect();
        let result = nest_contour(&refs, cfg.bed, cfg.spacing, true, 1.0);
        apply_nesting(&mut meshes, &result);
        unplaced.extend(result.unplaced.iter().map(|&i| ids[i]));
        let mut beds: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for p in &result.placements {
            beds.entry(p.bed).or_default().push(p.id);
        }
        let mut taken: Vec<Option<Mesh>> = meshes.into_iter().map(Some).collect();
        for (_, idx) in beds {
            let items = idx.into_iter().filter_map(|i| taken[i].take().map(|mesh| PlateItem { id: ids[i], mesh })).collect();
            plates.push(Plate { color, items });
        }
    }
    unplaced.sort_unstable();
    let pieces = plates.iter().map(|p| p.items.len()).sum();
    let report = PlatesReport { plates: plates.len(), pieces, unplaced };
    Ok((plates, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::shell::{ShellConfig, assembly_order, build_shell, plan_shell, prepare_grid};
    use crate::bricks::system::BrickSystem;
    use crate::bricks::types::{BrickGrid, CellState, ShellPiece};
    use crate::bricks::voxel::{GridConfig, voxelize};
    use manifold_rust::linalg::Vec3;
    use manifold_rust::manifold::Manifold;

    fn boxed(min: [Real; 3], max: [Real; 3]) -> Mesh {
        let p = |x: usize, y: usize, z: usize| Vector3::new([min[0], max[0]][x], [min[1], max[1]][y], [min[2], max[2]][z]);
        let pos = vec![p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0), p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)];
        let idx = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [2, 3, 7], [2, 7, 6], [1, 2, 6], [1, 6, 5], [0, 4, 7], [0, 7, 3]];
        Mesh::from_triangles(&pos, &idx)
    }

    fn piece(id: u32, shape: BrickShape, cell: CellPos, turns: u8, color: Option<BrickColor>) -> BrickPiece {
        BrickPiece { id, shape, cell, turns, color, locked: false }
    }

    const RED: Option<BrickColor> = Some([255, 0, 0]);
    const BLUE: Option<BrickColor> = Some([0, 0, 255]);

    fn small_model() -> BrickModel {
        let sys = BrickSystem::standard();
        let grid = BrickGrid::new(sys, [0.0, 0.0, 0.0], [10, 8, 10]);
        let interior = vec![
            piece(1, BrickShape::block(2, 4, 3), [0, 0, 0], 0, RED),
            piece(2, BrickShape::block(4, 2, 3), [3, 0, 0], 0, RED),
            piece(3, BrickShape::block(2, 4, 3), [0, 3, 0], 0, RED),
            piece(4, BrickShape::block(2, 4, 3), [3, 0, 3], 1, BLUE),
            piece(5, BrickShape::block(1, 1, 1), [0, 6, 0], 0, BLUE),
        ];
        let b1 = boxed([40.0, 0.0, 0.0], [48.0, 9.6, 16.0]);
        let b2 = boxed([40.0, 9.6, 0.0], [48.0, 19.2, 16.0]);
        let shell = vec![
            ShellPiece { id: 10, cells: vec![[5, 0, 0], [5, 1, 0]], mesh: b1, color: RED, locked: false },
            ShellPiece { id: 11, cells: vec![[5, 3, 0]], mesh: b2, color: BLUE, locked: false },
        ];
        BrickModel { grid, interior, shell }
    }

    fn sphere_model() -> (BrickModel, Vec<u32>) {
        let mesh = {
            let gl = Manifold::sphere(20.0, 64).translate(Vec3::new(0.0, 20.0, 0.0)).get_mesh_gl64(0);
            let np = (gl.num_prop as usize).max(3);
            let v: Vec<Vector3> = gl.vert_properties.chunks(np).map(|c| Vector3::new(c[0], c[1], c[2])).collect();
            let t: Vec<[usize; 3]> = gl.tri_verts.chunks(3).map(|c| [c[0] as usize, c[1] as usize, c[2] as usize]).collect();
            Mesh::from_triangles(&v, &t)
        };
        let mut grid = voxelize(&mesh, &GridConfig::default()).unwrap();
        let mut cfg = ShellConfig::default();
        prepare_grid(&mesh, &mut grid, &cfg).unwrap();
        let interior: Vec<BrickPiece> =
            grid.cells_in(CellState::Inside).enumerate().map(|(i, c)| piece(i as u32 + 1, BrickShape::block(1, 1, 1), c, 0, None)).collect();
        cfg.first_id = interior.len() as u32 + 1;
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        let (shell, _) = build_shell(&mesh, &grid, &interior, &plan, &BrickFit::fdm(), &cfg).unwrap();
        let order = assembly_order(&interior, &plan);
        (BrickModel { grid, interior, shell }, order)
    }

    #[test]
    fn parts_list_groups_and_counts() {
        let m = small_model();
        let l = parts_list(&m);
        // 2×4 rojo (1,2,3 → 2×4 y 4×2 juntos), 2×4 azul, placa azul, y 2 propias
        let red = l.iter().find(|x| x.standard && x.color == RED).unwrap();
        assert_eq!(red.count, 3);
        assert_eq!(red.ids, vec![1, 2, 3]);
        assert_eq!(l.iter().filter(|x| x.standard).count(), 3);
        assert_eq!(l.iter().filter(|x| !x.standard).count(), 2);
        assert!(l.iter().position(|x| !x.standard).unwrap() >= 3, "estándar primero");
        assert_eq!(l[0].count, 3);
        let s = parts_summary(&l);
        assert_eq!(s, PartsSummary { standard: 5, custom: 2, shapes: 2, colors: 2 });
        let csv = parts_csv(&l);
        assert!(csv.starts_with("tipo,pieza,color,cantidad,numeros\n"));
        assert_eq!(csv.lines().count(), l.len() + 1);
        assert!(csv.contains("#ff0000"));
        assert_eq!(csv_field("a,\"b\""), "\"a,\"\"b\"\"\"");
    }

    fn check_steps(m: &BrickModel, order: &[u32], max: usize) {
        let steps = build_steps(m, order, &StepConfig { max_pieces: max });
        let total = m.interior.len() + m.shell.len();
        let mut seen = HashSet::new();
        for s in &steps {
            assert!(!s.pieces.is_empty() && s.pieces.len() <= max);
            for id in &s.pieces {
                assert!(seen.insert(*id), "repetida {id}");
            }
        }
        assert_eq!(seen.len(), total);
        assert_eq!(steps.last().unwrap().so_far, total);
        assert!(steps.windows(2).all(|w| w[0].so_far < w[1].so_far && w[1].number == w[0].number + 1));
        let cells = cells_of(m);
        let mut owner = HashMap::new();
        for (&id, cs) in &cells {
            for &c in cs {
                owner.insert(c, id);
            }
        }
        for s in &steps {
            let set: HashSet<u32> = s.pieces.iter().copied().collect();
            for id in &s.pieces {
                for c in &cells[id] {
                    if let Some(o) = owner.get(&[c[0], c[1] - 1, c[2]]) {
                        assert!(*o == *id || !set.contains(o), "{id} apoya en {o} en el mismo paso");
                    }
                }
            }
        }
    }

    #[test]
    fn steps_cover_everything_without_stacking() {
        let m = small_model();
        check_steps(&m, &[1, 2, 3, 4, 5, 10, 11, 99], 3);
        // faltan piezas en el orden: van al final
        check_steps(&m, &[1, 2], 8);
        let steps = build_steps(&m, &[], &StepConfig::default());
        let (lo, hi) = step_bounds(&m, &steps[0]);
        assert!(hi[0] > lo[0] && hi[1] > lo[1] && hi[2] > lo[2]);
    }

    #[test]
    fn steps_on_sphere() {
        let (m, order) = sphere_model();
        check_steps(&m, &order, 8);
        check_steps(&m, &order, 1);
    }

    fn inside_bed(plates: &[Plate], bed: [Real; 2]) {
        for p in plates {
            for it in &p.items {
                let bb = compute_bounding_box(&it.mesh);
                assert!(bb.min[0] >= -1e-6 && bb.min[1] >= -1e-6 && bb.min[2].abs() < 1e-6, "{:?}", bb);
                assert!(bb.max[0] <= bed[0] + 1e-6 && bb.max[1] <= bed[1] + 1e-6);
            }
        }
    }

    #[test]
    fn plates_small_model() {
        let m = small_model();
        let fit = BrickFit::fdm();
        let cfg = PlateConfig::default();
        let (plates, rep) = print_plates(&m, &fit, &cfg).unwrap();
        assert!(rep.unplaced.is_empty());
        assert_eq!(rep.pieces, 7);
        assert_eq!(rep.plates, plates.len());
        inside_bed(&plates, cfg.bed);
        for p in &plates {
            let colors: HashSet<_> = p.items.iter().map(|i| m.interior.iter().map(|b| (b.id, b.color)).chain(m.shell.iter().map(|s| (s.id, s.color))).find(|(id, _)| *id == i.id).unwrap().1).collect();
            assert_eq!(colors.len(), 1);
            assert_eq!(colors.into_iter().next().unwrap(), p.color);
        }
        // botones arriba: el alto en Z es el de la pieza y la cara de arriba es solo botones
        let sys = &m.grid.system;
        for p in &plates {
            for it in p.items.iter().filter(|i| i.id <= 5) {
                let shape = m.interior.iter().find(|b| b.id == it.id).unwrap().shape;
                let want = compute_bounding_box(&brick_mesh(sys, &normal_shape(&shape), &fit).unwrap()).dimensions()[1];
                let bb = compute_bounding_box(&it.mesh);
                assert!((bb.max[2] - want).abs() < 1e-6, "alto {} esperado {want}", bb.max[2]);
                let top: Real = (0..it.mesh.num_faces())
                    .filter_map(|f| {
                        let [a, b, c] = it.mesh.get_face_positions(f);
                        (a.z() > bb.max[2] - 1e-6 && b.z() > bb.max[2] - 1e-6 && c.z() > bb.max[2] - 1e-6).then(|| normal_area(a, b, c)).flatten().filter(|(n, _)| n.z() > 0.9).map(|(_, a)| a)
                    })
                    .sum();
                let foot = (bb.max[0] - bb.min[0]) * (bb.max[1] - bb.min[1]);
                assert!(top < foot * 0.6, "arriba hay {top} de {foot}: parece boca abajo");
            }
        }
        // sin colores: una sola mezcla
        let (plates, rep) = print_plates(&m, &fit, &PlateConfig { by_color: false, ..cfg }).unwrap();
        assert_eq!(rep.pieces, 7);
        assert!(plates.iter().all(|p| p.color.is_none()));
        // solo cáscara
        let (_, rep) = print_plates(&m, &fit, &PlateConfig { include_standard: false, ..cfg }).unwrap();
        assert_eq!(rep.pieces, 2);
    }

    #[test]
    fn tiny_bed_leaves_unplaced() {
        let m = small_model();
        let cfg = PlateConfig { bed: [10.0, 10.0], ..PlateConfig::default() };
        let (plates, rep) = print_plates(&m, &BrickFit::fdm(), &cfg).unwrap();
        assert!(!rep.unplaced.is_empty());
        assert_eq!(rep.pieces + rep.unplaced.len(), 7);
        inside_bed(&plates, cfg.bed);
    }

    #[test]
    fn plates_sphere_and_many_standard() {
        let (m, _) = sphere_model();
        let cfg = PlateConfig::default();
        let (plates, rep) = print_plates(&m, &BrickFit::fdm(), &cfg).unwrap();
        assert_eq!(rep.pieces + rep.unplaced.len(), m.interior.len() + m.shell.len());
        inside_bed(&plates, cfg.bed);
        // muchas piezas iguales no tardan: 3000 placas 1×1
        let mut big = small_model();
        big.interior = (0..3000).map(|i| piece(i + 1, BrickShape::block(1, 1, 1), [0, 0, 0], 0, None)).collect();
        big.shell.clear();
        let t = std::time::Instant::now();
        let (plates, rep) = print_plates(&big, &BrickFit::fdm(), &cfg).unwrap();
        assert_eq!(rep.pieces, 3000);
        inside_bed(&plates, cfg.bed);
        assert!(t.elapsed().as_secs() < 60, "tardó {:?}", t.elapsed());
    }
}
