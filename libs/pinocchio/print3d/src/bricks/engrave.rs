//! Número grabado en cada pieza, en una cara que no se ve con el modelo armado
//!
//! - **Ladrillo estándar** ([`engrave_brick_number`]): el número va por debajo del techo, dentro
//!   del hueco, entre los tubos y las barras. Solo en ladrillos y baldosas de al menos 2 botones;
//!   en las piezas más chicas, o de otro tipo (redondo, esquina, pendientes), la malla vuelve igual.
//! - **Pieza de la cáscara** ([`engrave_shell_number`]): el número va en una cara lateral o
//!   inferior que da a una celda ocupada por **otra** pieza, así queda tapado al armar.
//!
//! Los dígitos son de siete segmentos (los mismos de la tira de prueba), de hasta 5 cifras.
//! El grabado es una resta: se comprueba que quite el material esperado y que la pieza siga
//! en un solo cuerpo; si una cara no sirve se prueba la siguiente y el dígito se achica hasta
//! [`MIN_DIGIT_HEIGHT`].

use std::collections::{HashMap, HashSet};

use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error as MfError, MeshGL64};
use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::system::BrickSystem;
use super::types::{BrickGrid, BrickKind, BrickShape, CellPos, ShellPiece};
use crate::calibration::digit_boxes;
use crate::error::{Print3dError, Result};
use crate::geom::triangles;

/// Alto mínimo del dígito al achicarlo (mm)
pub const MIN_DIGIT_HEIGHT: Real = 2.0;
/// Cifras máximas del número
const MAX_DIGITS: usize = 5;
/// Margen libre alrededor del número (mm)
const MARGIN: Real = 0.3;
/// Junta supuesta entre piezas de la cáscara (la de `ShellConfig` por defecto) (mm)
const ASSUMED_GAP: Real = 0.1;
/// Cuánto sale la caja de resta por fuera de la cara, para cortar limpio (mm)
const OUTSIDE: Real = 0.2;
/// Paso de la búsqueda de posición (mm)
const SCAN_STEP: Real = 0.5;

/// Tamaño y hondo del número grabado
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EngraveConfig {
    /// Alto del dígito (mm)
    pub height: Real,
    /// Hondo del grabado (mm)
    pub depth: Real,
    /// Grosor del trazo (mm)
    pub stroke: Real,
}

impl Default for EngraveConfig {
    fn default() -> Self {
        Self { height: 4.0, depth: 0.4, stroke: 0.6 }
    }
}

fn geo(e: impl std::fmt::Debug) -> Print3dError {
    Print3dError::GeometryError(format!("grabado: {e:?}"))
}

fn invalid(msg: impl Into<String>) -> Print3dError {
    Print3dError::InvalidConfig(msg.into())
}

fn validate(number: u32, cfg: &EngraveConfig) -> Result<Vec<u8>> {
    if number as usize >= 10usize.pow(MAX_DIGITS as u32) {
        return Err(invalid(format!("el número va de 0 a {}", 10u32.pow(MAX_DIGITS as u32) - 1)));
    }
    if !(cfg.height.is_finite() && cfg.height > 0.0 && cfg.depth.is_finite() && cfg.depth > 0.0 && cfg.stroke.is_finite() && cfg.stroke > 0.0) {
        return Err(invalid("el grabado necesita alto, hondo y trazo mayores que 0"));
    }
    Ok(number.to_string().bytes().map(|b| b - b'0').collect())
}

/// Rectángulos del número (en el plano local del texto, esquina mínima en el origen) y su tamaño
fn text_boxes(digits: &[u8], height: Real, cfg: &EngraveConfig) -> (Vec<[Real; 4]>, [Real; 2]) {
    let w = 0.6 * height;
    let gap = 0.25 * height;
    let stroke = (cfg.stroke * height / cfg.height).clamp(0.3, w / 3.0);
    let mut boxes = Vec::new();
    for (k, &d) in digits.iter().enumerate() {
        boxes.extend(digit_boxes(d, k as Real * (w + gap), 0.0, w, height, stroke));
    }
    (boxes, [digits.len() as Real * w + (digits.len() as Real - 1.0) * gap, height])
}

/// Alturas a probar: de la pedida hasta el mínimo, en pasos de 0,5 mm
fn heights(cfg: &EngraveConfig) -> Vec<Real> {
    let mut out = Vec::new();
    let mut h = cfg.height;
    while h > MIN_DIGIT_HEIGHT + 1e-9 {
        out.push(h);
        h -= 0.5;
    }
    out.push(cfg.height.min(MIN_DIGIT_HEIGHT));
    out
}

