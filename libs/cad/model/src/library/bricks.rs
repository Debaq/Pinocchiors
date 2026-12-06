//! Ladrillos de encaje (PLAN_LADRILLOS L1): bloque, placa, baldosa, pendiente,
//! pendiente invertida, redondo y esquina como sólidos exactos, con las mismas
//! medidas y tolerancias que las mallas de `pinocchio_print3d::brick_mesh`
//! (lo que recibe cada medida está en el encabezado de `bricks/parts.rs`).
//!
//! Marco: origen en el centro de la base, Z hacia arriba (los botones), X a lo
//! ancho (el primer número de la medida) e Y a lo largo. Puesto en una cara, se
//! apoya en ella con la base.
//!
//! Variante: «AxL» o «AxLxP» (ancho y largo en botones, alto en placas; sin
//! alto, el del tipo) y «-d» al final para el tamaño doble (16 mm).
//! [`LibraryPart::brick`] manda sobre el tamaño y el encaje: lo usa Ladrillos
//! al abrir una pieza del modelo en Diseñar, con el encaje medido de la impresora.

use cad_occt::{Frame, Shape};
use pinocchio_print3d::{BrickFit, BrickKind, BrickShape, BrickSystem};
use serde::{Deserialize, Serialize};

use super::{Category, Item, LibraryPart, R, def, variants};
use crate::geom::{P3, add, scale};
use crate::standard::{Local, e};

/// Medidas y encaje de un ladrillo puesto desde Ladrillos (manda sobre la variante)
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrickSetup {
    pub system: BrickSystem,
    pub fit: BrickFit,
}

/// Margen para que las restas pasen limpio por fuera de la pieza (como en `parts.rs`)
const OVER: f64 = 1.0;

/// Los tipos del catálogo: id, nombre, tipo, alto de fábrica en placas, medidas de muestra, descripción
const KINDS: &[(&str, &str, BrickKind, u32, &[&str], &str)] = &[
    ("brick_block", "Ladrillo", BrickKind::Block, 3, &["2x4", "1x1", "1x2", "1x4", "2x2"], "Ladrillo de encaje con botones arriba y tubos abajo; calza con los ladrillos compatibles"),
    ("brick_plate", "Placa de ladrillo", BrickKind::Block, 1, &["2x4", "1x1", "1x2", "1x4", "2x2"], "Un tercio de ladrillo de alto, con botones"),
    ("brick_tile", "Baldosa de ladrillo", BrickKind::Tile, 1, &["2x2", "1x1", "1x2"], "Placa lisa, sin botones arriba"),
    ("brick_slope", "Ladrillo pendiente", BrickKind::Slope, 3, &["2x2", "2x1"], "Baja hacia un costado; la fila de atrás conserva los botones"),
    ("brick_slope_inverted", "Ladrillo pendiente invertida", BrickKind::SlopeInverted, 3, &["2x2", "2x1"], "Voladizo hacia un costado, con botones en todo el techo"),
    ("brick_round", "Ladrillo redondo", BrickKind::Round, 3, &["1x1"], "Redondo de 1 × 1"),
    ("brick_corner", "Ladrillo esquina", BrickKind::Corner, 3, &["2x2"], "Esquina en L de 2 × 2"),
];

fn kind_of(item: &str) -> Option<&'static (&'static str, &'static str, BrickKind, u32, &'static [&'static str], &'static str)> {
    KINDS.iter().find(|k| k.0 == item)
}

/// Es un ladrillo de la biblioteca
pub(crate) fn is_brick(item: &str) -> bool {
    kind_of(item).is_some()
}

