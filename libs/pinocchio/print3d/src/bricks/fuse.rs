//! Piezas unidas: ladrillos vecinos que se imprimen como una sola pieza grande
//!
//! Un armado de bloques de cientos de ladrillos es mucho para imprimir y para armar. Aquí los
//! ladrillos vecinos del mismo color se juntan en pocas piezas grandes que siguen encajando
//! igual: botones arriba, encaje abajo.
//!
//! Una pieza unida cumple siempre:
//!
//! - **Base plana**: toda celda está en el piso más bajo de la pieza o tiene debajo otra celda
//!   de la misma pieza. Así se imprime sin soportes y todo el encaje queda abajo.
//! - **Aleros de un botón**: la excepción a lo anterior. Un ladrillo puede sobresalir un botón
//!   sobre el aire si al lado tiene una celda bien apoyada; por debajo sale en rampa (como una
//!   pendiente invertida), así que tampoco pide soportes.
//! - **Entra bajando**: no se traba con otra (nunca una queda a la vez encima y debajo de otra).
//! - **Cabe**: su caja no pasa de `max_studs` de lado ni de `max_plates` de alto.
//!
//! Unir no suelta nada: si los ladrillos estaban trabados entre sí, las piezas unidas también.

use std::collections::{HashMap, HashSet};

use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::Error as MfError;
use pinocchio_math::Real;
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::parts::{boxed, cyl_y, extrude_poly, from_manifold};
use super::system::BrickSystem;
use super::types::{BrickColor, BrickFit, BrickKind, BrickPiece, CellPos};
use crate::error::{Print3dError, Result};

/// Alto mínimo (placas) del ladrillo que puede sobresalir como alero
const LEDGE_PLATES: u32 = 3;
/// Los cuatro costados, en (X, Z)
const SIDES: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

/// Una pieza unida: varios ladrillos que se imprimen juntos
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lump {
    /// Número de la pieza, único en el modelo
    pub id: u32,
    /// Los ladrillos que junta, cada uno en su lugar
    pub pieces: Vec<BrickPiece>,
    /// Color
    pub color: Option<BrickColor>,
    /// Costados que pueden llevar botones de adorno sin estorbar al armar
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sides: Vec<SideSpan>,
}

/// Un tramo de costado libre de una pieza unida: la columna, hacia dónde mira y entre qué placas
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SideSpan {
    /// Lado: índice en +X, −X, +Z, −Z
    pub side: u8,
    /// Columna (X, Z) de la pieza
    pub column: [i32; 2],
    /// Primera y última placa del tramo
    pub span: [i32; 2],
}