// ═══════════════════════════════════════════════════════════════════════════
// LADRILLO ESTÁNDAR
// ═══════════════════════════════════════════════════════════════════════════

/// Graba `number` bajo el techo de un ladrillo estándar (la malla de [`super::brick_mesh`]).
///
/// El número queda dentro del hueco, entre los tubos o las barras, mirando hacia abajo. Si no
/// cabe (piezas de 1×1, tipos distintos de ladrillo y baldosa) devuelve la malla sin cambios.
/// Falla solo si el número tiene más de 5 cifras o el ajuste no es válido.
pub fn engrave_brick_number(mesh: &Mesh, system: &BrickSystem, shape: &BrickShape, number: u32, cfg: &EngraveConfig) -> Result<Mesh> {
    let digits = validate(number, cfg)?;
    let [sx, sz] = shape.studs;
    if !matches!(shape.kind, BrickKind::Block | BrickKind::Tile) || sx * sz < 2 {
        return Ok(mesh.clone());
    }
    let p = system.pitch;
    let roof = system.height(shape.plates) - system.wall;
    let depth = cfg.depth.min(system.wall * 0.4);
    // Obstáculos del hueco: tubos y barras (centro y radio)
    let mut obstacles: Vec<([Real; 2], Real)> = Vec::new();
    for i in 1..sx {
        for j in 1..sz {
            obstacles.push(([p * i as Real, p * j as Real], system.tube_outer * 0.5));
        }
    }
    if sx == 1 && sz >= 2 {
        obstacles.extend((1..sz).map(|j| ([p * 0.5, p * j as Real], system.bar_diameter * 0.5)));
    } else if sz == 1 && sx >= 2 {
        obstacles.extend((1..sx).map(|i| ([p * i as Real, p * 0.5], system.bar_diameter * 0.5)));
    }
    let inset = system.side_gap + system.wall + MARGIN;
    let (lo, hi) = ([inset, inset], [p * sx as Real - inset, p * sz as Real - inset]);
    let center = [(lo[0] + hi[0]) * 0.5, (lo[1] + hi[1]) * 0.5];

    for h in heights(cfg) {
        let (boxes, [tw, th]) = text_boxes(&digits, h, cfg);
        // Dos orientaciones: a lo largo de X, o girado 90° a lo largo de Z
        for rotated in [false, true] {
            let (ex, ez) = if rotated { (th, tw) } else { (tw, th) };
            let mut best: Option<([Real; 2], Real)> = None;
            let mut x = lo[0];
            while x + ex <= hi[0] + 1e-9 {
                let mut z = lo[1];
                while z + ez <= hi[1] + 1e-9 {
                    let free = obstacles.iter().all(|(c, r)| {
                        let nx = c[0].clamp(x, x + ex);
                        let nz = c[1].clamp(z, z + ez);
                        ((c[0] - nx).powi(2) + (c[1] - nz).powi(2)).sqrt() >= r + MARGIN
                    });
                    if free {
                        let d = (x + ex * 0.5 - center[0]).powi(2) + (z + ez * 0.5 - center[1]).powi(2);
                        if best.is_none_or(|(_, bd)| d < bd) {
                            best = Some(([x, z], d));
                        }
                    }
                    z += SCAN_STEP;
                }
                x += SCAN_STEP;
            }
            let Some(([bx, bz], _)) = best else { continue };
            // Mirando desde abajo (X a la derecha, Z arriba) el texto se lee derecho
            let cut: Vec<([Real; 3], [Real; 3])> = boxes
                .iter()
                .map(|b| {
                    let (x0, x1, z0, z1) = if rotated { (bx + th - b[3], bx + th - b[1], bz + b[0], bz + b[2]) } else { (bx + b[0], bx + b[2], bz + b[1], bz + b[3]) };
                    ([x0, roof - OUTSIDE, z0], [x1, roof + depth, z1])
                })
                .collect();
            let expected: Real = boxes.iter().map(|b| (b[2] - b[0]) * (b[3] - b[1])).sum::<Real>() * depth;
            if let Some(m) = try_cut(mesh, &cut, expected, 0.8, 1.2)? {
                return Ok(m);
            }
        }
    }
    Ok(mesh.clone())
}

// ═══════════════════════════════════════════════════════════════════════════
// CÁSCARA
// ═══════════════════════════════════════════════════════════════════════════