/// Forma, medidas y encaje de un ladrillo de la biblioteca
pub fn brick_spec(p: &LibraryPart) -> R<(BrickShape, BrickSystem, BrickFit)> {
    let &(_, name, kind, plates, presets, _) = kind_of(&p.item).ok_or_else(|| format!("No conozco la pieza «{}»", p.item))?;
    let id = if p.variant.is_empty() { presets[0] } else { p.variant.as_str() };
    let (size, double) = match id.strip_suffix("-d") {
        Some(s) => (s, true),
        None => (id, false),
    };
    let nums: Vec<u32> = size.split('x').map(|n| n.trim().parse::<u32>()).collect::<Result<_, _>>().map_err(|_| format!("Medida de ladrillo no válida: «{id}» (va como 2x4 o 2x4x3)"))?;
    let (studs, plates) = match nums[..] {
        [a, b] => ([a, b], plates),
        [a, b, h] => ([a, b], h),
        _ => return Err(format!("Medida de ladrillo no válida: «{id}» (va como 2x4 o 2x4x3)")),
    };
    if studs[0] > 32 || studs[1] > 32 || plates > 36 {
        return Err(format!("{name}: hasta 32 × 32 botones y 36 placas de alto"));
    }
    let (system, mut fit) = match p.brick {
        Some(b) => (b.system, b.fit),
        None => (if double { BrickSystem::double() } else { BrickSystem::standard() }, BrickFit::fdm()),
    };
    if p.brick.is_none() && p.clearance > 0.0 {
        fit.stud_clearance = p.clearance;
    }
    Ok((BrickShape { kind, studs, plates }, system, fit))
}

/// «Ladrillo · 2 × 4», «Placa de ladrillo · 1 × 2 · doble», «Ladrillo · 2 × 2 · 6 placas»
pub(crate) fn describe(p: &LibraryPart) -> Option<String> {
    let &(_, name, _, plates, _, _) = kind_of(&p.item)?;
    let Ok((shape, system, _)) = brick_spec(p) else { return Some(name.to_string()) };
    let mut out = format!("{name} · {} × {}", shape.studs[0], shape.studs[1]);
    if shape.plates != plates {
        out.push_str(&format!(" · {} placas", shape.plates));
    }
    match system.scale {
        pinocchio_print3d::BrickScale::Standard => {}
        pinocchio_print3d::BrickScale::Double => out.push_str(" · doble"),
        pinocchio_print3d::BrickScale::Custom(pitch) => out.push_str(&format!(" · paso {} mm", super::fmt_mm(pitch))),
    }
    Some(out)
}

pub(crate) fn items() -> Vec<Item> {
    KINDS
        .iter()
        .map(|&(id, name, _, _, presets, description)| {
            let list: Vec<(String, String)> = presets.iter().map(|v| ((*v).to_string(), v.replace('x', " × "))).collect();
            let v = variants(&list.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>());
            def(id, Category::Bricks, name, description, v, None, "#c8362e", build, None, None)
        })
        .collect()
}

// ═══════════════════════════════════════════════════════════════════════════
// CONSTRUCCIÓN (la misma que `pinocchio_print3d` hace con mallas)
// ═══════════════════════════════════════════════════════════════════════════

/// Las cuentas van en las coordenadas de `parts.rs` (Y arriba, esquina mínima de
/// la caja nominal en el origen) y se llevan al marco local: X → x, Y → z y
/// Z → −y, con el centro de la base en el origen.
struct Place<'a> {
    l: &'a Local,
    cx: f64,
    cz: f64,
}

impl Place<'_> {
    fn p(&self, q: [f64; 3]) -> P3 {
        self.l.p(q[0] - self.cx, self.cz - q[2], q[1])
    }

    fn d(&self, v: [f64; 3]) -> P3 {
        add(scale(self.l.x, v[0]), add(scale(self.l.y, -v[2]), scale(self.l.z, v[1])))
    }

    fn boxed(&self, lo: [f64; 3], hi: [f64; 3]) -> R<Shape> {
        super::bx(self.l, lo[0] - self.cx, self.cz - lo[2], lo[1], hi[0] - lo[0], -(hi[2] - lo[2]), hi[1] - lo[1])
    }

    /// Cilindro (o tronco de cono) vertical entre `y0` e `y1`
    fn cyl(&self, x: f64, z: f64, r0: f64, r1: f64, y0: f64, y1: f64) -> R<Shape> {
        if (r0 - r1).abs() < 1e-12 {
            return super::cyl(self.l, x - self.cx, self.cz - z, y0, r0, y1 - y0);
        }
        Shape::cone(Frame { origin: self.p([x, y0, z]), z: self.l.z, x: self.l.x }, r0, r1, y1 - y0).map_err(e)
    }

    /// Prisma del polígono `poly` (en `(u, v)` desde `o`) a lo largo de `w`, entre `t0` y `t1`
    fn extrude(&self, poly: &[[f64; 2]], o: [f64; 3], u: [f64; 3], v: [f64; 3], w: [f64; 3], t0: f64, t1: f64) -> R<Shape> {
        let pts: Vec<P3> = poly.iter().map(|a| self.p(std::array::from_fn(|k| o[k] + u[k] * a[0] + v[k] * a[1] + w[k] * t0))).collect();
        Shape::polygon(&pts).map_err(e)?.prism(self.d(w.map(|c| c * (t1 - t0)))).map_err(e)
    }
}