/// Decide en qué costados las piezas unidas pueden llevar botones de adorno y devuelve el orden
/// de armado que los respeta.
///
/// Un botón de costado se mete un poco en la columna de al lado. Para que no choque al armar,
/// toda pieza que use esa columna más arriba tiene que ponerse después, y toda la que la use más
/// abajo, antes. Cada tramo se acepta solo si eso no contradice el orden que ya hay; si no, ese
/// costado queda liso. `singles` son las piezas sueltas (número y celdas)
pub fn plan_sides(lumps: &mut [Lump], singles: &[(u32, Vec<CellPos>)]) -> Vec<u32> {
    let mut cells: HashMap<u32, Vec<CellPos>> = singles.iter().cloned().collect();
    for l in lumps.iter() {
        cells.insert(l.id, l.cells());
    }
    let mut owner: HashMap<CellPos, u32> = HashMap::new();
    let mut columns: HashMap<[i32; 2], Vec<(i32, u32)>> = HashMap::new();
    for (&id, cs) in &cells {
        for &c in cs {
            owner.insert(c, id);
            columns.entry([c[0], c[2]]).or_default().push((c[1], id));
        }
    }
    let mut next: HashMap<u32, HashSet<u32>> = HashMap::new();
    for col in columns.values_mut() {
        col.sort_unstable();
        for w in col.windows(2) {
            if w[0].1 != w[1].1 {
                next.entry(w[0].1).or_default().insert(w[1].1);
            }
        }
    }
    let reaches = |next: &HashMap<u32, HashSet<u32>>, from: u32, to: u32| -> bool {
        let mut seen: HashSet<u32> = HashSet::new();
        let mut stack = vec![from];
        while let Some(x) = stack.pop() {
            if x == to {
                return true;
            }
            if seen.insert(x) {
                stack.extend(next.get(&x).into_iter().flatten().copied());
            }
        }
        false
    };
    for l in lumps.iter_mut() {
        l.sides.clear();
        let mut mine: Vec<CellPos> = cells[&l.id].clone();
        mine.sort_unstable();
        let cols: Vec<[i32; 2]> = {
            let mut v: Vec<[i32; 2]> = mine.iter().map(|c| [c[0], c[2]]).collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        for col in cols {
            for (side, d) in SIDES.iter().enumerate() {
                let nc = [col[0] + d[0], col[1] + d[1]];
                let open: Vec<i32> = mine.iter().filter(|c| c[0] == col[0] && c[2] == col[1] && !owner.contains_key(&[nc[0], c[1], nc[1]])).map(|c| c[1]).collect();
                let (Some(&lo), Some(&hi)) = (open.iter().min(), open.iter().max()) else { continue };
                let others: Vec<(i32, u32)> = columns.get(&nc).into_iter().flatten().filter(|e| e.1 != l.id).copied().collect();
                if others.iter().any(|e| e.0 >= lo && e.0 <= hi) {
                    continue;
                }
                // (antes, después) que hacen falta
                let mut need: Vec<(u32, u32)> = others.iter().map(|&(y, q)| if y > hi { (l.id, q) } else { (q, l.id) }).collect();
                need.sort_unstable();
                need.dedup();
                let mut added: Vec<(u32, u32)> = Vec::new();
                let mut ok = true;
                for (a, b) in need {
                    if reaches(&next, b, a) {
                        ok = false;
                        break;
                    }
                    if next.entry(a).or_default().insert(b) {
                        added.push((a, b));
                    }
                }
                if ok {
                    l.sides.push(SideSpan { side: side as u8, column: col, span: [lo, hi] });
                } else {
                    for (a, b) in added {
                        next.get_mut(&a).unwrap().remove(&b);
                    }
                }
            }
        }
    }
    // orden: de abajo hacia arriba, cada pieza después de las que deben ir antes
    let bottom: HashMap<u32, i32> = cells.iter().map(|(&id, cs)| (id, cs.iter().map(|c| c[1]).min().unwrap_or(0))).collect();
    let mut pending: HashMap<u32, usize> = cells.keys().map(|&id| (id, 0)).collect();
    for ups in next.values() {
        for u in ups {
            *pending.get_mut(u).unwrap() += 1;
        }
    }
    let mut ready: std::collections::BTreeSet<(i32, u32)> = pending.iter().filter(|&(_, &n)| n == 0).map(|(&id, _)| (bottom[&id], id)).collect();
    let mut order = Vec::with_capacity(cells.len());
    while let Some((_, id)) = ready.pop_first() {
        order.push(id);
        for &up in next.get(&id).into_iter().flatten() {
            let n = pending.get_mut(&up).unwrap();
            *n -= 1;
            if *n == 0 {
                ready.insert((bottom[&up], up));
            }
        }
    }
    order
}

impl Lump {
    /// Todas las celdas que ocupa
    pub fn cells(&self) -> Vec<CellPos> {
        self.pieces.iter().flat_map(|p| p.cells()).collect()
    }

    /// Botones que mide en X y Z, y placas de alto
    pub fn size(&self) -> [i32; 3] {
        let cells = self.cells();
        std::array::from_fn(|k| cells.iter().map(|c| c[k]).max().unwrap_or(0) - cells.iter().map(|c| c[k]).min().unwrap_or(0) + 1)
    }
}

/// Junta los ladrillos en grupos que se pueden imprimir como una pieza. Devuelve los grupos
/// de dos o más, como índices de `pieces`; los que no entran en ninguno siguen sueltos.
///
/// Empieza por abajo y por las piezas más grandes, y cada grupo crece tomando vecinos mientras
/// siga cumpliendo las reglas del módulo. Solo junta bloques y pendientes del mismo color
pub fn fuse_pieces(pieces: &[BrickPiece], max_studs: i32, max_plates: i32) -> Vec<Vec<usize>> {
    let n = pieces.len();
    let cells: Vec<Vec<CellPos>> = pieces.iter().map(|p| p.cells().collect()).collect();
    let mut owner: HashMap<CellPos, usize> = HashMap::new();
    for (i, cs) in cells.iter().enumerate() {
        for &c in cs {
            owner.insert(c, i);
        }
    }
    let usable = |i: usize| matches!(pieces[i].shape.kind, BrickKind::Block | BrickKind::Slope);
    // vecinos por cara
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, cs) in cells.iter().enumerate() {
        let mut set: HashSet<usize> = HashSet::new();
        for c in cs {
            for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
                if let Some(&j) = owner.get(&[c[0] + d[0], c[1] + d[1], c[2] + d[2]]) {
                    if j != i {
                        set.insert(j);
                    }
                }
            }
        }
        near[i] = set.into_iter().collect();
        near[i].sort_unstable();
    }
    // quién queda encima de quién en cada columna (aunque haya aire entre medio)
    let mut columns: HashMap<[i32; 2], Vec<(i32, usize)>> = HashMap::new();
    for (i, cs) in cells.iter().enumerate() {
        for c in cs {
            columns.entry([c[0], c[2]]).or_default().push((c[1], i));
        }
    }
    let mut over: HashSet<(usize, usize)> = HashSet::new();
    for col in columns.values_mut() {
        col.sort_unstable();
        for w in col.windows(2) {
            if w[0].1 != w[1].1 {
                over.insert((w[0].1, w[1].1));
            }
        }
    }
    let over: Vec<(usize, usize)> = over.into_iter().collect();

    let mut group: Vec<usize> = (0..n).collect();
    // ¿el grupo `g` quedaría trabado (encima y debajo de otro a la vez) si toma la pieza `p`?
    let locks = |group: &[usize], g: usize, p: usize| -> bool {
        let of = |i: usize| if i == p { g } else { group[i] };
        let mut next: HashMap<usize, Vec<usize>> = HashMap::new();
        for &(a, b) in &over {
            let (a, b) = (of(a), of(b));
            if a != b {
                next.entry(a).or_default().push(b);
            }
        }
        let mut seen: HashSet<usize> = HashSet::new();
        let mut stack: Vec<usize> = next.get(&g).cloned().unwrap_or_default();
        while let Some(x) = stack.pop() {
            if x == g {
                return true;
            }
            if seen.insert(x) {
                stack.extend(next.get(&x).into_iter().flatten().copied());
            }
        }
        false
    };

    let mut seeds: Vec<usize> = (0..n).filter(|&i| usable(i)).collect();
    seeds.sort_by_key(|&i| (pieces[i].cell[1], std::cmp::Reverse(cells[i].len()), pieces[i].id));
    let mut taken = vec![false; n];
    let mut out: Vec<Vec<usize>> = Vec::new();
    for seed in seeds {
        if taken[seed] {
            continue;
        }
        taken[seed] = true;
        let mut members = vec![seed];
        let mut set: HashSet<CellPos> = cells[seed].iter().copied().collect();
        let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
        let grow_box = |lo: &mut [i32; 3], hi: &mut [i32; 3], cs: &[CellPos]| {
            for c in cs {
                for k in 0..3 {
                    lo[k] = lo[k].min(c[k]);
                    hi[k] = hi[k].max(c[k]);
                }
            }
        };
        grow_box(&mut lo, &mut hi, &cells[seed]);
        loop {
            let mut cand: Vec<usize> = members.iter().flat_map(|&m| near[m].iter().copied()).filter(|&j| !taken[j] && usable(j) && pieces[j].color == pieces[seed].color).collect();
            cand.sort_unstable();
            cand.dedup();
            // primero lo de más abajo y lo más grande: la pieza crece pareja
            cand.sort_by_key(|&j| (pieces[j].cell[1], std::cmp::Reverse(cells[j].len()), j));
            let mut grew = false;
            for j in cand {
                let (mut l, mut h) = (lo, hi);
                grow_box(&mut l, &mut h, &cells[j]);
                if h[0] - l[0] >= max_studs || h[2] - l[2] >= max_studs || h[1] - l[1] >= max_plates {
                    continue;
                }
                // base plana: nada de la pieza queda en el aire (salvo un alero de un botón, que va en rampa)
                let floor = l[1];
                let inside = |c: CellPos| set.contains(&c) || cells[j].contains(&c);
                let solid = |c: CellPos| c[1] == floor || inside([c[0], c[1] - 1, c[2]]);
                let held = |i: usize| {
                    let q = &pieces[i];
                    cells[i].iter().filter(|c| c[1] == q.cell[1]).all(|&c| {
                        solid(c)
                            || (q.shape.kind == BrickKind::Block
                                && q.shape.plates >= LEDGE_PLATES
                                && !owner.contains_key(&[c[0], c[1] - 1, c[2]])
                                && SIDES.iter().any(|d| {
                                    let nb = [c[0] + d[0], c[1], c[2] + d[1]];
                                    inside(nb) && solid(nb)
                                }))
                    })
                };
                if !held(j) || !members.iter().all(|&m| held(m)) {
                    continue;
                }
                if locks(&group, seed, j) {
                    continue;
                }
                taken[j] = true;
                group[j] = seed;
                members.push(j);
                set.extend(cells[j].iter().copied());
                (lo, hi) = (l, h);
                grew = true;
            }
            if !grew {
                break;
            }
        }
        if members.len() >= 2 {
            members.sort_unstable();
            out.push(members);
        }
    }
    out
}