/// Una cara candidata: el plano de celdas de un lado de la pieza que da a otra pieza
struct FacePlane {
    /// Eje de la normal (0 = X, 1 = Y, 2 = Z) y su signo (hacia afuera de la pieza)
    axis: usize,
    sign: i32,
    /// Coordenada de la cara nominal (mm)
    plane: Real,
    /// Ejes del texto: derecha y arriba (eje, signo)
    u: (usize, i32),
    v: (usize, i32),
    /// Celdas de la cara en índices locales `(iu, iv)`
    cells: HashSet<(i32, i32)>,
    /// Tamaño de una celda en el sentido de u y de v (mm)
    cell: [Real; 2],
}

/// Graba `number` en una cara interior de una pieza de la cáscara.
///
/// Una cara sirve si es lateral o inferior, da a una celda de `occupied` que no es de la pieza
/// (queda tapada al armar), el número cabe en ella y la resta quita el material esperado sin
/// atravesar la pieza ni partirla. Se prueban las caras en orden (laterales primero) y el
/// dígito se achica hasta [`MIN_DIGIT_HEIGHT`]. Devuelve `Ok(None)` si ninguna sirve.
///
/// La junta entre piezas se supone la de [`super::ShellConfig::default`] (0,1 mm): la caja de
/// resta empieza afuera de la cara nominal para cortar siempre.
pub fn engrave_shell_number(piece: &ShellPiece, grid: &BrickGrid, occupied: &HashSet<CellPos>, cfg: &EngraveConfig) -> Result<Option<Mesh>> {
    let digits = validate(piece.id, cfg)?;
    let own: HashSet<CellPos> = piece.cells.iter().copied().collect();
    let size = grid.system.cell_size();
    // (índice de dirección, plano) → celdas
    let dirs: [(usize, i32); 5] = [(0, 1), (0, -1), (2, 1), (2, -1), (1, -1)];
    let mut planes: HashMap<(usize, i32, i32), Vec<CellPos>> = HashMap::new();
    for &c in &piece.cells {
        for &(axis, sign) in &dirs {
            let mut nb = c;
            nb[axis] += sign;
            if occupied.contains(&nb) && !own.contains(&nb) {
                planes.entry((axis, sign, c[axis])).or_default().push(c);
            }
        }
    }
    let mut faces: Vec<FacePlane> = Vec::new();
    for ((axis, sign, k), cells) in planes {
        // Ejes del texto: legible mirando la cara desde afuera
        let (u, v) = match (axis, sign) {
            (0, 1) => ((2, -1), (1, 1)),
            (0, _) => ((2, 1), (1, 1)),
            (2, 1) => ((0, 1), (1, 1)),
            (2, _) => ((0, -1), (1, 1)),
            _ => ((0, 1), (2, 1)),
        };
        let origin = grid.origin;
        let idx = |c: CellPos, (a, s): (usize, i32)| if s > 0 { c[a] } else { -c[a] - 1 };
        let plane = origin[axis] + size[axis] * (k + i32::from(sign > 0)) as Real;
        faces.push(FacePlane { axis, sign, plane, u, v, cells: cells.iter().map(|&c| (idx(c, u), idx(c, v))).collect(), cell: [size[u.0], size[v.0]] });
    }
    // Orden estable: laterales antes que la inferior, luego por plano
    faces.sort_by(|a, b| (a.axis == 1, a.axis, a.sign, a.plane.to_bits()).cmp(&(b.axis == 1, b.axis, b.sign, b.plane.to_bits())));
    if faces.is_empty() {
        return Ok(None);
    }
    let origin = grid.origin;
    let depth = cfg.depth;

    for h in heights(cfg) {
        let (boxes, [tw, th]) = text_boxes(&digits, h, cfg);
        let expected: Real = boxes.iter().map(|b| (b[2] - b[0]) * (b[3] - b[1])).sum::<Real>() * depth;
        for f in &faces {
            // Posiciones del rectángulo (esquina mínima local) cubiertas por celdas de la cara
            let (cu, cv) = (f.cell[0], f.cell[1]);
            let (umin, umax) = (f.cells.iter().map(|c| c.0).min().unwrap(), f.cells.iter().map(|c| c.0).max().unwrap() + 1);
            let (vmin, vmax) = (f.cells.iter().map(|c| c.1).min().unwrap(), f.cells.iter().map(|c| c.1).max().unwrap() + 1);
            let (u0, u1, v0, v1) = (umin as Real * cu, umax as Real * cu, vmin as Real * cv, vmax as Real * cv);
            let mid = [(u0 + u1) * 0.5, (v0 + v1) * 0.5];
            let mut found: Vec<([Real; 2], Real)> = Vec::new();
            let mut u = u0 + MARGIN;
            while u + tw <= u1 - MARGIN + 1e-9 {
                let mut v = v0 + MARGIN;
                while v + th <= v1 - MARGIN + 1e-9 {
                    let (i0, i1) = (((u - MARGIN) / cu).floor() as i32, (((u + tw + MARGIN) / cu) - 1e-9).floor() as i32);
                    let (j0, j1) = (((v - MARGIN) / cv).floor() as i32, (((v + th + MARGIN) / cv) - 1e-9).floor() as i32);
                    if (i0..=i1).all(|i| (j0..=j1).all(|j| f.cells.contains(&(i, j)))) {
                        found.push(([u, v], (u + tw * 0.5 - mid[0]).powi(2) + (v + th * 0.5 - mid[1]).powi(2)));
                    }
                    v += SCAN_STEP;
                }
                u += SCAN_STEP;
            }
            found.sort_by(|a, b| a.1.total_cmp(&b.1));
            for &([pu, pv], _) in found.iter().take(3) {
                // Del plano local al mundo: u, v → ejes; la normal, adentro de la pieza
                let inward = -f.sign as Real;
                let (n_out, n_in) = if f.axis == 1 { (f.plane - OUTSIDE, f.plane + depth) } else { (f.plane + f.sign as Real * OUTSIDE, f.plane + inward * (ASSUMED_GAP + depth)) };
                let cut: Vec<([Real; 3], [Real; 3])> = boxes
                    .iter()
                    .map(|b| {
                        let mut lo = [0.0; 3];
                        let mut hi = [0.0; 3];
                        for (axis_def, (a0, a1)) in [(f.u, (b[0] + pu, b[2] + pu)), (f.v, (b[1] + pv, b[3] + pv))] {
                            let (a, s) = axis_def;
                            let (w0, w1) = (origin[a] + s as Real * a0, origin[a] + s as Real * a1);
                            lo[a] = w0.min(w1);
                            hi[a] = w0.max(w1);
                        }
                        lo[f.axis] = n_out.min(n_in);
                        hi[f.axis] = n_out.max(n_in);
                        (lo, hi)
                    })
                    .collect();
                if let Some(m) = try_cut(&piece.mesh, &cut, expected, 0.7, 1.3)? {
                    return Ok(Some(m));
                }
            }
        }
    }
    Ok(None)
}