fn fuse(shapes: Vec<Shape>) -> R<Option<Shape>> {
    if shapes.is_empty() { Ok(None) } else { super::fuse(shapes).map(Some) }
}

fn validate(system: &BrickSystem, shape: &BrickShape, fit: &BrickFit) -> R<()> {
    let [sx, sz] = shape.studs;
    if sx == 0 || sz == 0 {
        return Err("el ladrillo necesita al menos 1 botón de ancho y de largo".into());
    }
    if shape.plates == 0 {
        return Err("el ladrillo necesita al menos 1 placa de alto".into());
    }
    match shape.kind {
        BrickKind::Round if shape.studs != [1, 1] => return Err("el ladrillo redondo solo existe de 1 × 1".into()),
        BrickKind::Corner if shape.studs != [2, 2] => return Err("la esquina solo existe de 2 × 2".into()),
        BrickKind::Slope | BrickKind::SlopeInverted if sx < 2 => return Err("la pendiente necesita al menos 2 botones en la dirección en que baja".into()),
        BrickKind::Slope | BrickKind::SlopeInverted if shape.plates < 2 => return Err("la pendiente necesita al menos 2 placas de alto".into()),
        _ => {}
    }
    if system.wall - fit.contour_comp <= 0.0 || system.side_gap + fit.contour_comp < 0.0 {
        return Err("la compensación de contorno deja las paredes sin grosor".into());
    }
    let tube_wall = (system.tube_outer - fit.socket_extra() - 2.0 * fit.contour_comp) - (system.tube_inner + fit.hole_comp);
    if tube_wall <= 0.2 {
        return Err("con estas tolerancias el tubo de abajo queda sin pared".into());
    }
    Ok(())
}

/// Celdas `(i, j)` (X, Z) con botones abajo y arriba, según el tipo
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

/// Bordes de un rectángulo en el plano XZ, antihorarios
fn rect_edges(x0: f64, z0: f64, x1: f64, z1: f64) -> Vec<([f64; 2], [f64; 2])> {
    vec![([x0, z0], [x1, z0]), ([x1, z0], [x1, z1]), ([x1, z1], [x0, z1]), ([x0, z1], [x0, z0])]
}

/// Cuña que se resta a lo largo del borde `a → b` de la huella para biselar la base
fn chamfer_strip(pl: &Place, a: [f64; 2], b: [f64; 2], c: f64) -> R<Shape> {
    let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
    let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
    let n = [u[1], -u[0]]; // hacia afuera
    let tri = [[-OVER, -OVER], [c + OVER, -OVER], [-OVER, c + OVER]];
    let eps = 1e-3;
    pl.extrude(&tri, [b[0], 0.0, b[1]], [-n[0], 0.0, -n[1]], [0.0, 1.0, 0.0], [-u[0], 0.0, -u[1]], -eps, len + eps)
}

fn build(l: &Local, part: &LibraryPart) -> R<Shape> {
    let (shape, system, fit) = brick_spec(part)?;
    brick_solid(l, &system, &shape, &fit)
}

