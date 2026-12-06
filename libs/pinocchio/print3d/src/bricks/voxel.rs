//! El modelo repartido en la rejilla de celdas de ladrillos
//!
//! La malla llega ya escalada y orientada (mm, Y arriba). La rejilla apoya su capa 0
//! en el punto más bajo de la malla y cubre toda su caja; cada celda queda como
//! [`CellState::Outside`], [`CellState::Border`] o [`CellState::Inside`].
//!
//! # Regla de estados
//!
//! - **Superficie toca la celda**: algún triángulo atraviesa la caja de la celda
//!   (prueba exacta triángulo-caja, tipo SAT) con la caja **achicada** en `1e-6 mm`
//!   por lado. Una superficie que coincide justo con la cara de una celda no cuenta
//!   como tocarla: un cubo alineado a la rejilla da todas sus celdas `Inside` y
//!   ninguna `Border`.
//! - Si la superficie toca la celda, se mide su llenado (fracción de 4×4×4
//!   sub-puntos dentro del modelo): con `llenado >= border_min_fill` es `Border`;
//!   con menos es `Outside` (evita migas).
//! - Si ningún triángulo la toca: `Inside` si su centro está dentro del modelo,
//!   `Outside` si no.
//!
//! Dentro/fuera se decide con rayos hacia arriba (conteo de cruces) por columna de
//! celdas, con mayoría de 3 rayos ligeramente desplazados para que un rayo que pasa
//! justo por una arista no falle.

use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::system::BrickSystem;
use super::types::{BrickGrid, CellPos, CellState};
use crate::error::{Print3dError, Result};
use crate::geom::triangles;

/// Lo que se achica la caja de la celda (mm) en la prueba de contacto
const TOUCH_EPS: Real = 1e-6;
/// Tolerancia al redondear hacia arriba el tamaño de la rejilla (en celdas)
const SIZE_EPS: Real = 1e-6;
/// Tope de celdas de una rejilla
const MAX_CELLS: usize = 60_000_000;
/// Sub-puntos por lado para medir el llenado de una celda de borde
const SUB: usize = 4;

type Tri = [[Real; 3]; 3];

// ═══════════════════════════════════════════════════════════════════════════
// CONFIGURACIÓN
// ═══════════════════════════════════════════════════════════════════════════

/// Cómo se reparte la malla en la rejilla
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GridConfig {
    /// Medidas del sistema de ladrillos
    pub system: BrickSystem,
    /// Corrimiento de la rejilla en X y Z, en fracción de botón (0..1): 0.5 es el
    /// ajuste fino de medio botón
    pub offset: [Real; 2],
    /// Una celda de borde con menos de esta fracción de su volumen dentro del
    /// modelo se trata como fuera
    pub border_min_fill: Real,
}

impl Default for GridConfig {
    fn default() -> Self {
        Self { system: BrickSystem::standard(), offset: [0.0, 0.0], border_min_fill: 0.05 }
    }
}

/// Qué tamaño final debe tener el modelo
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GridTarget {
    /// Alto en placas
    HeightPlates(u32),
    /// Alto en mm
    HeightMm(Real),
    /// Ancho en botones (el mayor de X y Z)
    WidthStuds(u32),
}

/// Factor de escala uniforme que hay que aplicar a la malla para que mida lo
/// pedido. No transforma la malla. Devuelve 1 si la malla está vacía o plana en
/// la dimensión que se pide.
pub fn fit_scale(mesh: &Mesh, system: &BrickSystem, target: GridTarget) -> Real {
    if mesh.vertices.is_empty() {
        return 1.0;
    }
    let bb = mesh.bounding_box();
    let ext = bb.max - bb.min;
    let (wanted, current) = match target {
        GridTarget::HeightPlates(n) => (n as Real * system.plate_height, ext.y()),
        GridTarget::HeightMm(h) => (h, ext.y()),
        GridTarget::WidthStuds(n) => (n as Real * system.pitch, ext.x().max(ext.z())),
    };
    if current > 1e-12 && wanted > 0.0 { wanted / current } else { 1.0 }
}

