//! Ladrillos estándar como mallas cerradas listas para imprimir
//!
//! Cada pieza sale con **Y hacia arriba** y la esquina mínima de su caja nominal en el
//! origen: ocupa `studs[0] * paso` en X, `plates * alto de placa` en Y (sin contar los
//! botones) y `studs[1] * paso` en Z. El cuerpo real se achica `side_gap` por lado.
//!
//! # Qué tolerancia recibe cada medida
//!
//! Con `e = fit.socket_extra()` (holgura + compensación de agujeros + agarre):
//!
//! - **Botón de arriba**: diámetro `fit.stud_diameter(system)` (el nominal menos
//!   `2 · contour_comp`).
//! - **Paredes exteriores**: se achican `contour_comp` por lado (los contornos salen anchos).
//! - **Hueco de abajo** (donde entran los botones de la pieza inferior): el ancho entre
//!   paredes es `n · paso − 2 · (side_gap + wall) + e`; en el redondo, el diámetro
//!   `paso − 2 · (side_gap + wall) + e`.
//! - **Tubos**: diámetro exterior `tube_outer − e − 2 · contour_comp` (tocan cuatro botones,
//!   así que se achican lo que se agranda el hueco) y diámetro interior
//!   `tube_inner + hole_comp` (es un agujero).
//! - **Barras**: diámetro `bar_diameter − e − 2 · contour_comp`.
//! - **Techo**: de `wall`, sin tolerancia (no toca nada).

use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error as MfError, MeshGL64};
use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;

use super::system::BrickSystem;
use super::types::{BrickFit, BrickKind, BrickShape};
use crate::error::{Print3dError, Result};

/// Segmentos de cada círculo (botones, tubos, redondo)
pub const BRICK_CIRCLE_SEGMENTS: i32 = 48;

/// Margen para que las restas pasen limpio por fuera de la pieza
const OVER: Real = 1.0;

type P2 = [Real; 2];
type V3 = [Real; 3];

// ═══════════════════════════════════════════════════════════════════════════
// API
// ═══════════════════════════════════════════════════════════════════════════

/// Malla cerrada de un ladrillo estándar: Y arriba, esquina mínima en el origen.
///
/// - `Block`: cualquier ancho × largo ≥ 1 y alto ≥ 1 placa.
/// - `Tile`: igual pero sin botones.
/// - `Round`: solo 1 × 1.
/// - `Slope` / `SlopeInverted`: al menos 2 botones en X y 2 placas de alto; la pendiente
///   baja hacia `+X`. En la pendiente la fila de `-X` conserva los botones; la invertida
///   tiene botones en todo el techo y el hueco solo bajo la fila de `-X`.
/// - `Corner`: solo 2 × 2; en L, falta la celda de `+X`, `+Z`.
pub fn brick_mesh(system: &BrickSystem, shape: &BrickShape, fit: &BrickFit) -> Result<Mesh> {
    let m = build(system, shape, fit)?;
    Ok(from_manifold(&m))
}

/// Formas comunes: ladrillos y placas de 1×1 a 2×8, baldosas, pendientes, redondo y esquina
pub fn brick_catalog() -> Vec<BrickShape> {
    const SIZES: [[u32; 2]; 11] = [[1, 1], [1, 2], [1, 3], [1, 4], [1, 6], [1, 8], [2, 2], [2, 3], [2, 4], [2, 6], [2, 8]];
    let mut out = Vec::new();
    for plates in [3, 1] {
        out.extend(SIZES.iter().map(|&[x, z]| BrickShape::block(x, z, plates)));
    }
    out.extend([[1, 1], [1, 2], [2, 2]].map(|studs| BrickShape { kind: BrickKind::Tile, studs, plates: 1 }));
    out.push(BrickShape { kind: BrickKind::Slope, studs: [2, 1], plates: 3 });
    out.push(BrickShape { kind: BrickKind::Slope, studs: [2, 2], plates: 3 });
    out.push(BrickShape { kind: BrickKind::Round, studs: [1, 1], plates: 3 });
    out.push(BrickShape { kind: BrickKind::Corner, studs: [2, 2], plates: 3 });
    out
}