fn invalid(msg: impl Into<String>) -> Print3dError {
    Print3dError::InvalidConfig(msg.into())
}

/// Une de a pares, para que ninguna unión cargue con toda la malla
fn union_all(mut parts: Vec<Manifold>) -> Option<Manifold> {
    while parts.len() > 1 {
        let mut next = Vec::with_capacity(parts.len().div_ceil(2));
        let mut it = parts.into_iter();
        while let Some(a) = it.next() {
            next.push(match it.next() {
                Some(b) => a.union(&b),
                None => a,
            });
        }
        parts = next;
    }
    parts.pop()
}

/// Tramos seguidos `[a, b)` de una lista de enteros
fn runs(mut v: Vec<i32>) -> Vec<(i32, i32)> {
    v.sort_unstable();
    v.dedup();
    let mut out: Vec<(i32, i32)> = Vec::new();
    for y in v {
        match out.last_mut() {
            Some(r) if r.1 == y => r.1 = y + 1,
            _ => out.push((y, y + 1)),
        }
    }
    out
}

/// Malla cerrada de una pieza unida, en su lugar del modelo (mm, Y arriba): la celda `[0, 0, 0]`
/// tiene su esquina mínima en `origin`.
///
/// Por fuera es la suma de sus ladrillos, con la holgura de costado solo donde no sigue la misma
/// pieza. Lleva botones en todo techo que no tape ella misma, y el encaje (hueco, tubos y
/// barras) bajo las celdas de su piso más bajo.
///
/// Con `sides` (los tramos de costado libres, de [`plan_sides`]) esos costados salen con aspecto
/// de placas puestas de lado: botones de adorno cada un paso y líneas de junta
pub fn lump_mesh(system: &BrickSystem, fit: &BrickFit, origin: [Real; 3], pieces: &[BrickPiece], sides: &[SideSpan]) -> Result<Mesh> {
    if pieces.is_empty() {
        return Err(invalid("la pieza unida no tiene ladrillos"));
    }
    let p = system.pitch;
    let ph = system.plate_height;
    let wall = system.wall;
    let e = fit.socket_extra();
    let cc = fit.contour_comp;
    let g = system.side_gap + cc;
    let ins = system.side_gap + wall - e * 0.5;
    const OVER: Real = 1.0;

    let set: HashSet<CellPos> = pieces.iter().flat_map(|q| q.cells()).collect();
    let floor = set.iter().map(|c| c[1]).min().unwrap();
    let pos = |c: CellPos| -> [Real; 3] { [c[0] as Real * p, c[1] as Real * ph, c[2] as Real * p] };

    // ── Cuerpo: la caja nominal de cada ladrillo
    let boxes: Vec<Manifold> = pieces
        .iter()
        .map(|q| {
            let [fx, fz] = q.footprint();
            let lo = pos(q.cell);
            boxed(lo, [lo[0] + fx as Real * p, lo[1] + q.shape.plates as Real * ph, lo[2] + fz as Real * p])
        })
        .collect();
    let mut body = union_all(boxes).unwrap();

    // ── Holgura de costado: se resta el vacío vecino, agrandado
    let mut gaps: HashMap<[i32; 2], Vec<i32>> = HashMap::new();
    for c in &set {
        for dx in -1..=1 {
            for dz in -1..=1 {
                let nb = [c[0] + dx, c[1], c[2] + dz];
                if (dx != 0 || dz != 0) && !set.contains(&nb) {
                    gaps.entry([nb[0], nb[2]]).or_default().push(nb[1]);
                }
            }
        }
    }
    let mut cuts: Vec<Manifold> = Vec::new();
    for (col, ys) in gaps {
        for (a, b) in runs(ys) {
            let lo = pos([col[0], a, col[1]]);
            // arriba y abajo se pasa un poco solo si ahí tampoco hay pieza (no morder un techo)
            let down = if set.contains(&[col[0], a - 1, col[1]]) { 0.0 } else { OVER };
            let up = if set.contains(&[col[0], b, col[1]]) { 0.0 } else { OVER };
            cuts.push(boxed([lo[0] - g, lo[1] - down, lo[2] - g], [lo[0] + p + g, b as Real * ph + up, lo[2] + p + g]));
        }
    }

    // ── Pendientes: se quita la cuña de aire sobre la parte baja
    let mut low: HashSet<CellPos> = HashSet::new();
    for q in pieces.iter().filter(|q| q.shape.kind == BrickKind::Slope) {
        let [fx, fz] = q.footprint();
        let (fx, fz) = (fx as i32, fz as i32);
        let h = q.shape.plates as Real * ph;
        let lo = pos(q.cell);
        // hacia dónde baja: 0 → +X, 2 → −X, 3 → +Z, 1 → −Z
        let (o, u, w, len, wide): ([Real; 3], [Real; 3], [Real; 3], i32, i32) = match q.turns % 4 {
            0 => ([lo[0] + p, lo[1], lo[2]], [1., 0., 0.], [0., 0., 1.], fx, fz),
            2 => ([lo[0] + (fx - 1) as Real * p, lo[1], lo[2] + fz as Real * p], [-1., 0., 0.], [0., 0., -1.], fx, fz),
            3 => ([lo[0] + fx as Real * p, lo[1], lo[2] + p], [0., 0., 1.], [-1., 0., 0.], fz, fx),
            _ => ([lo[0], lo[1], lo[2] + (fz - 1) as Real * p], [0., 0., -1.], [1., 0., 0.], fz, fx),
        };
        let run = (len - 1) as Real * p - g;
        let poly = [[0.0, h], [run, ph], [run + OVER, ph], [run + OVER, h + OVER], [0.0, h + OVER]];
        cuts.push(extrude_poly(&poly, o, u, [0., 1., 0.], w, 0.0, wide as Real * p));
        for c in q.cells() {
            let high = match q.turns % 4 {
                0 => c[0] == q.cell[0],
                2 => c[0] == q.cell[0] + fx - 1,
                3 => c[2] == q.cell[2],
                _ => c[2] == q.cell[2] + fz - 1,
            };
            if !high {
                low.insert(c);
            }
        }
    }
    // ── Aleros: la celda que sobresale sin nada debajo sale en rampa desde su vecina apoyada
    let solid = |c: CellPos| c[1] == floor || set.contains(&[c[0], c[1] - 1, c[2]]);
    let lip = 0.25 * ph;
    let rise = LEDGE_PLATES as Real * ph - lip;
    for &c in set.iter().filter(|&&c| !solid(c)) {
        let Some(d) = SIDES.iter().find(|d| {
            let nb = [c[0] + d[0], c[1], c[2] + d[1]];
            set.contains(&nb) && solid(nb)
        }) else {
            continue;
        };
        let lo = pos(c);
        // `u` sale desde la vecina apoyada hacia afuera
        let (o, u, w): ([Real; 3], [Real; 3], [Real; 3]) = match (-d[0], -d[1]) {
            (1, 0) => ([lo[0], 0.0, lo[2]], [1., 0., 0.], [0., 0., 1.]),
            (-1, 0) => ([lo[0] + p, 0.0, lo[2] + p], [-1., 0., 0.], [0., 0., -1.]),
            (0, 1) => ([lo[0] + p, 0.0, lo[2]], [0., 0., 1.], [-1., 0., 0.]),
            _ => ([lo[0], 0.0, lo[2] + p], [0., 0., -1.], [1., 0., 0.]),
        };
        let y = lo[1];
        let poly = [[0.0, y - OVER], [p, y - OVER], [p, y + rise], [p - g, y + rise], [0.0, y]];
        cuts.push(extrude_poly(&poly, o, u, [0., 1., 0.], w, 0.0, p));
    }
    if let Some(cut) = union_all(cuts) {
        body = body.difference(&cut);
    }

    // ── Encaje de abajo, bajo las celdas del piso
    let base: HashSet<[i32; 2]> = set.iter().filter(|c| c[1] == floor).map(|c| [c[0], c[2]]).collect();
    let y0 = floor as Real * ph;
    let roof = y0 + (ph - wall).max(system.stud_height + 0.2);
    let mut cavity = union_all(base.iter().map(|b| boxed([b[0] as Real * p, y0 - OVER, b[1] as Real * p], [(b[0] + 1) as Real * p, roof, (b[1] + 1) as Real * p])).collect()).unwrap();
    let mut rim: HashSet<[i32; 2]> = HashSet::new();
    for b in &base {
        for dx in -1..=1 {
            for dz in -1..=1 {
                let nb = [b[0] + dx, b[1] + dz];
                if !base.contains(&nb) {
                    rim.insert(nb);
                }
            }
        }
    }
    if let Some(walls) = union_all(rim.iter().map(|b| boxed([b[0] as Real * p - ins, y0 - 2.0 * OVER, b[1] as Real * p - ins], [(b[0] + 1) as Real * p + ins, roof + OVER, (b[1] + 1) as Real * p + ins])).collect()) {
        cavity = cavity.difference(&walls);
    }
    // tubos donde se juntan cuatro celdas; barras donde la pieza mide una celda de ancho
    let tube_d = system.tube_outer - e - 2.0 * cc;
    let tube_hole = system.tube_inner + fit.hole_comp;
    let bar_d = system.bar_diameter - e - 2.0 * cc;
    let is_tube = |v: [i32; 2]| (0..2).all(|i| (0..2).all(|j| base.contains(&[v[0] - i, v[1] - j])));
    let mut tubes: HashSet<[i32; 2]> = HashSet::new();
    let mut bars: Vec<[Real; 2]> = Vec::new();
    for b in &base {
        for v in [[b[0], b[1]], [b[0] + 1, b[1]], [b[0], b[1] + 1], [b[0] + 1, b[1] + 1]] {
            if is_tube(v) {
                tubes.insert(v);
            }
        }
        if base.contains(&[b[0] + 1, b[1]]) && !is_tube([b[0] + 1, b[1]]) && !is_tube([b[0] + 1, b[1] + 1]) {
            bars.push([(b[0] + 1) as Real * p, (b[1] as Real + 0.5) * p]);
        }
        if base.contains(&[b[0], b[1] + 1]) && !is_tube([b[0], b[1] + 1]) && !is_tube([b[0] + 1, b[1] + 1]) {
            bars.push([(b[0] as Real + 0.5) * p, (b[1] + 1) as Real * p]);
        }
    }
    let mut posts: Vec<Manifold> = tubes.iter().map(|t| cyl_y(t[0] as Real * p, t[1] as Real * p, tube_d * 0.5, tube_d * 0.5, y0 - 2.0 * OVER, roof + OVER)).collect();
    posts.extend(bars.iter().map(|b| cyl_y(b[0], b[1], bar_d * 0.5, bar_d * 0.5, y0 - 2.0 * OVER, roof + OVER)));
    if let Some(posts) = union_all(posts) {
        cavity = cavity.difference(&posts);
    }
    if let Some(bores) = union_all(tubes.iter().map(|t| cyl_y(t[0] as Real * p, t[1] as Real * p, tube_hole * 0.5, tube_hole * 0.5, y0 - OVER, roof)).collect()) {
        cavity = cavity.union(&bores);
    }
    body = body.difference(&cavity);

    // ── Botones en cada techo que la pieza no tapa
    let stud_d = fit.stud_diameter(system);
    let tops: Vec<CellPos> = set.iter().filter(|c| !set.contains(&[c[0], c[1] + 1, c[2]]) && !low.contains(*c)).copied().collect();
    let studs: Vec<Manifold> = tops
        .iter()
        .map(|c| {
            let top = (c[1] + 1) as Real * ph;
            let (cx, cz) = ((c[0] as Real + 0.5) * p, (c[2] as Real + 0.5) * p);
            let s = cyl_y(cx, cz, stud_d * 0.5, stud_d * 0.5, top - wall * 0.5, top + system.stud_height);
            if fit.forgiving { s.difference(&cyl_y(cx, cz, stud_d * 0.25, stud_d * 0.25, top - wall * 0.25, top + system.stud_height + OVER)) } else { s }
        })
        .collect();
    if let Some(studs) = union_all(studs) {
        body = body.union(&studs);
    }

    // ── Costados con botones de adorno y líneas de junta
    if !sides.is_empty() {
        let mut plain: HashSet<CellPos> = pieces.iter().filter(|q| q.shape.kind != BrickKind::Block).flat_map(|q| q.cells()).collect();
        plain.extend(set.iter().filter(|&&c| !solid(c)).copied());
        let top = set.iter().map(|c| c[1]).max().unwrap() + 1;
        let rows = ((top - floor) as Real * ph / p + 1e-9).floor() as i32;
        // cada cara plana: (lado, plano) → celdas de un paso × un paso, como (a lo largo, fila)
        let mut faces: HashMap<(usize, i32), HashSet<[i32; 2]>> = HashMap::new();
        for side in sides {
            let (col, di) = (side.column, side.side as usize % 4);
            let d = SIDES[di];
            let nc = [col[0] + d[0], col[1] + d[1]];
            for k in 0..rows {
                let j0 = (k as Real * p / ph + 1e-9).floor() as i32;
                let j1 = ((k + 1) as Real * p / ph - 1e-9).ceil() as i32;
                let open = (j0..j1).all(|j| {
                    let c = [col[0], floor + j, col[1]];
                    c[1] >= side.span[0] && c[1] <= side.span[1] && set.contains(&c) && !plain.contains(&c) && !set.contains(&[nc[0], floor + j, nc[1]])
                });
                if open {
                    let (plane, along) = if d[0] != 0 { (col[0], col[1]) } else { (col[1], col[0]) };
                    faces.entry((di, plane)).or_default().insert([along, k]);
                }
            }
        }
        const TILES: [[i32; 2]; 11] = [[4, 2], [2, 4], [3, 2], [2, 3], [2, 2], [4, 1], [1, 4], [3, 1], [2, 1], [1, 2], [1, 1]];
        let (groove, depth) = (0.5, 0.35);
        let mut studs: Vec<Manifold> = Vec::new();
        let mut seams: Vec<Manifold> = Vec::new();
        let y_of = |k: i32| floor as Real * ph + k as Real * p;
        for ((di, plane), region) in &faces {
            let d = SIDES[*di];
            let sign = (d[0] + d[1]) as Real;
            let face = if sign > 0.0 { (*plane + 1) as Real * p - g } else { *plane as Real * p + g };
            let along_x = d[0] == 0; // la cara corre a lo largo de X (mira a ±Z) o de Z (mira a ±X)
            // caja con (normal, a lo largo, alto)
            let slab = |n0: Real, n1: Real, a0: Real, a1: Real, y0: Real, y1: Real| {
                let (n0, n1) = (n0.min(n1), n0.max(n1));
                if along_x { boxed([a0, y0, n0], [a1, y1, n1]) } else { boxed([n0, y0, a0], [n1, y1, a1]) }
            };
            for c in region {
                let (a, y) = ((c[0] as Real + 0.5) * p, y_of(c[1]) + 0.5 * p);
                let (n0, n1) = (face - 0.3 * sign, face + system.stud_height * sign);
                let cyl = Manifold::cylinder((n1 - n0).abs(), stud_d * 0.5, stud_d * 0.5, super::parts::BRICK_CIRCLE_SEGMENTS);
                studs.push(if along_x { cyl.translate(Vec3::new(a, y, n0.min(n1))) } else { cyl.rotate(0.0, 90.0, 0.0).translate(Vec3::new(n0.min(n1), y, a)) });
            }
            // placas de adorno: se reparte la cara en rectángulos y se marca la junta entre ellos
            let mut cells: Vec<[i32; 2]> = region.iter().copied().collect();
            cells.sort_unstable_by_key(|c| (c[1], c[0]));
            let mut done: HashSet<[i32; 2]> = HashSet::new();
            for c in cells {
                if done.contains(&c) {
                    continue;
                }
                let fits = |t: &[i32; 2]| (0..t[0]).all(|i| (0..t[1]).all(|k| region.contains(&[c[0] + i, c[1] + k]) && !done.contains(&[c[0] + i, c[1] + k])));
                // el orden cambia de fila en fila para que las juntas no queden en línea
                let shift = (c[1] as usize + *plane as usize) % 3;
                let t = TILES.iter().cycle().skip(shift).take(TILES.len()).filter(|t| fits(t)).max_by_key(|t| t[0] * t[1]).copied().unwrap_or([1, 1]);
                for i in 0..t[0] {
                    for k in 0..t[1] {
                        done.insert([c[0] + i, c[1] + k]);
                    }
                }
                let (n0, n1) = (face - depth * sign, face + 0.2 * sign);
                for k in 0..t[1] {
                    if region.contains(&[c[0] + t[0], c[1] + k]) {
                        let a = (c[0] + t[0]) as Real * p;
                        seams.push(slab(n0, n1, a - groove * 0.5, a + groove * 0.5, y_of(c[1] + k), y_of(c[1] + k + 1)));
                    }
                }
                for i in 0..t[0] {
                    if region.contains(&[c[0] + i, c[1] + t[1]]) {
                        let y = y_of(c[1] + t[1]);
                        seams.push(slab(n0, n1, (c[0] + i) as Real * p, (c[0] + i + 1) as Real * p, y - groove * 0.5, y + groove * 0.5));
                    }
                }
            }
        }
        if let Some(seams) = union_all(seams) {
            body = body.difference(&seams);
        }
        if let Some(studs) = union_all(studs) {
            body = body.union(&studs);
        }
    }

    let body = body.translate(Vec3::new(origin[0], origin[1], origin[2]));
    match body.status() {
        MfError::NoError if !body.is_empty() => Ok(from_manifold(&body)),
        MfError::NoError => Err(invalid("la pieza unida quedó vacía con estas medidas")),
        e => Err(invalid(format!("no se pudo construir la pieza unida ({e:?})"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::types::BrickShape;

    fn block(id: u32, cell: CellPos, x: u32, z: u32, plates: u32) -> BrickPiece {
        BrickPiece { id, shape: BrickShape::block(x, z, plates), cell, turns: 0, color: None, locked: false }
    }

    #[test]
    fn stacked_bricks_become_one_piece() {
        // dos pisos trabados: 2 ladrillos abajo y uno encima que los cruza
        let pieces = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [2, 0, 0], 2, 2, 3), block(3, [1, 3, 0], 2, 2, 3)];
        let groups = fuse_pieces(&pieces, 12, 30);
        assert_eq!(groups, vec![vec![0, 1, 2]]);
    }

    #[test]
    fn overhang_stays_apart_and_size_is_respected() {
        // el de arriba sobresale dos botones: no puede ser parte de la pieza de abajo
        let pieces = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [1, 3, 0], 3, 2, 3)];
        assert!(fuse_pieces(&pieces, 12, 30).is_empty());
        // una fila larga con tope de 4 botones: se parte en dos piezas
        let row: Vec<BrickPiece> = (0..4).map(|k| block(k + 1, [k as i32 * 2, 0, 0], 2, 2, 3)).collect();
        let groups = fuse_pieces(&row, 4, 30);
        assert_eq!(groups, vec![vec![0, 1], vec![2, 3]]);
    }

    #[test]
    fn one_stud_ledge_joins_and_prints_as_a_ramp() {
        // el de arriba sobresale un botón por un lado: entra en la pieza, con rampa por debajo
        let pieces = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [0, 3, 0], 3, 2, 3)];
        assert_eq!(fuse_pieces(&pieces, 12, 30), vec![vec![0, 1]]);
        let sys = BrickSystem::standard();
        let mesh = lump_mesh(&sys, &BrickFit::default(), [0.0; 3], &pieces, &[]).unwrap();
        assert!(mesh.is_closed());
        let full = (2.0 * 2.0 * 3.0 + 3.0 * 2.0 * 3.0) * sys.pitch * sys.pitch * sys.plate_height;
        let ramp = 0.5 * sys.pitch * (3.0 * sys.plate_height) * 2.0 * sys.pitch;
        assert!(mesh.volume().abs() < full - ramp * 0.7, "la rampa quita material");
        // dos botones de alero ya no: el de más afuera no tiene vecina apoyada
        let far = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [0, 3, 0], 4, 2, 3)];
        assert!(fuse_pieces(&far, 12, 30).is_empty());
        // y si debajo del alero hay otra pieza, necesita su encaje: no se une
        let over = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [0, 3, 0], 3, 2, 3), block(3, [2, 0, 0], 1, 2, 3)];
        let groups = fuse_pieces(&over, 12, 30);
        assert!(!groups.iter().any(|g| g.contains(&1) && g.len() == 2 && g.contains(&0)), "{groups:?}");
    }

    #[test]
    fn side_look_adds_studs_only_where_nothing_is_in_the_way() {
        let sys = BrickSystem::standard();
        let fit = BrickFit::default();
        // bloque de 4 × 2 botones y 5 ladrillos de alto (48 mm = 6 filas de un paso)
        let pieces = vec![block(1, [0, 0, 0], 4, 2, 15)];
        let plain = lump_mesh(&sys, &fit, [0.0; 3], &pieces, &[]).unwrap();
        let lump = |ps: &[BrickPiece]| Lump { id: 100, pieces: ps.to_vec(), color: None, sides: Vec::new() };
        let width = |m: &Mesh| {
            let xs: Vec<Real> = m.vertices.iter().map(|v| v.position.x()).collect();
            xs.iter().cloned().fold(Real::NEG_INFINITY, Real::max) - xs.iter().cloned().fold(Real::INFINITY, Real::min)
        };
        // sola: sobresalen los botones por los dos costados
        let mut alone = [lump(&pieces)];
        assert_eq!(plan_sides(&mut alone, &[]), vec![100]);
        let free = lump_mesh(&sys, &fit, [0.0; 3], &pieces, &alone[0].sides).unwrap();
        assert!(free.is_closed());
        assert!((width(&free) - width(&plain) - 2.0 * sys.stud_height).abs() < 1e-6, "{} {}", width(&free), width(&plain));
        assert!(free.volume().abs() > plain.volume().abs());
        // con un ladrillo suelto más abajo en la columna de +X: se pone antes y el costado lleva botones igual
        let mut low = [lump(&pieces)];
        let order = plan_sides(&mut low, &[(7, vec![[4, -3, 0], [4, -2, 0], [4, -1, 0]])]);
        assert_eq!(order, vec![7, 100]);
        assert_eq!(low[0].sides.len(), alone[0].sides.len());
        // con un ladrillo pegado a media altura de ese costado: la columna de al lado está ocupada y queda liso
        let mut mid = [lump(&pieces)];
        plan_sides(&mut mid, &[(7, vec![[4, 6, 0], [4, 6, 1]])]);
        assert!(mid[0].sides.len() < alone[0].sides.len());
        let blocked = lump_mesh(&sys, &fit, [0.0; 3], &pieces, &mid[0].sides).unwrap();
        assert!((width(&blocked) - width(&plain) - sys.stud_height).abs() < 1e-6);
    }

    #[test]
    fn colors_do_not_mix() {
        let mut pieces = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [2, 0, 0], 2, 2, 3), block(3, [4, 0, 0], 2, 2, 3)];
        pieces[2].color = Some([255, 0, 0]);
        assert_eq!(fuse_pieces(&pieces, 12, 30), vec![vec![0, 1]]);
    }

    #[test]
    fn a_bridge_is_not_swallowed_into_a_lock() {
        // dos torres y un puente encima: el puente no puede ser de una torre (sobresale),
        // y las torres no se juntan entre sí porque no se tocan
        let pieces = vec![block(1, [0, 0, 0], 2, 2, 3), block(2, [4, 0, 0], 2, 2, 3), block(3, [0, 3, 0], 6, 2, 3)];
        assert!(fuse_pieces(&pieces, 12, 30).is_empty());
    }

    #[test]
    fn lump_mesh_closes_and_measures_right() {
        let sys = BrickSystem::standard();
        let fit = BrickFit::default();
        let slope = BrickPiece { id: 4, shape: BrickShape { kind: BrickKind::Slope, studs: [2, 2], plates: 3 }, cell: [2, 3, 0], turns: 0, color: None, locked: false };
        let pieces = vec![block(1, [0, 0, 0], 4, 2, 3), block(2, [0, 3, 0], 2, 2, 3), slope];
        let mesh = lump_mesh(&sys, &fit, [10.0, 0.0, 0.0], &pieces, &[]).unwrap();
        assert!(mesh.is_closed(), "la pieza unida debe cerrar");
        let (mut lo, mut hi) = ([Real::INFINITY; 3], [Real::NEG_INFINITY; 3]);
        for v in &mesh.vertices {
            let a = [v.position.x(), v.position.y(), v.position.z()];
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(a[k]);
            }
        }
        let g = sys.side_gap + fit.contour_comp;
        assert!((lo[0] - (10.0 + g)).abs() < 1e-6 && (hi[0] - (10.0 + 4.0 * sys.pitch - g)).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(lo[1].abs() < 1e-6 && (hi[1] - (6.0 * sys.plate_height + sys.stud_height)).abs() < 1e-6, "{lo:?} {hi:?}");
        // más liviana que el bloque macizo (lleva el hueco del encaje) y más que solo el piso de abajo
        let solid = 4.0 * 2.0 * 6.0 * sys.pitch * sys.pitch * sys.plate_height;
        let v = mesh.volume().abs();
        assert!(v < solid && v > solid * 0.5, "{v} de {solid}");
    }
}