// ═══════════════════════════════════════════════════════════════════════════
// REJILLA
// ═══════════════════════════════════════════════════════════════════════════

/// Reparte una malla cerrada en la rejilla de celdas. Error si está vacía o abierta.
pub fn voxelize(mesh: &Mesh, cfg: &GridConfig) -> Result<BrickGrid> {
    voxelize_inner(mesh, cfg).map(|(g, _)| g)
}

/// Como [`voxelize`], y además el llenado (0..1) de cada celda que la superficie
/// atraviesa (0 para las demás), en el orden de `grid.cells`. Para el modo «de bloques»
pub fn voxelize_fill(mesh: &Mesh, cfg: &GridConfig) -> Result<(BrickGrid, Vec<f32>)> {
    voxelize_inner(mesh, cfg)
}

/// Rejilla y llenado de cada celda de borde (0 para las demás)
fn voxelize_inner(mesh: &Mesh, cfg: &GridConfig) -> Result<(BrickGrid, Vec<f32>)> {
    if mesh.vertices.is_empty() || mesh.num_faces() == 0 {
        return Err(Print3dError::EmptyMesh);
    }
    if !mesh.is_closed() {
        return Err(Print3dError::MeshNotClosed);
    }
    if !(0.0..=1.0).contains(&cfg.border_min_fill) {
        return Err(Print3dError::InvalidConfig("el llenado mínimo del borde va de 0 a 1".into()));
    }
    let cs = cfg.system.cell_size();
    if cs.iter().any(|&c| !(c > 0.0)) {
        return Err(Print3dError::InvalidConfig("el tamaño de celda debe ser positivo".into()));
    }

    let (pos, idx) = triangles(mesh);
    let tris: Vec<Tri> = idx.iter().map(|t| [0, 1, 2].map(|k| [pos[t[k]].x(), pos[t[k]].y(), pos[t[k]].z()])).collect();

    let bb = mesh.bounding_box();
    let (lo, hi) = (bb.min, bb.max);
    let fx = cfg.offset[0].rem_euclid(1.0);
    let fz = cfg.offset[1].rem_euclid(1.0);
    let origin = [lo.x() - fx * cs[0], lo.y(), lo.z() - fz * cs[2]];
    let top = [hi.x(), hi.y(), hi.z()];
    let size: [usize; 3] = std::array::from_fn(|a| (((top[a] - origin[a]) / cs[a] - SIZE_EPS).ceil().max(1.0)) as usize);
    let total = size[0].saturating_mul(size[1]).saturating_mul(size[2]);
    if total > MAX_CELLS {
        return Err(Print3dError::InvalidConfig(format!("la rejilla tendría {total} celdas: es demasiado grande")));
    }

    let mut grid = BrickGrid::new(cfg.system, origin, size);
    let mut fills = vec![0.0f32; total];
    let [nx, ny, nz] = size;

    // Triángulos por columna (X, Z) según la caja de cada uno
    let col_range = |t: &Tri| -> [usize; 4] {
        let r = |a: usize, n: usize| {
            let mn = t.iter().map(|v| v[a]).fold(Real::INFINITY, Real::min);
            let mx = t.iter().map(|v| v[a]).fold(Real::NEG_INFINITY, Real::max);
            let c = |v: Real| (((v - origin[a]) / cs[a]).floor().max(0.0) as usize).min(n - 1);
            (c(mn), c(mx))
        };
        let (x0, x1) = r(0, nx);
        let (z0, z1) = r(2, nz);
        [x0, x1, z0, z1]
    };
    let ranges: Vec<[usize; 4]> = tris.iter().map(col_range).collect();
    let mut start = vec![0u32; nx * nz + 1];
    for r in &ranges {
        for z in r[2]..=r[3] {
            for x in r[0]..=r[1] {
                start[x + nx * z + 1] += 1;
            }
        }
    }
    for i in 0..nx * nz {
        start[i + 1] += start[i];
    }
    let mut fill_pos = start.clone();
    let mut lists = vec![0u32; start[nx * nz] as usize];
    for (ti, r) in ranges.iter().enumerate() {
        for z in r[2]..=r[3] {
            for x in r[0]..=r[1] {
                let c = x + nx * z;
                lists[fill_pos[c] as usize] = ti as u32;
                fill_pos[c] += 1;
            }
        }
    }

    // Desplazamientos (fracción de celda) de los 3 rayos de la mayoría
    const JIT: [[Real; 2]; 3] = [[0.0137, 0.0291], [-0.0233, 0.0171], [0.0049, -0.0317]];
    let half = [cs[0] * 0.5 - TOUCH_EPS, cs[1] * 0.5 - TOUCH_EPS, cs[2] * 0.5 - TOUCH_EPS];
    let mut touched = vec![false; ny];
    let mut ys: Vec<Real> = Vec::new();

    for iz in 0..nz {
        for ix in 0..nx {
            let col = ix + nx * iz;
            let list = &lists[start[col] as usize..start[col + 1] as usize];
            if list.is_empty() {
                continue;
            }
            touched.iter_mut().for_each(|t| *t = false);
            let cx = origin[0] + (ix as Real + 0.5) * cs[0];
            let cz = origin[2] + (iz as Real + 0.5) * cs[2];

            // Celdas que la superficie toca
            for &ti in list {
                let t = &tris[ti as usize];
                let mn = t.iter().map(|v| v[1]).fold(Real::INFINITY, Real::min);
                let mx = t.iter().map(|v| v[1]).fold(Real::NEG_INFINITY, Real::max);
                let y0 = (((mn - origin[1]) / cs[1]).floor().max(0.0) as usize).min(ny - 1);
                let y1 = (((mx - origin[1]) / cs[1]).floor().max(0.0) as usize).min(ny - 1);
                for iy in y0..=y1 {
                    if !touched[iy] {
                        let c = [cx, origin[1] + (iy as Real + 0.5) * cs[1], cz];
                        if tri_box_overlap(t, c, half) {
                            touched[iy] = true;
                        }
                    }
                }
            }

            // Dentro/fuera del centro de cada celda: mayoría de 3 rayos
            let mut votes = vec![0u8; ny];
            for j in JIT {
                column_crossings(&tris, list, cx + j[0] * cs[0], cz + j[1] * cs[2], &mut ys);
                for (iy, v) in votes.iter_mut().enumerate() {
                    let y = origin[1] + (iy as Real + 0.5) * cs[1];
                    if ys.partition_point(|&c| c < y) % 2 == 1 {
                        *v += 1;
                    }
                }
            }

            // Llenado de las celdas de borde: 4×4 sub-rayos por columna
            let mut sub: Vec<Vec<Real>> = Vec::new();
            if touched.iter().any(|&t| t) {
                for a in 0..SUB {
                    for b in 0..SUB {
                        let px = origin[0] + (ix as Real + (a as Real + 0.5) / SUB as Real + 0.0021) * cs[0];
                        let pz = origin[2] + (iz as Real + (b as Real + 0.5) / SUB as Real + 0.0037) * cs[2];
                        let mut v = Vec::new();
                        column_crossings(&tris, list, px, pz, &mut v);
                        sub.push(v);
                    }
                }
            }

            for iy in 0..ny {
                let i = ix + nx * (iz + nz * iy);
                if touched[iy] {
                    let mut inside = 0usize;
                    for s in &sub {
                        for k in 0..SUB {
                            let y = origin[1] + (iy as Real + (k as Real + 0.5) / SUB as Real) * cs[1];
                            if s.partition_point(|&c| c < y) % 2 == 1 {
                                inside += 1;
                            }
                        }
                    }
                    let fill = inside as Real / (SUB * SUB * SUB) as Real;
                    fills[i] = fill as f32;
                    if fill >= cfg.border_min_fill && inside > 0 {
                        grid.cells[i] = CellState::Border;
                    }
                } else if votes[iy] >= 2 {
                    grid.cells[i] = CellState::Inside;
                }
            }
        }
    }
    Ok((grid, fills))
}