// ═══════════════════════════════════════════════════════════════════════════
// CONSTRUCCIÓN
// ═══════════════════════════════════════════════════════════════════════════

fn invalid(msg: impl Into<String>) -> Print3dError {
    Print3dError::InvalidConfig(msg.into())
}

fn validate(system: &BrickSystem, shape: &BrickShape, fit: &BrickFit) -> Result<()> {
    let [sx, sz] = shape.studs;
    if sx == 0 || sz == 0 {
        return Err(invalid("el ladrillo necesita al menos 1 botón de ancho y de largo"));
    }
    if shape.plates == 0 {
        return Err(invalid("el ladrillo necesita al menos 1 placa de alto"));
    }
    match shape.kind {
        BrickKind::Round if shape.studs != [1, 1] => return Err(invalid("el ladrillo redondo solo existe de 1 × 1")),
        BrickKind::Corner if shape.studs != [2, 2] => return Err(invalid("la esquina solo existe de 2 × 2")),
        BrickKind::Slope | BrickKind::SlopeInverted if sx < 2 => return Err(invalid("la pendiente necesita al menos 2 botones en la dirección en que baja")),
        BrickKind::Slope | BrickKind::SlopeInverted if shape.plates < 2 => return Err(invalid("la pendiente necesita al menos 2 placas de alto")),
        _ => {}
    }
    if system.wall - fit.contour_comp <= 0.0 || system.side_gap + fit.contour_comp < 0.0 {
        return Err(invalid("la compensación de contorno deja las paredes sin grosor"));
    }
    let tube_wall = (system.tube_outer - fit.socket_extra() - 2.0 * fit.contour_comp) - (system.tube_inner + fit.hole_comp);
    if tube_wall <= 0.2 {
        return Err(invalid("con estas tolerancias el tubo de abajo queda sin pared"));
    }
    Ok(())
}

/// Celdas `(i, j)` (X, Z) que tienen botones abajo y arriba, según el tipo
fn footprint_cells(shape: &BrickShape) -> Vec<(u32, u32)> {
    let [sx, sz] = shape.studs;
    let all = |nx: u32| (0..nx).flat_map(move |i| (0..sz).map(move |j| (i, j))).collect::<Vec<_>>();
    match shape.kind {
        BrickKind::Round => vec![(0, 0)],
        BrickKind::Corner => vec![(0, 0), (1, 0), (0, 1)],
        BrickKind::SlopeInverted => all(1),
        _ => all(sx),
    }
}