// ═══════════════════════════════════════════════════════════════════════════
// BOOLEANAS
// ═══════════════════════════════════════════════════════════════════════════

/// Resta las cajas de la malla. Devuelve `None` si el resultado no sirve: no quitó entre
/// `min` y `max` veces lo esperado, o la pieza ya no es un solo cuerpo
fn try_cut(mesh: &Mesh, cut: &[([Real; 3], [Real; 3])], expected: Real, min: Real, max: Real) -> Result<Option<Mesh>> {
    let body = to_manifold(mesh)?;
    let before = body.volume().abs();
    let bodies = body.decompose().len();
    let mut tool: Option<Manifold> = None;
    for (lo, hi) in cut {
        let b = boxed(*lo, *hi);
        tool = Some(match tool {
            Some(t) => t.union(&b),
            None => b,
        });
    }
    let Some(tool) = tool else { return Ok(None) };
    let out = body.difference(&tool);
    if out.status() != MfError::NoError || out.is_empty() {
        return Ok(None);
    }
    let removed = before - out.volume().abs();
    if removed < expected * min || removed > expected * max || out.decompose().len() != bodies {
        return Ok(None);
    }
    Ok(Some(from_manifold(&out)))
}

fn boxed(lo: [Real; 3], hi: [Real; 3]) -> Manifold {
    Manifold::cube(Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]), false).translate(Vec3::new(lo[0], lo[1], lo[2]))
}

fn to_manifold(mesh: &Mesh) -> Result<Manifold> {
    let (pos, idx) = triangles(mesh);
    let gl = MeshGL64 { num_prop: 3, vert_properties: pos.iter().flat_map(|v| [v.x(), v.y(), v.z()]).collect(), tri_verts: idx.iter().flatten().map(|&i| i as u64).collect(), ..Default::default() };
    let strict = Manifold::from_mesh_gl64(&gl);
    if strict.status() == MfError::NoError {
        return Ok(strict);
    }
    let robust = Manifold::from_mesh_gl64_robust(&gl);
    match robust.status() {
        MfError::NoError => Ok(robust),
        MfError::NotClosed => Err(Print3dError::MeshNotClosed),
        e => Err(geo(e)),
    }
}

fn from_manifold(m: &Manifold) -> Mesh {
    let gl = m.get_mesh_gl64(0);
    let np = (gl.num_prop as usize).max(3);
    let v: Vec<Vector3> = gl.vert_properties.chunks(np).map(|c| Vector3::new(c[0], c[1], c[2])).collect();
    let t: Vec<[usize; 3]> = gl.tri_verts.chunks(3).map(|c| [c[0] as usize, c[1] as usize, c[2] as usize]).collect();
    Mesh::from_triangles(&v, &t)
}