/// Alturas (Y) en que un rayo vertical por `(px, pz)` cruza la superficie, ordenadas
fn column_crossings(tris: &[Tri], list: &[u32], px: Real, pz: Real, out: &mut Vec<Real>) {
    out.clear();
    for &ti in list {
        let t = &tris[ti as usize];
        // Coordenadas baricéntricas en el plano XZ
        let (ax, az) = (t[0][0], t[0][2]);
        let (bx, bz) = (t[1][0] - ax, t[1][2] - az);
        let (cx, cz) = (t[2][0] - ax, t[2][2] - az);
        let det = bx * cz - bz * cx;
        if det.abs() < 1e-18 {
            continue;
        }
        let (dx, dz) = (px - ax, pz - az);
        let u = (dx * cz - dz * cx) / det;
        let v = (bx * dz - bz * dx) / det;
        if u >= 0.0 && v >= 0.0 && u + v < 1.0 {
            out.push(t[0][1] + u * (t[1][1] - t[0][1]) + v * (t[2][1] - t[0][1]));
        }
    }
    out.sort_by(|a, b| a.total_cmp(b));
}

/// Prueba exacta triángulo-caja (separación por ejes). La caja tiene centro `c` y
/// semiejes `h`.
fn tri_box_overlap(t: &Tri, c: [Real; 3], h: [Real; 3]) -> bool {
    let v: [[Real; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|a| t[i][a] - c[a]));
    // Ejes de la caja
    for a in 0..3 {
        let mn = v[0][a].min(v[1][a]).min(v[2][a]);
        let mx = v[0][a].max(v[1][a]).max(v[2][a]);
        if mn > h[a] || mx < -h[a] {
            return false;
        }
    }
    let e: [[Real; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|a| v[(i + 1) % 3][a] - v[i][a]));
    // Plano del triángulo
    let n = cross(e[0], e[1]);
    let r = h[0] * n[0].abs() + h[1] * n[1].abs() + h[2] * n[2].abs();
    if dot(n, v[0]).abs() > r {
        return false;
    }
    // Productos cruz de aristas con los ejes de la caja
    for ed in &e {
        for a in 0..3 {
            let mut u = [0.0; 3];
            u[a] = 1.0;
            let ax = cross(*ed, u);
            if ax == [0.0; 3] {
                continue;
            }
            let p = [dot(ax, v[0]), dot(ax, v[1]), dot(ax, v[2])];
            let r = h[0] * ax[0].abs() + h[1] * ax[1].abs() + h[2] * ax[2].abs();
            if p[0].min(p[1]).min(p[2]) > r || p[0].max(p[1]).max(p[2]) < -r {
                return false;
            }
        }
    }
    true
}