fn build(system: &BrickSystem, shape: &BrickShape, fit: &BrickFit) -> Result<Manifold> {
    validate(system, shape, fit)?;
    let p = system.pitch;
    let [sx, sz] = shape.studs;
    let h = system.height(shape.plates);
    let wall = system.wall;
    let e = fit.socket_extra();
    let cc = fit.contour_comp;
    let g = system.side_gap + cc; // lo que se achica el contorno exterior por lado
    let (x0, z0, x1, z1) = (g, g, p * sx as Real - g, p * sz as Real - g);
    let roof = h - wall;
    let ins = system.side_gap + wall - e * 0.5; // pared interior respecto de la caja nominal
    let cells = footprint_cells(shape);
    let has = |i: i64, j: i64| i >= 0 && j >= 0 && cells.contains(&(i as u32, j as u32));

    // ── Cuerpo exterior y huella de la base (para el bisel)
    let c = fit.base_chamfer.max(0.0).min(h * 0.5).min(p * 0.25);
    let mut edges: Vec<(P2, P2)> = Vec::new();
    let mut limiter: Option<Manifold> = None; // techo inclinado del hueco
    let mut outer = match shape.kind {
        BrickKind::Block | BrickKind::Tile => {
            edges = rect_edges(x0, z0, x1, z1);
            boxed([x0, 0.0, z0], [x1, h, z1])
        }
        BrickKind::Round => {
            let r = (p - 2.0 * g) * 0.5;
            if c > 0.0 {
                cyl_y(p * 0.5, p * 0.5, r - c, r, 0.0, c).union(&cyl_y(p * 0.5, p * 0.5, r, r, c, h))
            } else {
                cyl_y(p * 0.5, p * 0.5, r, r, 0.0, h)
            }
        }
        BrickKind::Corner => {
            edges = vec![
                ([x0, z0], [2.0 * p - g, z0]),
                ([2.0 * p - g, z0], [2.0 * p - g, p]),
                ([2.0 * p - g, p], [p, p]),
                ([p, p], [p, 2.0 * p - g]),
                ([p, 2.0 * p - g], [x0, 2.0 * p - g]),
                ([x0, 2.0 * p - g], [x0, z0]),
            ];
            boxed([x0, 0.0, z0], [2.0 * p - g, h, p]).union(&boxed([x0, 0.0, z0], [p, h, 2.0 * p - g]))
        }
        BrickKind::Slope => {
            // Fila de -X a altura completa; de ahí baja hasta una placa en +X
            let low = system.plate_height;
            let poly = [[x0, 0.0], [x1, 0.0], [x1, low], [p, h], [x0, h]];
            edges = rect_edges(x0, z0, x1, z1);
            let m = (h - low) / (x1 - p);
            let shift = wall * (1.0 + m * m).sqrt();
            let lim = [[-OVER, -OVER], [p * sx as Real + OVER, -OVER], [p * sx as Real + OVER, low - shift - m * (p * sx as Real + OVER - x1)], [p, roof], [-OVER, roof]];
            limiter = Some(extrude_poly(&lim, [0.0; 3], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], -OVER, p * sz as Real + OVER));
            extrude_poly(&poly, [0.0; 3], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], z0, z1)
        }
        BrickKind::SlopeInverted => {
            // Techo plano con botones; abajo, la fila de -X es plana y de ahí el fondo sube hacia +X
            let top = h - system.plate_height;
            let poly = [[x0, 0.0], [p, 0.0], [x1, top], [x1, h], [x0, h]];
            // Solo la parte plana de la base lleva bisel (sin el borde de +X)
            edges = vec![([x0, z0], [p, z0]), ([p, z1], [x0, z1]), ([x0, z1], [x0, z0])];
            extrude_poly(&poly, [0.0; 3], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.], z0, z1)
        }
    };

    // ── Bisel de la base: se resta una cuña a lo largo de cada borde de la huella
    if c > 0.0 {
        for (a, b) in &edges {
            outer = outer.difference(&chamfer_strip(*a, *b, c));
        }
    }

    // ── Hueco de abajo
    let mut cavity = match shape.kind {
        BrickKind::Round => {
            let d = p - 2.0 * (system.side_gap + wall) + e;
            cyl_y(p * 0.5, p * 0.5, d * 0.5, d * 0.5, -OVER, roof)
        }
        BrickKind::Corner => boxed([ins, -OVER, ins], [2.0 * p - ins, roof, p - ins]).union(&boxed([ins, -OVER, ins], [p - ins, roof, 2.0 * p - ins])),
        BrickKind::SlopeInverted => boxed([ins, -OVER, ins], [p - ins, roof, p * sz as Real - ins]),
        _ => boxed([ins, -OVER, ins], [p * sx as Real - ins, roof, p * sz as Real - ins]),
    };
    if let Some(l) = &limiter {
        cavity = cavity.intersection(l);
    }

    // Tubos (vértices rodeados por cuatro celdas) o barras (piezas de 1 de ancho)
    let tube_d = system.tube_outer - e - 2.0 * cc;
    let tube_hole = system.tube_inner + fit.hole_comp;
    let bar_d = system.bar_diameter - e - 2.0 * cc;
    let (nx, nz) = match shape.kind {
        BrickKind::SlopeInverted => (1, sz),
        _ => (sx, sz),
    };
    let mut tubes: Vec<P2> = Vec::new();
    let mut bars: Vec<P2> = Vec::new();
    for i in 1..nx as i64 {
        for j in 1..nz as i64 {
            if has(i - 1, j - 1) && has(i, j - 1) && has(i - 1, j) && has(i, j) {
                tubes.push([p * i as Real, p * j as Real]);
            }
        }
    }
    if matches!(shape.kind, BrickKind::Block | BrickKind::Tile | BrickKind::Slope | BrickKind::SlopeInverted) {
        if nx == 1 && nz >= 2 {
            bars.extend((1..nz).map(|j| [p * 0.5, p * j as Real]));
        } else if nz == 1 && nx >= 2 {
            bars.extend((1..nx).map(|i| [p * i as Real, p * 0.5]));
        }
    }
    for t in &tubes {
        cavity = cavity.difference(&cyl_y(t[0], t[1], tube_d * 0.5, tube_d * 0.5, -OVER, h + OVER));
    }
    for b in &bars {
        cavity = cavity.difference(&cyl_y(b[0], b[1], bar_d * 0.5, bar_d * 0.5, -OVER, h + OVER));
    }
    for t in &tubes {
        let mut bore = cyl_y(t[0], t[1], tube_hole * 0.5, tube_hole * 0.5, -OVER, roof);
        if let Some(l) = &limiter {
            bore = bore.intersection(l);
        }
        cavity = cavity.union(&bore);
        if fit.forgiving {
            // Ranura vertical que parte el tubo en dos mitades que ceden
            let s = 0.6 * system.factor();
            let r = tube_d * 0.5 + 0.05;
            let top = (roof * 0.6).max(0.1);
            let mut slit = boxed([t[0] - r, -OVER, t[1] - s * 0.5], [t[0] + r, top, t[1] + s * 0.5]);
            if let Some(l) = &limiter {
                slit = slit.intersection(l);
            }
            cavity = cavity.union(&slit);
        }
    }

    let mut body = outer.difference(&cavity);

    // ── Botones de arriba
    if shape.kind != BrickKind::Tile {
        let stud_d = fit.stud_diameter(system);
        let mut studs: Option<Manifold> = None;
        for &(i, j) in &cells {
            let s = cyl_y(p * (i as Real + 0.5), p * (j as Real + 0.5), stud_d * 0.5, stud_d * 0.5, h - wall * 0.5, h + system.stud_height);
            studs = Some(match studs {
                Some(a) => a.union(&s),
                None => s,
            });
        }
        if let Some(mut studs) = studs {
            if fit.forgiving {
                // Botón hueco: el agujero baja hasta media pared del techo
                let hole_d = stud_d * 0.5;
                for &(i, j) in &cells {
                    studs = studs.difference(&cyl_y(p * (i as Real + 0.5), p * (j as Real + 0.5), hole_d * 0.5, hole_d * 0.5, h - wall * 0.25, h + system.stud_height + OVER));
                }
            }
            body = body.union(&studs);
        }
    }

    match body.status() {
        MfError::NoError if !body.is_empty() => Ok(body),
        MfError::NoError => Err(invalid("el ladrillo quedó vacío con estas medidas")),
        e => Err(invalid(format!("no se pudo construir el ladrillo ({e:?})"))),
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// GEOMETRÍA
// ═══════════════════════════════════════════════════════════════════════════

/// Bordes de un rectángulo en el plano XZ, antihorarios (X a la derecha, Z arriba)
fn rect_edges(x0: Real, z0: Real, x1: Real, z1: Real) -> Vec<(P2, P2)> {
    vec![([x0, z0], [x1, z0]), ([x1, z0], [x1, z1]), ([x1, z1], [x0, z1]), ([x0, z1], [x0, z0])]
}

pub(super) fn boxed(lo: V3, hi: V3) -> Manifold {
    Manifold::cube(Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]), false).translate(Vec3::new(lo[0], lo[1], lo[2]))
}