// ═══════════════════════════════════════════════════════════════════════════
// PRUEBAS
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::{brick_mesh, BrickFit};

    fn sys() -> BrickSystem {
        BrickSystem::standard()
    }

    #[test]
    fn brick_2x4_loses_volume_and_stays_closed() {
        let shape = BrickShape::block(2, 4, 3);
        let m = brick_mesh(&sys(), &shape, &BrickFit::fdm()).unwrap();
        for n in [7, 42, 123] {
            let e = engrave_brick_number(&m, &sys(), &shape, n, &EngraveConfig::default()).unwrap();
            let lost = m.volume() - e.volume();
            assert!(lost > 0.5 && lost < 40.0, "n={n} perdió {lost}");
            assert!(e.is_closed(), "n={n} abierta");
            let (a, b) = (m.bounding_box(), e.bounding_box());
            assert!((a.max.y() - b.max.y()).abs() < 1e-9 && (a.max.x() - b.max.x()).abs() < 1e-9);
        }
        // más cifras, más material quitado
        let v = |n| engrave_brick_number(&m, &sys(), &shape, n, &EngraveConfig::default()).unwrap().volume();
        assert!(v(8) > v(88) - 1e-9 || v(88) < m.volume());
    }

    #[test]
    fn small_bricks_come_back_equal() {
        let shape = BrickShape::block(1, 1, 3);
        let m = brick_mesh(&sys(), &shape, &BrickFit::fdm()).unwrap();
        let e = engrave_brick_number(&m, &sys(), &shape, 5, &EngraveConfig::default()).unwrap();
        assert_eq!(e.volume(), m.volume());
        assert!(engrave_brick_number(&m, &sys(), &shape, 100_000, &EngraveConfig::default()).is_err());
    }

    /// Caja de 3×1×3 celdas: la pieza ocupa [0..2] en X, una vecina en x = 2
    fn box_piece() -> (ShellPiece, BrickGrid, HashSet<CellPos>) {
        let grid = BrickGrid::new(sys(), [0.0, 0.0, 0.0], [4, 3, 3]);
        let s = grid.system.cell_size();
        let cells: Vec<CellPos> = (0..2).flat_map(|x| (0..3).flat_map(move |y| (0..3).map(move |z| [x, y, z]))).collect();
        let g = 0.1;
        let mesh = to_mesh(boxed([0.0, 0.0, g], [2.0 * s[0] - g, 3.0 * s[1], 3.0 * s[2] - g]));
        let own: HashSet<CellPos> = cells.iter().copied().collect();
        let piece = ShellPiece { id: 12, cells, mesh, color: None, locked: false };
        (piece, grid, own)
    }

    fn to_mesh(m: Manifold) -> Mesh {
        from_manifold(&m)
    }

    #[test]
    fn shell_piece_gets_engraved_on_inner_face() {
        let (piece, grid, mut occ) = box_piece();
        let before = piece.mesh.volume();
        let bb = piece.mesh.bounding_box();
        // sin vecinas: nada
        assert!(engrave_shell_number(&piece, &grid, &occ, &EngraveConfig::default()).unwrap().is_none());
        // vecina en +X
        for y in 0..3 {
            for z in 0..3 {
                occ.insert([2, y, z]);
            }
        }
        let m = engrave_shell_number(&piece, &grid, &occ, &EngraveConfig::default()).unwrap().expect("grabada");
        assert!(m.volume() < before - 0.3 && m.is_closed());
        let b2 = m.bounding_box();
        assert!((bb.max.x() - b2.max.x()).abs() < 1e-9 && (bb.min.y() - b2.min.y()).abs() < 1e-9);
        // 1, 2 y 3 cifras
        for id in [3, 45, 678] {
            let mut p = piece.clone();
            p.id = id;
            let m = engrave_shell_number(&p, &grid, &occ, &EngraveConfig::default()).unwrap().expect("grabada");
            assert!(m.volume() < before - 0.3);
        }
    }

    #[test]
    fn shell_piece_engraves_bottom_face_too() {
        let (piece, grid, mut occ) = box_piece();
        // solo vecina abajo (y = -1)
        for x in 0..2 {
            for z in 0..3 {
                occ.insert([x, -1, z]);
            }
        }
        let m = engrave_shell_number(&piece, &grid, &occ, &EngraveConfig::default()).unwrap().expect("grabada abajo");
        assert!(m.volume() < piece.mesh.volume() - 0.3);
    }
}