fn cross(a: [Real; 3], b: [Real; 3]) -> [Real; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn dot(a: [Real; 3], b: [Real; 3]) -> Real {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

// ═══════════════════════════════════════════════════════════════════════════
// RESUMEN Y VISTA PREVIA
// ═══════════════════════════════════════════════════════════════════════════

/// Resumen de la rejilla para la interfaz
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GridStats {
    /// Celdas en X, Y, Z
    pub size: [usize; 3],
    /// Celdas de interior
    pub inside: usize,
    /// Celdas de borde
    pub border: usize,
    /// Celdas fuera
    pub outside: usize,
    /// Tamaño real de la rejilla (mm)
    pub size_mm: [Real; 3],
    /// Botones en X y Z
    pub studs: [usize; 2],
    /// Placas de alto
    pub plates: usize,
}

/// Cuenta de celdas y tamaño de una rejilla
pub fn grid_stats(grid: &BrickGrid) -> GridStats {
    let cs = grid.system.cell_size();
    GridStats {
        size: grid.size,
        inside: grid.count(CellState::Inside),
        border: grid.count(CellState::Border),
        outside: grid.count(CellState::Outside),
        size_mm: [grid.size[0] as Real * cs[0], grid.size[1] as Real * cs[1], grid.size[2] as Real * cs[2]],
        studs: [grid.size[0], grid.size[2]],
        plates: grid.size[1],
    }
}

/// Mallas de vista previa `(borde, dentro)`: solo las caras de celda que dan a una
/// celda de otro estado. No son cerradas.
pub fn grid_preview(grid: &BrickGrid) -> (Mesh, Mesh) {
    let mut border = (Vec::new(), Vec::new());
    let mut inside = (Vec::new(), Vec::new());
    let s = grid.system.cell_size();
    for i in 0..grid.cells.len() {
        let state = grid.cells[i];
        let out = match state {
            CellState::Outside => continue,
            CellState::Border => &mut border,
            CellState::Inside => &mut inside,
        };
        let c = grid.pos(i);
        let min = grid.cell_min(c);
        let m = [min.x(), min.y(), min.z()];
        for axis in 0..3 {
            for dir in [-1i32, 1] {
                let mut n = c;
                n[axis] += dir;
                if grid.get(n) == state {
                    continue;
                }
                add_face(out, m, s, axis, dir > 0);
            }
        }
    }
    let build = |(p, t): (Vec<Vector3>, Vec<[usize; 3]>)| if t.is_empty() { Mesh::new() } else { Mesh::from_triangles(&p, &t) };
    (build(border), build(inside))
}

/// Agrega la cara de una celda (dos triángulos, con la normal hacia afuera)
fn add_face(out: &mut (Vec<Vector3>, Vec<[usize; 3]>), m: [Real; 3], s: [Real; 3], axis: usize, positive: bool) {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut base = m;
    if positive {
        base[axis] += s[axis];
    }
    let corner = |du: Real, dv: Real| {
        let mut p = base;
        p[u] += du * s[u];
        p[v] += dv * s[v];
        Vector3::new(p[0], p[1], p[2])
    };
    // u × v = eje (permutación cíclica): el orden (0,0) (1,0) (1,1) (0,1) mira a +eje
    let mut quad = [corner(0.0, 0.0), corner(1.0, 0.0), corner(1.0, 1.0), corner(0.0, 1.0)];
    if !positive {
        quad.reverse();
    }
    let i = out.0.len();
    out.0.extend_from_slice(&quad);
    out.1.push([i, i + 1, i + 2]);
    out.1.push([i, i + 2, i + 3]);
}

// ═══════════════════════════════════════════════════════════════════════════
// AJUSTE FINO
// ═══════════════════════════════════════════════════════════════════════════

/// Elige entre los corrimientos 0 y 0.5 en X y Z (4 combinaciones) el que deja la
/// rejilla más justa: menos celdas de borde con poco llenado (menos de 30 %); en
/// empate, menos celdas en total y, si aún empatan, el orden `[0,0]`, `[0.5,0]`,
/// `[0,0.5]`, `[0.5,0.5]`. Si la malla no sirve devuelve `[0, 0]`.
pub fn best_offset(mesh: &Mesh, system: &BrickSystem) -> [Real; 2] {
    let mut best = ([0.0, 0.0], (usize::MAX, usize::MAX));
    for off in [[0.0, 0.0], [0.5, 0.0], [0.0, 0.5], [0.5, 0.5]] {
        let cfg = GridConfig { system: *system, offset: off, ..GridConfig::default() };
        let Ok((grid, fills)) = voxelize_inner(mesh, &cfg) else { return [0.0, 0.0] };
        let weak = grid.cells.iter().zip(&fills).filter(|&(&c, &f)| c == CellState::Border && f < 0.3).count();
        let score = (weak, grid.cells.len());
        if score < best.1 {
            best = (off, score);
        }
    }
    best.0
}

// ═══════════════════════════════════════════════════════════════════════════
// SELLADO
// ═══════════════════════════════════════════════════════════════════════════

/// Pasa a `Border` las celdas `Inside` que quedaron a la vista: las que tienen
/// una celda `Outside` al lado o encima. Así el interior de ladrillos estándar
/// nunca asoma (un modelo alineado justo con la rejilla no trae celdas de borde).
/// Hacia abajo se sella todo menos la capa del suelo: una base plana de
/// ladrillos es buena base, pero bajo un voladizo no deben quedar a la vista.
/// Devuelve cuántas celdas cambió.
pub fn seal_grid(grid: &mut BrickGrid) -> usize {
    const SIDES: [CellPos; 5] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, 1, 0]];
    let exposed: Vec<CellPos> = grid
        .cells_in(CellState::Inside)
        .filter(|c| SIDES.iter().any(|d| grid.get([c[0] + d[0], c[1] + d[1], c[2] + d[2]]) == CellState::Outside) || (c[1] > 0 && grid.get([c[0], c[1] - 1, c[2]]) == CellState::Outside))
        .collect();
    for &c in &exposed {
        grid.set(c, CellState::Border);
    }
    exposed.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: Real, y: Real, z: Real) -> Vector3 {
        Vector3::new(x, y, z)
    }

    /// Caja cerrada con esquina mínima `min` y lados `d`
    fn cuboid(min: [Real; 3], d: [Real; 3]) -> Mesh {
        let p: Vec<Vector3> = (0..8)
            .map(|i| v(min[0] + d[0] * (i & 1) as Real, min[1] + d[1] * (i >> 1 & 1) as Real, min[2] + d[2] * (i >> 2 & 1) as Real))
            .collect();
        let t = [
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4], [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
        ];
        Mesh::from_triangles(&p, &t)
    }

    /// Esfera UV cerrada
    fn sphere(center: [Real; 3], r: Real, lat: usize, lon: usize) -> Mesh {
        let mut p = vec![v(center[0], center[1] + r, center[2])];
        for i in 1..lat {
            let th = std::f64::consts::PI * i as Real / lat as Real;
            for j in 0..lon {
                let ph = 2.0 * std::f64::consts::PI * j as Real / lon as Real;
                p.push(v(center[0] + r * th.sin() * ph.cos(), center[1] + r * th.cos(), center[2] + r * th.sin() * ph.sin()));
            }
        }
        p.push(v(center[0], center[1] - r, center[2]));
        let bottom = p.len() - 1;
        let ring = |i: usize, j: usize| 1 + (i - 1) * lon + j % lon;
        let mut t = Vec::new();
        for j in 0..lon {
            t.push([0, ring(1, j + 1), ring(1, j)]);
            t.push([bottom, ring(lat - 1, j), ring(lat - 1, j + 1)]);
        }
        for i in 1..lat - 1 {
            for j in 0..lon {
                t.push([ring(i, j), ring(i, j + 1), ring(i + 1, j)]);
                t.push([ring(i, j + 1), ring(i + 1, j + 1), ring(i + 1, j)]);
            }
        }
        Mesh::from_triangles(&p, &t)
    }

    #[test]
    fn aligned_cube_is_all_inside() {
        let g = voxelize(&cuboid([0.0; 3], [32.0, 9.6, 32.0]), &GridConfig::default()).unwrap();
        assert_eq!(g.size, [4, 3, 4]);
        // la superficie sobre la cara de una celda no cuenta como tocarla
        assert_eq!(g.count(CellState::Inside), 48);
        assert_eq!(g.count(CellState::Border), 0);
        assert_eq!(g.count(CellState::Outside), 0);
    }

    #[test]
    fn shifted_cube_has_border() {
        // corrido 3 mm en X, la rejilla (offset 0) parte de su esquina: igual alineada
        let g = voxelize(&cuboid([3.0, 0.0, 0.0], [32.0, 9.6, 32.0]), &GridConfig::default()).unwrap();
        assert_eq!(g.size, [4, 3, 4]);
        // con medio botón de corrimiento la rejilla se corre 4 mm: hay borde
        let cfg = GridConfig { offset: [0.5, 0.0], ..GridConfig::default() };
        let g = voxelize(&cuboid([3.0, 0.0, 0.0], [32.0, 9.6, 32.0]), &cfg).unwrap();
        assert_eq!(g.size, [5, 3, 4]);
        assert!(g.count(CellState::Border) > 0);
        assert!(g.count(CellState::Inside) > 0);
        // las dos columnas de los extremos son de borde (cubren 4 mm de 8 cada una)
        assert_eq!(g.get([0, 1, 1]), CellState::Border);
        assert_eq!(g.get([4, 1, 1]), CellState::Border);
        assert_eq!(g.get([2, 1, 1]), CellState::Inside);
    }

    #[test]
    fn sphere_volume_and_symmetry() {
        let m = sphere([0.0; 3], 20.0, 48, 64);
        let off = best_offset(&m, &BrickSystem::standard());
        let cfg = GridConfig { offset: [0.0, 0.0], ..GridConfig::default() };
        let g = voxelize(&m, &cfg).unwrap();
        assert!(g.count(CellState::Inside) > 0 && g.count(CellState::Border) > 0);
        let cell = 8.0 * 3.2 * 8.0;
        // el volumen real queda entre «solo dentro» y «dentro + borde»; con la
        // mitad del borde da cerca (celdas de 8 mm en una esfera de 20 mm de radio)
        let (vi, vb) = (g.count(CellState::Inside) as Real * cell, g.count(CellState::Border) as Real * cell);
        let real = 4.0 / 3.0 * std::f64::consts::PI * 8000.0;
        assert!(vi < real && real < vi + vb, "{vi} {vb} {real}");
        let est = vi + 0.5 * vb;
        assert!((est - real).abs() / real < 0.15, "est {est} real {real}");
        let [nx, ny, nz] = g.size;
        for y in 0..ny {
            for z in 0..nz {
                for x in 0..nx {
                    assert_eq!(g.get([x as i32, y as i32, z as i32]), g.get([(nx - 1 - x) as i32, y as i32, (nz - 1 - z) as i32]));
                }
            }
        }
        assert!(off.iter().all(|&o| o == 0.0 || o == 0.5));
        let stats = grid_stats(&g);
        assert_eq!(stats.inside + stats.border + stats.outside, g.cells.len());
        assert_eq!(stats.studs, [nx, nz]);
        assert!((stats.size_mm[1] - ny as Real * 3.2).abs() < 1e-9);
        let (b, i) = grid_preview(&g);
        assert!(b.num_faces() > 0 && i.num_faces() > 0);
    }

    #[test]
    fn seal_covers_sides_and_top() {
        let mut g = voxelize(&cuboid([0.0, 0.0, 0.0], [32.0, 9.6, 32.0]), &GridConfig::default()).unwrap();
        assert_eq!(g.count(CellState::Border), 0);
        // 4×3×4: por dentro queda 2×2 en las dos capas de abajo
        assert_eq!(seal_grid(&mut g), 48 - 8);
        assert_eq!(g.count(CellState::Inside), 8);
        assert_eq!(g.get([1, 0, 1]), CellState::Inside);
        assert_eq!(g.get([1, 2, 1]), CellState::Border);
        assert_eq!(seal_grid(&mut g), 0);
    }

    #[test]
    fn open_mesh_is_rejected() {
        let p = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)];
        let m = Mesh::from_triangles(&p, &[[0, 1, 2]]);
        assert!(matches!(voxelize(&m, &GridConfig::default()), Err(Print3dError::MeshNotClosed)));
        assert!(matches!(voxelize(&Mesh::new(), &GridConfig::default()), Err(Print3dError::EmptyMesh)));
    }

    #[test]
    fn fit_scale_for_cube() {
        let m = cuboid([0.0; 3], [10.0, 20.0, 40.0]);
        let s = BrickSystem::standard();
        assert!((fit_scale(&m, &s, GridTarget::HeightMm(40.0)) - 2.0).abs() < 1e-9);
        assert!((fit_scale(&m, &s, GridTarget::HeightPlates(10)) - 1.6).abs() < 1e-9);
        assert!((fit_scale(&m, &s, GridTarget::WidthStuds(10)) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn large_sphere_finishes() {
        let m = sphere([0.0; 3], 240.0, 200, 200);
        assert!(m.num_faces() > 70_000);
        let g = voxelize(&m, &GridConfig::default()).unwrap();
        assert_eq!(g.size[0], 60);
        assert!(g.size[1] >= 149);
        assert!(g.count(CellState::Inside) > 0);
    }
}