/// Cilindro (o tronco de cono) vertical entre `y0` e `y1`
pub(super) fn cyl_y(cx: Real, cz: Real, r0: Real, r1: Real, y0: Real, y1: Real) -> Manifold {
    Manifold::cylinder(y1 - y0, r0, r1, BRICK_CIRCLE_SEGMENTS).rotate(-90.0, 0.0, 0.0).translate(Vec3::new(cx, y0, cz))
}

/// Prisma convexo: el polígono `poly` (antihorario en `(u, v)` con `u × v = w`) se
/// extruye a lo largo de `w` entre `t0` y `t1`, desde el origen `o`
pub(super) fn extrude_poly(poly: &[P2], o: V3, u: V3, v: V3, w: V3, t0: Real, t1: Real) -> Manifold {
    let n = poly.len();
    let pt = |a: P2, t: Real| -> V3 { std::array::from_fn(|k| o[k] + u[k] * a[0] + v[k] * a[1] + w[k] * t) };
    let mut props = Vec::with_capacity(n * 6);
    for &a in poly {
        props.extend(pt(a, t0));
    }
    for &a in poly {
        props.extend(pt(a, t1));
    }
    let mut tris: Vec<u64> = Vec::new();
    for i in 1..n - 1 {
        tris.extend([n, n + i, n + i + 1].map(|x| x as u64));
        tris.extend([0, i + 1, i].map(|x| x as u64));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        tris.extend([i, j, n + j].map(|x| x as u64));
        tris.extend([i, n + j, n + i].map(|x| x as u64));
    }
    Manifold::from_mesh_gl64(&MeshGL64 { num_prop: 3, vert_properties: props, tri_verts: tris, ..Default::default() })
}