/// El ladrillo en el marco `l` (origen en el centro de la base, Z arriba)
pub(crate) fn brick_solid(l: &Local, system: &BrickSystem, shape: &BrickShape, fit: &BrickFit) -> R<Shape> {
    validate(system, shape, fit)?;
    let p = system.pitch;
    let [sx, sz] = shape.studs;
    let pl = Place { l, cx: p * sx as f64 * 0.5, cz: p * sz as f64 * 0.5 };
    let h = system.height(shape.plates);
    let wall = system.wall;
    let ex = fit.socket_extra();
    let cc = fit.contour_comp;
    let g = system.side_gap + cc;
    let (x0, z0, x1, z1) = (g, g, p * sx as f64 - g, p * sz as f64 - g);
    let roof = h - wall;
    let ins = system.side_gap + wall - ex * 0.5;
    let cells = footprint_cells(shape);
    let has = |i: i64, j: i64| i >= 0 && j >= 0 && cells.contains(&(i as u32, j as u32));
    let (ax, ay, az) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);

    // ── Cuerpo exterior y huella de la base (para el bisel)
    let c = fit.base_chamfer.max(0.0).min(h * 0.5).min(p * 0.25);
    let mut edges: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut limiter: Option<Shape> = None;
    let mut outer = match shape.kind {
        BrickKind::Block | BrickKind::Tile => {
            edges = rect_edges(x0, z0, x1, z1);
            pl.boxed([x0, 0.0, z0], [x1, h, z1])?
        }
        BrickKind::Round => {
            let r = (p - 2.0 * g) * 0.5;
            if c > 0.0 {
                pl.cyl(p * 0.5, p * 0.5, r - c, r, 0.0, c)?.union(&pl.cyl(p * 0.5, p * 0.5, r, r, c, h)?).map_err(e)?
            } else {
                pl.cyl(p * 0.5, p * 0.5, r, r, 0.0, h)?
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
            pl.boxed([x0, 0.0, z0], [2.0 * p - g, h, p])?.union(&pl.boxed([x0, 0.0, z0], [p, h, 2.0 * p - g])?).map_err(e)?
        }
        BrickKind::Slope => {
            let low = system.plate_height;
            let poly = [[x0, 0.0], [x1, 0.0], [x1, low], [p, h], [x0, h]];
            edges = rect_edges(x0, z0, x1, z1);
            let m = (h - low) / (x1 - p);
            let shift = wall * (1.0 + m * m).sqrt();
            let far = p * sx as f64 + OVER;
            let lim = [[-OVER, -OVER], [far, -OVER], [far, low - shift - m * (far - x1)], [p, roof], [-OVER, roof]];
            limiter = Some(pl.extrude(&lim, [0.0; 3], ax, ay, az, -OVER, p * sz as f64 + OVER)?);
            pl.extrude(&poly, [0.0; 3], ax, ay, az, z0, z1)?
        }
        BrickKind::SlopeInverted => {
            let top = h - system.plate_height;
            let poly = [[x0, 0.0], [p, 0.0], [x1, top], [x1, h], [x0, h]];
            edges = vec![([x0, z0], [p, z0]), ([p, z1], [x0, z1]), ([x0, z1], [x0, z0])];
            pl.extrude(&poly, [0.0; 3], ax, ay, az, z0, z1)?
        }
    };

    // ── Bisel de la base
    if c > 0.0
        && let Some(strips) = fuse(edges.iter().map(|(a, b)| chamfer_strip(&pl, *a, *b, c)).collect::<R<Vec<_>>>()?)?
    {
        outer = outer.cut(&strips).map_err(e)?;
    }

    // ── Hueco de abajo
    let mut cavity = match shape.kind {
        BrickKind::Round => {
            let d = p - 2.0 * (system.side_gap + wall) + ex;
            pl.cyl(p * 0.5, p * 0.5, d * 0.5, d * 0.5, -OVER, roof)?
        }
        BrickKind::Corner => pl.boxed([ins, -OVER, ins], [2.0 * p - ins, roof, p - ins])?.union(&pl.boxed([ins, -OVER, ins], [p - ins, roof, 2.0 * p - ins])?).map_err(e)?,
        BrickKind::SlopeInverted => pl.boxed([ins, -OVER, ins], [p - ins, roof, p * sz as f64 - ins])?,
        _ => pl.boxed([ins, -OVER, ins], [p * sx as f64 - ins, roof, p * sz as f64 - ins])?,
    };
    if let Some(lim) = &limiter {
        cavity = cavity.intersect(lim).map_err(e)?;
    }

    // Tubos (vértices rodeados por cuatro celdas) o barras (piezas de 1 de ancho)
    let tube_d = system.tube_outer - ex - 2.0 * cc;
    let tube_hole = system.tube_inner + fit.hole_comp;
    let bar_d = system.bar_diameter - ex - 2.0 * cc;
    let (nx, nz) = match shape.kind {
        BrickKind::SlopeInverted => (1, sz),
        _ => (sx, sz),
    };
    let mut tubes: Vec<[f64; 2]> = Vec::new();
    let mut bars: Vec<[f64; 2]> = Vec::new();
    for i in 1..nx as i64 {
        for j in 1..nz as i64 {
            if has(i - 1, j - 1) && has(i, j - 1) && has(i - 1, j) && has(i, j) {
                tubes.push([p * i as f64, p * j as f64]);
            }
        }
    }
    if matches!(shape.kind, BrickKind::Block | BrickKind::Tile | BrickKind::Slope | BrickKind::SlopeInverted) {
        if nx == 1 && nz >= 2 {
            bars.extend((1..nz).map(|j| [p * 0.5, p * j as f64]));
        } else if nz == 1 && nx >= 2 {
            bars.extend((1..nx).map(|i| [p * i as f64, p * 0.5]));
        }
    }
    let mut posts = Vec::new();
    for t in &tubes {
        posts.push(pl.cyl(t[0], t[1], tube_d * 0.5, tube_d * 0.5, -OVER, h + OVER)?);
    }
    for b in &bars {
        posts.push(pl.cyl(b[0], b[1], bar_d * 0.5, bar_d * 0.5, -OVER, h + OVER)?);
    }
    if let Some(posts) = fuse(posts)? {
        cavity = cavity.cut(&posts).map_err(e)?;
    }
    let mut bores = Vec::new();
    for t in &tubes {
        let mut bore = pl.cyl(t[0], t[1], tube_hole * 0.5, tube_hole * 0.5, -OVER, roof)?;
        if let Some(lim) = &limiter {
            bore = bore.intersect(lim).map_err(e)?;
        }
        bores.push(bore);
        if fit.forgiving {
            // Ranura vertical que parte el tubo en dos mitades que ceden
            let s = 0.6 * system.factor();
            let r = tube_d * 0.5 + 0.05;
            let top = (roof * 0.6).max(0.1);
            let mut slit = pl.boxed([t[0] - r, -OVER, t[1] - s * 0.5], [t[0] + r, top, t[1] + s * 0.5])?;
            if let Some(lim) = &limiter {
                slit = slit.intersect(lim).map_err(e)?;
            }
            bores.push(slit);
        }
    }
    if let Some(bores) = fuse(bores)? {
        cavity = cavity.union(&bores).map_err(e)?;
    }
    let mut body = outer.cut(&cavity).map_err(e)?;

    // ── Botones de arriba
    if shape.kind != BrickKind::Tile {
        let stud_d = fit.stud_diameter(system);
        let studs = cells
            .iter()
            .map(|&(i, j)| pl.cyl(p * (i as f64 + 0.5), p * (j as f64 + 0.5), stud_d * 0.5, stud_d * 0.5, h - wall * 0.5, h + system.stud_height))
            .collect::<R<Vec<_>>>()?;
        if let Some(mut studs) = fuse(studs)? {
            if fit.forgiving {
                // Botón hueco: el agujero baja hasta media pared del techo
                let hole_d = stud_d * 0.5;
                let holes = cells
                    .iter()
                    .map(|&(i, j)| pl.cyl(p * (i as f64 + 0.5), p * (j as f64 + 0.5), hole_d * 0.5, hole_d * 0.5, h - wall * 0.25, h + system.stud_height + OVER))
                    .collect::<R<Vec<_>>>()?;
                if let Some(holes) = fuse(holes)? {
                    studs = studs.cut(&holes).map_err(e)?;
                }
            }
            body = body.union(&studs).map_err(e)?;
        }
    }
    Ok(body)
}