/// Cuña que se resta a lo largo del borde `a → b` (huella antihoraria) para biselar la base
fn chamfer_strip(a: P2, b: P2, c: Real) -> Manifold {
    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    let n = [u[1], -u[0]]; // hacia afuera
    // (d = profundidad hacia adentro, y); eje w va contra el borde, desde `b`
    let tri = [[-OVER, -OVER], [c + OVER, -OVER], [-OVER, c + OVER]];
    let eps = 1e-3;
    extrude_poly(&tri, [b[0], 0.0, b[1]], [-n[0], 0.0, -n[1]], [0.0, 1.0, 0.0], [-u[0], 0.0, -u[1]], -eps, len + eps)
}

pub(super) fn from_manifold(m: &Manifold) -> Mesh {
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

    fn bounds(m: &Mesh) -> ([Real; 3], [Real; 3]) {
        let mut lo = [Real::MAX; 3];
        let mut hi = [Real::MIN; 3];
        for v in &m.vertices {
            let p = [v.position.x(), v.position.y(), v.position.z()];
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        (lo, hi)
    }

    fn check_shape(system: &BrickSystem, shape: &BrickShape, fit: &BrickFit) {
        let name = shape.label();
        let m = brick_mesh(system, shape, fit).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(m.is_closed(), "{name}: no cierra");
        let v = m.volume();
        let [sx, sz] = shape.studs;
        let (bx, by, bz) = (system.pitch * sx as Real, system.height(shape.plates), system.pitch * sz as Real);
        assert!(v > 0.0, "{name}: volumen {v}");
        assert!(v < bx * by * bz, "{name}: volumen {v} no es menor que la caja {}", bx * by * bz);
        let (lo, hi) = bounds(&m);
        let tol = 1e-6;
        assert!(lo[0] >= -tol && lo[1] >= -tol && lo[2] >= -tol, "{name}: mínimo {lo:?}");
        assert!(hi[0] <= bx + tol && hi[2] <= bz + tol, "{name}: máximo {hi:?}");
        assert!(hi[1] <= by + system.stud_height + tol, "{name}: alto {}", hi[1]);
        if shape.kind == BrickKind::Tile {
            assert!(hi[1] <= by + tol, "{name}: la baldosa no lleva botones");
        } else {
            assert!(hi[1] > by + system.stud_height - 1e-3, "{name}: faltan botones");
        }
    }

    fn extras() -> Vec<BrickShape> {
        vec![
            BrickShape { kind: BrickKind::SlopeInverted, studs: [2, 2], plates: 3 },
            BrickShape { kind: BrickKind::SlopeInverted, studs: [3, 1], plates: 3 },
            BrickShape { kind: BrickKind::Slope, studs: [3, 2], plates: 2 },
            BrickShape { kind: BrickKind::Slope, studs: [2, 1], plates: 2 },
            BrickShape { kind: BrickKind::Corner, studs: [2, 2], plates: 1 },
        ]
    }

    #[test]
    fn catalog_closes_in_standard_and_double() {
        let cat = brick_catalog();
        assert!(cat.len() > 20);
        for system in [BrickSystem::standard(), BrickSystem::double()] {
            for shape in cat.iter().chain(extras().iter()) {
                check_shape(&system, shape, &BrickFit::fdm());
            }
        }
    }

    #[test]
    fn forgiving_and_resin_variants_close() {
        let system = BrickSystem::standard();
        let mut fit = BrickFit::fdm();
        fit.forgiving = true;
        for shape in [BrickShape::block(2, 4, 3), BrickShape::block(1, 3, 1), BrickShape { kind: BrickKind::Slope, studs: [2, 2], plates: 3 }, BrickShape { kind: BrickKind::Round, studs: [1, 1], plates: 3 }] {
            check_shape(&system, &shape, &fit);
        }
        check_shape(&system, &BrickShape::block(2, 2, 3), &BrickFit::resin());
        let mut comp = BrickFit::fdm();
        comp.contour_comp = 0.1;
        comp.base_chamfer = 0.0;
        check_shape(&system, &BrickShape::block(2, 2, 3), &comp);
    }

    #[test]
    fn invalid_shapes_are_rejected() {
        let (s, f) = (BrickSystem::standard(), BrickFit::fdm());
        let bad = [
            BrickShape::block(0, 2, 3),
            BrickShape::block(2, 2, 0),
            BrickShape { kind: BrickKind::Round, studs: [2, 1], plates: 3 },
            BrickShape { kind: BrickKind::Corner, studs: [3, 3], plates: 3 },
            BrickShape { kind: BrickKind::Slope, studs: [1, 2], plates: 3 },
            BrickShape { kind: BrickKind::Slope, studs: [2, 2], plates: 1 },
        ];
        for shape in bad {
            assert!(matches!(brick_mesh(&s, &shape, &f), Err(Print3dError::InvalidConfig(_))), "{shape:?}");
        }
    }

    #[test]
    fn stacked_bricks_do_not_overlap() {
        for system in [BrickSystem::standard(), BrickSystem::double()] {
            let fit = BrickFit::fdm();
            assert!(fit.socket_extra() > 0.0);
            let shape = BrickShape::block(2, 4, 3);
            let lower = build(&system, &shape, &fit).unwrap();
            let upper = build(&system, &shape, &fit).unwrap().translate(Vec3::new(0.0, system.brick_height(), 0.0));
            let both = lower.intersection(&upper);
            assert!(both.volume().abs() < 1e-6, "se pisan: {}", both.volume());
            // y sin juego no cabrían: con holgura negativa sí se pisarían
            let mut tight = fit;
            tight.stud_clearance = -0.4;
            let lower = build(&system, &shape, &tight).unwrap();
            let upper = build(&system, &shape, &tight).unwrap().translate(Vec3::new(0.0, system.brick_height(), 0.0));
            assert!(lower.intersection(&upper).volume() > 1e-3);
        }
    }

    #[test]
    fn clearance_changes_the_mesh() {
        let system = BrickSystem::standard();
        let shape = BrickShape::block(2, 2, 3);
        let mut a = BrickFit::fdm();
        let mut b = BrickFit::fdm();
        a.stud_clearance = 0.05;
        b.stud_clearance = 0.25;
        let (va, vb) = (brick_mesh(&system, &shape, &a).unwrap().volume(), brick_mesh(&system, &shape, &b).unwrap().volume());
        assert!((va - vb).abs() > 0.5, "{va} vs {vb}");
    }
}
