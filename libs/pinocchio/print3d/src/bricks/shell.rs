//! La cáscara: piezas a medida que por fuera conservan la forma real del modelo
//! y por dentro encajan como ladrillos
//!
//! Camino completo: [`crate::voxelize`] → [`prepare_grid`] → [`crate::layout_interior`]
//! → [`plan_shell`] (rápido: qué celdas van en cada pieza) → [`build_shell`]
//! (lento: recorta el modelo y pone los encajes).
//!
//! ## Cómo se arma una pieza
//!
//! - Toma un grupo de celdas de borde. Su forma es el modelo recortado a esas
//!   celdas; hacia las piezas vecinas deja una junta (`joint_gap` por lado).
//! - **Botón arriba** donde otra pieza apoya encima, solo si el botón cabe
//!   entero dentro del modelo con algo de material alrededor.
//! - **Hueco abajo** (redondo, del diámetro del botón más la holgura) donde hay
//!   un botón de la pieza de abajo. Los ladrillos del interior traen botones en
//!   todo su techo: por eso [`prepare_grid`] pasa a la cáscara las celdas del
//!   interior cuyo botón asomaría fuera del modelo.
//!
//! ## Cómo se agrupan las celdas
//!
//! - Por franjas de `band_plates` placas de alto y baldosas de `max_studs`
//!   botones de lado; las baldosas se corren media baldosa en franjas alternas
//!   para que las juntas no queden en línea.
//! - Las piezas chicas o sin agarre se juntan con la vecina de su franja.
//! - Todo se arma bajando las piezas en vertical. Si una pieza abraza a otra
//!   por arriba y por abajo (no entra), se parte en capas de una placa.
//!
//! - Con colores ([`plan_shell_colored`]) ninguna pieza junta dos colores.
//!
//! Lo que esta versión no hace: cortar siguiendo las aristas del modelo, ni encajes laterales para piezas que quedan sin botones (se
//! informan como sueltas, para pegar).

use std::collections::{BTreeSet, HashMap, HashSet};

use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error as MfError, MeshGL64};
use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::system::BrickSystem;
use super::types::{BrickFit, BrickGrid, BrickPiece, CellPos, CellState, ShellPiece};
use super::voxel::seal_grid;
use crate::error::{Print3dError, Result};
use crate::geom::triangles;

/// Lados del círculo de botones y huecos
const SEGMENTS: i32 = 48;
/// Lo que se montan entre sí las cajas de una misma pieza para que la unión salga limpia (mm)
const WELD: Real = 0.01;
const SIDES: [CellPos; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
const AROUND: [CellPos; 6] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, 1, 0], [0, -1, 0]];

fn add(c: CellPos, d: CellPos) -> CellPos {
    [c[0] + d[0], c[1] + d[1], c[2] + d[2]]
}

fn geo(e: impl std::fmt::Debug) -> Print3dError {
    Print3dError::GeometryError(format!("cáscara: {e:?}"))
}

// ═══════════════════════════════════════════════════════════════════════════
// CONFIGURACIÓN Y RESULTADOS
// ═══════════════════════════════════════════════════════════════════════════

/// Ajustes de la cáscara
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShellConfig {
    /// Alto de las franjas en placas (3 = un ladrillo)
    pub band_plates: u32,
    /// Lado máximo de una pieza en botones
    pub max_studs: u32,
    /// Botones de agarre que necesita una pieza para no quedar suelta
    pub min_grip: u32,
    /// Junta entre piezas, por lado (mm; no crece con el tamaño del sistema).
    /// Más chica deja el modelo liso; más grande deja las líneas a la vista.
    pub joint_gap: Real,
    /// Holgura de más (en diámetro) de los huecos redondos de la cáscara, que
    /// ceden menos que el hueco de paredes finas de un ladrillo
    pub round_socket_extra: Real,
    /// Material mínimo alrededor de un botón, en mm del sistema estándar
    pub stud_margin: Real,
    /// Número de la primera pieza (después de las del interior)
    pub first_id: u32,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self { band_plates: 3, max_studs: 4, min_grip: 1, joint_gap: 0.1, round_socket_extra: 0.05, stud_margin: 0.6, first_id: 1 }
    }
}

/// Un botón entre dos piezas
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudLink {
    /// Celda de arriba (donde entra el botón)
    pub cell: CellPos,
    /// Pieza de abajo (la que lleva el botón)
    pub lower: u32,
    /// Pieza de arriba (la que lleva el hueco)
    pub upper: u32,
}

/// Una pieza de la cáscara antes de darle forma
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellDraft {
    /// Número de la pieza
    pub id: u32,
    /// Celdas de borde que cubre
    pub cells: Vec<CellPos>,
    /// Celdas casi vacías pegadas a las suyas: se lleva el poco modelo que haya ahí
    pub slivers: Vec<CellPos>,
}

/// El reparto de la cáscara en piezas
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellPlan {
    /// Las piezas
    pub pieces: Vec<ShellDraft>,
    /// Botones entre piezas donde al menos una es de la cáscara
    pub links: Vec<StudLink>,
    /// Piezas con menos agarre que `min_grip`: van pegadas
    pub loose: Vec<u32>,
    /// Piezas que no se pueden poner bajando en vertical
    pub blocked: Vec<u32>,
    /// Piezas que hubo que partir en capas para poder armar
    pub splits: usize,
}

/// Resumen de la cáscara ya construida
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ShellReport {
    /// Piezas que salieron
    pub pieces: usize,
    /// Botones de agarre
    pub studs: usize,
    /// Piezas sueltas (van pegadas)
    pub loose: Vec<u32>,
    /// Piezas que no entran bajando en vertical
    pub blocked: Vec<u32>,
    /// Piezas que salieron en más de un pedazo
    pub fragmented: Vec<u32>,
    /// Piezas del reparto que quedaron sin material
    pub empty: usize,
    /// Volumen total de la cáscara (mm³)
    pub volume: Real,
}

// ═══════════════════════════════════════════════════════════════════════════
// DENTRO / FUERA DEL MODELO
// ═══════════════════════════════════════════════════════════════════════════

/// El modelo preparado para preguntar rápido si un punto está dentro
struct Solid {
    tris: Vec<[[Real; 3]; 3]>,
    min: [Real; 2],
    step: Real,
    n: [usize; 2],
    buckets: Vec<Vec<u32>>,
}

impl Solid {
    fn new(mesh: &Mesh, step: Real) -> Result<Self> {
        let (pos, idx) = triangles(mesh);
        if idx.is_empty() {
            return Err(Print3dError::EmptyMesh);
        }
        let tris: Vec<[[Real; 3]; 3]> = idx.iter().map(|t| [0, 1, 2].map(|k| [pos[t[k]].x(), pos[t[k]].y(), pos[t[k]].z()])).collect();
        let (mut lo, mut hi) = ([Real::MAX; 2], [Real::MIN; 2]);
        for p in tris.iter().flatten() {
            lo = [lo[0].min(p[0]), lo[1].min(p[2])];
            hi = [hi[0].max(p[0]), hi[1].max(p[2])];
        }
        let n = [0, 1].map(|a| (((hi[a] - lo[a]) / step).floor() as usize + 1).min(4096));
        let step = step.max((hi[0] - lo[0]).max(hi[1] - lo[1]) / 4096.0);
        let mut buckets = vec![Vec::new(); n[0] * n[1]];
        for (i, t) in tris.iter().enumerate() {
            let range = |a: usize, k: usize| {
                let (l, h) = t.iter().fold((Real::MAX, Real::MIN), |(l, h), p| (l.min(p[k]), h.max(p[k])));
                let cell = |v: Real| (((v - lo[a]) / step).floor().max(0.0) as usize).min(n[a] - 1);
                cell(l)..=cell(h)
            };
            for z in range(1, 2) {
                for x in range(0, 0) {
                    buckets[x + n[0] * z].push(i as u32);
                }
            }
        }
        Ok(Self { tris, min: lo, step, n, buckets })
    }

    /// Rayo hacia +Y: dentro si cruza la superficie un número impar de veces
    fn inside(&self, p: [Real; 3]) -> bool {
        // corrimiento mínimo para no caer justo sobre una arista
        let (px, pz) = (p[0] + 1.37e-7, p[2] + 2.11e-7);
        let (fx, fz) = ((px - self.min[0]) / self.step, (pz - self.min[1]) / self.step);
        if fx < 0.0 || fz < 0.0 || fx >= self.n[0] as Real || fz >= self.n[1] as Real {
            return false;
        }
        let mut crossings = 0;
        for &i in &self.buckets[fx as usize + self.n[0] * fz as usize] {
            let [a, b, c] = self.tris[i as usize];
            let edge = |u: [Real; 3], v: [Real; 3]| (v[0] - u[0]) * (pz - u[2]) - (v[2] - u[2]) * (px - u[0]);
            let (w0, w1, w2) = (edge(b, c), edge(c, a), edge(a, b));
            let area = w0 + w1 + w2;
            if area == 0.0 || (w0 < 0.0) != (area < 0.0) || (w1 < 0.0) != (area < 0.0) || (w2 < 0.0) != (area < 0.0) {
                continue;
            }
            if (w0 * a[1] + w1 * b[1] + w2 * c[1]) / area > p[1] {
                crossings += 1;
            }
        }
        crossings % 2 == 1
    }
}

/// Si el botón que entra en la celda `upper` desde abajo cabe entero en el
/// modelo, con material alrededor y con base debajo
fn stud_fits(solid: &Solid, grid: &BrickGrid, upper: CellPos, margin: Real) -> bool {
    let s = &grid.system;
    let c = grid.cell_center(upper);
    let y = grid.cell_min(upper).y();
    let r = s.stud_diameter * 0.5 + margin * s.factor();
    [y - 0.3 * s.plate_height, y + s.stud_height + 0.2 * s.factor()].iter().all(|&h| {
        solid.inside([c.x(), h, c.z()])
            && (0..8).all(|k| {
                let a = std::f64::consts::TAU * k as Real / 8.0;
                solid.inside([c.x() + r * a.cos(), h, c.z() + r * a.sin()])
            })
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// PREPARAR LA REJILLA
// ═══════════════════════════════════════════════════════════════════════════

/// Deja la rejilla lista para repartir interior y cáscara: sella el interior
/// que quedó a la vista ([`seal_grid`]) y pasa a la cáscara las celdas del
/// interior cuyo botón de arriba asomaría fuera del modelo. Va **antes** de
/// armar el interior. Devuelve cuántas celdas pasaron a la cáscara.
pub fn prepare_grid(mesh: &Mesh, grid: &mut BrickGrid, cfg: &ShellConfig) -> Result<usize> {
    let sealed = seal_grid(grid);
    let solid = Solid::new(mesh, grid.system.pitch)?;
    let demote: Vec<CellPos> = grid
        .cells_in(CellState::Inside)
        .filter(|&c| {
            let up = add(c, [0, 1, 0]);
            grid.get(up) == CellState::Border && !stud_fits(&solid, grid, up, cfg.stud_margin)
        })
        .collect();
    for &c in &demote {
        grid.set(c, CellState::Border);
    }
    Ok(sealed + demote.len())
}

// ═══════════════════════════════════════════════════════════════════════════
// REPARTO EN PIEZAS
// ═══════════════════════════════════════════════════════════════════════════

/// Dueño de una celda mientras se reparte
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Who {
    /// Pieza del interior (su lugar en la lista)
    Brick(usize),
    /// Pieza de la cáscara (su lugar en la lista de borradores)
    Shell(usize),
}

#[derive(Debug, Clone, Default)]
struct Draft {
    cells: Vec<CellPos>,
    slivers: Vec<CellPos>,
}

struct Planner<'a> {
    grid: &'a BrickGrid,
    cfg: ShellConfig,
    owner: HashMap<CellPos, Who>,
    drafts: Vec<Draft>,
    stud_ok: &'a dyn Fn(CellPos) -> bool,
    tag: &'a dyn Fn(CellPos) -> i32,
    stud_cache: HashMap<CellPos, bool>,
}

impl Planner<'_> {
    fn band(&self, y: i32) -> i32 {
        y.div_euclid(self.cfg.band_plates.max(1) as i32)
    }

    /// Franja y baldosa de una celda; las baldosas se corren en franjas alternas
    fn tile(&self, c: CellPos) -> [i32; 4] {
        let m = self.cfg.max_studs.max(1) as i32;
        let band = self.band(c[1]);
        let shift = if band.rem_euclid(2) == 1 { m / 2 } else { 0 };
        [band, (c[0] + shift).div_euclid(m), (c[2] + shift).div_euclid(m), (self.tag)(c)]
    }

    /// Si entre la celda `upper` y la de abajo hay botón
    fn linked(&mut self, upper: CellPos) -> bool {
        let lower = add(upper, [0, -1, 0]);
        let (Some(&a), Some(&b)) = (self.owner.get(&lower), self.owner.get(&upper)) else { return false };
        if a == b || self.grid.get(upper) == CellState::Outside || self.grid.get(lower) == CellState::Outside {
            return false;
        }
        match (a, b) {
            (Who::Brick(_), Who::Brick(_)) => false,
            // el ladrillo de abajo trae su botón sí o sí
            (Who::Brick(_), Who::Shell(_)) => true,
            _ => {
                let f = self.stud_ok;
                *self.stud_cache.entry(upper).or_insert_with(|| f(upper))
            }
        }
    }

    fn grip(&mut self, i: usize) -> u32 {
        let cells = self.drafts[i].cells.clone();
        let mut n = 0;
        for c in cells {
            n += self.linked(c) as u32 + self.linked(add(c, [0, 1, 0])) as u32;
        }
        n
    }

    /// Grupos de celdas vecinas con la misma clave
    fn components(cells: &[CellPos], key: impl Fn(CellPos) -> [i32; 4]) -> Vec<Vec<CellPos>> {
        let set: HashSet<CellPos> = cells.iter().copied().collect();
        let mut seen: HashSet<CellPos> = HashSet::new();
        let mut sorted = cells.to_vec();
        sorted.sort_by_key(|c| [c[1], c[2], c[0]]);
        let mut out = Vec::new();
        for start in sorted {
            if !seen.insert(start) {
                continue;
            }
            let (k, mut group, mut stack) = (key(start), vec![start], vec![start]);
            while let Some(c) = stack.pop() {
                for d in AROUND {
                    let n = add(c, d);
                    if set.contains(&n) && key(n) == k && seen.insert(n) {
                        group.push(n);
                        stack.push(n);
                    }
                }
            }
            group.sort_by_key(|c| [c[1], c[2], c[0]]);
            out.push(group);
        }
        out
    }

    fn push(&mut self, cells: Vec<CellPos>, slivers: Vec<CellPos>) -> usize {
        let i = self.drafts.len();
        for &c in cells.iter().chain(&slivers) {
            self.owner.insert(c, Who::Shell(i));
        }
        self.drafts.push(Draft { cells, slivers });
        i
    }

    /// Junta las piezas chicas o sin agarre con la vecina de su franja que más las toca
    fn merge_small(&mut self) {
        let limit = (self.cfg.max_studs + 2) as i32;
        for _ in 0..4 {
            let mut changed = false;
            for i in 0..self.drafts.len() {
                if self.drafts[i].cells.is_empty() || (self.drafts[i].cells.len() >= 2 && self.grip(i) >= self.cfg.min_grip) {
                    continue;
                }
                let band = self.band(self.drafts[i].cells[0][1]);
                let tag = (self.tag)(self.drafts[i].cells[0]);
                let mut touching: HashMap<usize, usize> = HashMap::new();
                for &c in &self.drafts[i].cells {
                    for d in AROUND {
                        let n = add(c, d);
                        if let Some(&Who::Shell(j)) = self.owner.get(&n) {
                            if j != i && self.band(n[1]) == band && self.grid.get(n) == CellState::Border && (self.tag)(n) == tag {
                                *touching.entry(j).or_default() += 1;
                            }
                        }
                    }
                }
                let fits = |j: &usize| {
                    let all = self.drafts[i].cells.iter().chain(&self.drafts[*j].cells);
                    [0, 2].iter().all(|&a| {
                        let (lo, hi) = all.clone().fold((i32::MAX, i32::MIN), |(l, h), c| (l.min(c[a]), h.max(c[a])));
                        hi - lo < limit
                    })
                };
                let best = touching.iter().filter(|(j, _)| fits(j)).max_by_key(|&(&j, &n)| (n, std::cmp::Reverse(j))).map(|(&j, _)| j);
                if let Some(j) = best {
                    let moved = std::mem::take(&mut self.drafts[i]);
                    for &c in moved.cells.iter().chain(&moved.slivers) {
                        self.owner.insert(c, Who::Shell(j));
                    }
                    self.drafts[j].cells.extend(moved.cells);
                    self.drafts[j].slivers.extend(moved.slivers);
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Las piezas que no se pueden poner bajando en vertical: las que quedan
    /// después de ir sacando las que no tienen nada debajo o nada encima
    fn stuck(&self, bricks: usize) -> Vec<Who> {
        let node = |w: Who| match w {
            Who::Brick(i) => i,
            Who::Shell(i) => bricks + i,
        };
        let total = bricks + self.drafts.len();
        let mut columns: HashMap<[i32; 2], Vec<(i32, usize)>> = HashMap::new();
        for (&c, &w) in &self.owner {
            columns.entry([c[0], c[2]]).or_default().push((c[1], node(w)));
        }
        let mut edges: HashSet<(usize, usize)> = HashSet::new();
        for col in columns.values_mut() {
            col.sort_unstable();
            for w in col.windows(2) {
                if w[0].1 != w[1].1 {
                    edges.insert((w[0].1, w[1].1));
                }
            }
        }
        let (mut above, mut below) = (vec![Vec::new(); total], vec![Vec::new(); total]);
        for &(a, b) in &edges {
            above[a].push(b);
            below[b].push(a);
        }
        let mut alive = vec![true; total];
        for (from, to) in [(&below, &above), (&above, &below)] {
            let mut pending: Vec<usize> = (0..total).map(|i| from[i].iter().filter(|&&j| alive[j]).count()).collect();
            let mut queue: Vec<usize> = (0..total).filter(|&i| alive[i] && pending[i] == 0).collect();
            while let Some(i) = queue.pop() {
                alive[i] = false;
                for &j in &to[i] {
                    if alive[j] {
                        pending[j] -= 1;
                        if pending[j] == 0 {
                            queue.push(j);
                        }
                    }
                }
            }
        }
        (0..total).filter(|&i| alive[i]).map(|i| if i < bricks { Who::Brick(i) } else { Who::Shell(i - bricks) }).collect()
    }

    /// Parte en capas las piezas trabadas hasta que todo se pueda armar
    fn untangle(&mut self, bricks: usize) -> (usize, Vec<usize>) {
        let mut splits = 0;
        loop {
            let stuck: Vec<usize> = self.stuck(bricks).into_iter().filter_map(|w| if let Who::Shell(i) = w { Some(i) } else { None }).collect();
            let tall: Vec<usize> = stuck.iter().copied().filter(|&i| self.drafts[i].cells.iter().any(|c| c[1] != self.drafts[i].cells[0][1])).collect();
            if tall.is_empty() {
                return (splits, stuck);
            }
            for i in tall {
                let old = std::mem::take(&mut self.drafts[i]);
                for c in old.cells.iter().chain(&old.slivers) {
                    self.owner.remove(c);
                }
                for layer in Self::components(&old.cells, |c| [c[1], 0, 0, 0]) {
                    let mine: HashSet<CellPos> = layer.iter().copied().collect();
                    let slivers = old.slivers.iter().copied().filter(|&s| SIDES.iter().any(|&d| mine.contains(&add(s, d)))).collect();
                    self.push(layer, slivers);
                }
                splits += 1;
            }
        }
    }
}

fn group(grid: &BrickGrid, interior: &[BrickPiece], cfg: &ShellConfig, stud_ok: &dyn Fn(CellPos) -> bool, has_model: &dyn Fn(CellPos) -> bool, tag: &dyn Fn(CellPos) -> i32) -> Result<ShellPlan> {
    if cfg.band_plates == 0 || cfg.max_studs == 0 {
        return Err(Print3dError::InvalidConfig("la franja y el lado máximo de la cáscara van desde 1".into()));
    }
    let mut p = Planner { grid, cfg: *cfg, owner: HashMap::new(), drafts: Vec::new(), stud_ok, tag, stud_cache: HashMap::new() };
    for (i, piece) in interior.iter().enumerate() {
        for c in piece.cells() {
            p.owner.insert(c, Who::Brick(i));
        }
    }
    let border: Vec<CellPos> = grid.cells_in(CellState::Border).collect();
    let groups = Planner::components(&border, |c| p.tile(c));
    for g in groups {
        p.push(g, Vec::new());
    }
    p.merge_small();
    // Celdas casi vacías: se las lleva una pieza vecina (primero las del lado)
    let mut near: Vec<CellPos> = border.iter().flat_map(|&c| AROUND.map(|d| add(c, d))).filter(|&c| !p.owner.contains_key(&c) && grid.get(c) == CellState::Outside).collect();
    near.sort_by_key(|c| [c[1], c[2], c[0]]);
    near.dedup();
    for c in near {
        let host = AROUND.iter().find_map(|&d| match p.owner.get(&add(c, d)) {
            Some(&Who::Shell(i)) if grid.get(add(c, d)) == CellState::Border => Some(i),
            _ => None,
        });
        if let Some(i) = host.filter(|_| has_model(c)) {
            p.drafts[i].slivers.push(c);
            p.owner.insert(c, Who::Shell(i));
        }
    }
    let (splits, stuck) = p.untangle(interior.len());

    // Números definitivos, de abajo hacia arriba
    let mut order: Vec<usize> = (0..p.drafts.len()).filter(|&i| !p.drafts[i].cells.is_empty()).collect();
    for &i in &order {
        p.drafts[i].cells.sort_by_key(|c| [c[1], c[2], c[0]]);
        p.drafts[i].slivers.sort_by_key(|c| [c[1], c[2], c[0]]);
    }
    order.sort_by_key(|&i| {
        let c = p.drafts[i].cells[0];
        [c[1], c[2], c[0]]
    });
    let ids: HashMap<usize, u32> = order.iter().enumerate().map(|(n, &i)| (i, cfg.first_id + n as u32)).collect();
    let name = |w: Who| match w {
        Who::Brick(i) => interior[i].id,
        Who::Shell(i) => ids[&i],
    };
    let mut links = Vec::new();
    let mut loose = Vec::new();
    for &i in &order {
        if p.grip(i) < cfg.min_grip {
            loose.push(ids[&i]);
        }
        for c in p.drafts[i].cells.clone() {
            for upper in [c, add(c, [0, 1, 0])] {
                if p.linked(upper) {
                    links.push(StudLink { cell: upper, lower: name(p.owner[&add(upper, [0, -1, 0])]), upper: name(p.owner[&upper]) });
                }
            }
        }
    }
    links.sort_by_key(|l| [l.cell[1], l.cell[2], l.cell[0]]);
    links.dedup();
    let mut blocked: Vec<u32> = stuck.iter().map(|i| ids[i]).collect();
    blocked.sort_unstable();
    let pieces = order.iter().map(|&i| ShellDraft { id: ids[&i], cells: p.drafts[i].cells.clone(), slivers: p.drafts[i].slivers.clone() }).collect();
    Ok(ShellPlan { pieces, links, loose, blocked, splits })
}

/// Reparte las celdas de borde en piezas. Es rápido: sirve para la vista previa.
/// `grid` ya pasó por [`prepare_grid`] e `interior` salió de esa misma rejilla.
pub fn plan_shell(mesh: &Mesh, grid: &BrickGrid, interior: &[BrickPiece], cfg: &ShellConfig) -> Result<ShellPlan> {
    plan_shell_colored(mesh, grid, interior, cfg, &HashMap::new())
}

/// Igual que [`plan_shell`], pero cortando las piezas por el límite de color:
/// `colors` trae el color de cada celda de borde (de [`crate::cell_colors`]) y
/// ninguna pieza junta celdas de dos colores.
pub fn plan_shell_colored(mesh: &Mesh, grid: &BrickGrid, interior: &[BrickPiece], cfg: &ShellConfig, colors: &HashMap<CellPos, usize>) -> Result<ShellPlan> {
    let solid = Solid::new(mesh, grid.system.pitch)?;
    let size = grid.system.cell_size();
    let has_model = |c: CellPos| {
        let m = grid.cell_min(c);
        (0..27).any(|k| {
            let f = [k % 3, k / 3 % 3, k / 9].map(|i| (i as Real + 0.5) / 3.0);
            solid.inside([m.x() + size[0] * f[0], m.y() + size[1] * f[1], m.z() + size[2] * f[2]])
        })
    };
    group(grid, interior, cfg, &|c| stud_fits(&solid, grid, c, cfg.stud_margin), &has_model, &|c| colors.get(&c).map_or(-1, |&i| i as i32))
}

/// Orden para armar todo el modelo: de abajo hacia arriba, cada pieza después
/// de las que le quedan debajo. Las que no entran (`blocked`) van al final.
pub fn assembly_order(interior: &[BrickPiece], plan: &ShellPlan) -> Vec<u32> {
    let mut columns: HashMap<[i32; 2], Vec<(i32, u32)>> = HashMap::new();
    let mut bottom: HashMap<u32, i32> = HashMap::new();
    let mut put = |c: CellPos, id: u32| {
        columns.entry([c[0], c[2]]).or_default().push((c[1], id));
        let b = bottom.entry(id).or_insert(c[1]);
        *b = (*b).min(c[1]);
    };
    for piece in interior {
        piece.cells().for_each(|c| put(c, piece.id));
    }
    for piece in &plan.pieces {
        piece.cells.iter().chain(&piece.slivers).for_each(|&c| put(c, piece.id));
    }
    let mut above: HashMap<u32, HashSet<u32>> = HashMap::new();
    let mut pending: HashMap<u32, usize> = bottom.keys().map(|&id| (id, 0)).collect();
    for col in columns.values_mut() {
        col.sort_unstable();
        for w in col.windows(2) {
            if w[0].1 != w[1].1 && above.entry(w[0].1).or_default().insert(w[1].1) {
                *pending.get_mut(&w[1].1).unwrap() += 1;
            }
        }
    }
    let mut ready: BTreeSet<(i32, u32)> = pending.iter().filter(|&(_, &n)| n == 0).map(|(&id, _)| (bottom[&id], id)).collect();
    let mut order = Vec::with_capacity(bottom.len());
    while let Some((_, id)) = ready.pop_first() {
        order.push(id);
        for &up in above.get(&id).into_iter().flatten() {
            let n = pending.get_mut(&up).unwrap();
            *n -= 1;
            if *n == 0 {
                ready.insert((bottom[&up], up));
            }
        }
    }
    let placed: HashSet<u32> = order.iter().copied().collect();
    let mut rest: Vec<(i32, u32)> = bottom.iter().filter(|(id, _)| !placed.contains(id)).map(|(&id, &b)| (b, id)).collect();
    rest.sort_unstable();
    order.extend(rest.into_iter().map(|(_, id)| id));
    order
}

// ═══════════════════════════════════════════════════════════════════════════
// FORMA DE LAS PIEZAS
// ═══════════════════════════════════════════════════════════════════════════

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

fn checked(m: Manifold) -> Result<Manifold> {
    match m.status() {
        MfError::NoError => Ok(m),
        e => Err(geo(e)),
    }
}

fn boxed(lo: [Real; 3], hi: [Real; 3]) -> Manifold {
    Manifold::cube(Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]), false).translate(Vec3::new(lo[0], lo[1], lo[2]))
}

fn cyl_y(cx: Real, cz: Real, r: Real, y0: Real, y1: Real) -> Manifold {
    Manifold::cylinder(y1 - y0, r, r, SEGMENTS).rotate(-90.0, 0.0, 0.0).translate(Vec3::new(cx, y0, cz))
}

/// Da forma a las piezas del reparto: recorta el modelo y pone botones y huecos.
/// Es la parte lenta (una booleana por pieza).
pub fn build_shell(mesh: &Mesh, grid: &BrickGrid, interior: &[BrickPiece], plan: &ShellPlan, fit: &BrickFit, cfg: &ShellConfig) -> Result<(Vec<ShellPiece>, ShellReport)> {
    let system: &BrickSystem = &grid.system;
    let size = system.cell_size();
    let model = to_manifold(mesh)?;
    let mut owner: HashMap<CellPos, u32> = HashMap::new();
    for piece in interior {
        piece.cells().for_each(|c| {
            owner.insert(c, piece.id);
        });
    }
    for piece in &plan.pieces {
        for &c in piece.cells.iter().chain(&piece.slivers) {
            owner.insert(c, piece.id);
        }
    }
    let (mut studs_of, mut sockets_of): (HashMap<u32, Vec<CellPos>>, HashMap<u32, Vec<CellPos>>) = Default::default();
    for l in &plan.links {
        studs_of.entry(l.lower).or_default().push(l.cell);
        sockets_of.entry(l.upper).or_default().push(l.cell);
    }
    let band = cfg.band_plates.max(1) as i32;
    let reach = (0..3).map(|a| grid.size[a] as Real * size[a] + 4.0 * size[a]).fold(0.0, Real::max);
    let mut slabs: HashMap<i32, Manifold> = HashMap::new();
    let stud_r = fit.stud_diameter(system) * 0.5;
    let socket_r = (system.stud_diameter + fit.socket_extra() + cfg.round_socket_extra) * 0.5;
    let crumb = 0.02 * size[0] * size[1] * size[2];

    let mut out = Vec::with_capacity(plan.pieces.len());
    let mut report = ShellReport { studs: plan.links.len(), loose: plan.loose.clone(), blocked: plan.blocked.clone(), ..Default::default() };
    for piece in &plan.pieces {
        // El modelo recortado a la franja de la pieza (se reutiliza entre piezas)
        let b = piece.cells[0][1].div_euclid(band);
        if !slabs.contains_key(&b) {
            let y0 = grid.origin[1] + ((b * band - 1) as Real) * size[1];
            let y1 = grid.origin[1] + (((b + 1) * band + 1) as Real) * size[1];
            let slab = boxed([grid.origin[0] - reach, y0, grid.origin[2] - reach], [grid.origin[0] + reach, y1, grid.origin[2] + reach]);
            slabs.insert(b, checked(model.intersection(&slab))?);
        }
        let mut body: Option<Manifold> = None;
        for &c in piece.cells.iter().chain(&piece.slivers) {
            let m = grid.cell_min(c);
            let (mut lo, mut hi) = ([m.x(), m.y(), m.z()], [m.x() + size[0], m.y() + size[1], m.z() + size[2]]);
            for a in 0..3 {
                for (dir, edge) in [(-1, &mut lo[a]), (1, &mut hi[a])] {
                    let mut d = [0; 3];
                    d[a] = dir;
                    let grow = match owner.get(&add(c, d)) {
                        Some(&id) if id == piece.id => WELD,
                        Some(_) if a != 1 => -cfg.joint_gap,
                        _ => 0.0,
                    };
                    *edge += grow * dir as Real;
                }
            }
            let cell = boxed(lo, hi);
            body = Some(match body {
                Some(b) => b.union(&cell),
                None => cell,
            });
        }
        let Some(body) = body else { continue };
        let mut shape = slabs[&b].intersection(&body);
        let center = |c: CellPos| (grid.cell_center(c), grid.cell_min(c).y());
        for &c in studs_of.get(&piece.id).into_iter().flatten() {
            let (p, y) = center(c);
            shape = shape.union(&cyl_y(p.x(), p.z(), stud_r, y - WELD, y + system.stud_height));
        }
        for &c in sockets_of.get(&piece.id).into_iter().flatten() {
            let (p, y) = center(c);
            shape = shape.difference(&cyl_y(p.x(), p.z(), socket_r, y - WELD, y + system.stud_height + 0.2 * system.factor()));
        }
        let shape = checked(shape)?;
        let mut parts: Vec<(Real, Manifold)> = shape.decompose().into_iter().map(|p| (p.volume().abs(), p)).filter(|p| p.0 > crumb * 0.05).collect();
        parts.sort_by(|a, b| b.0.total_cmp(&a.0));
        let Some(largest) = parts.first().map(|p| p.0) else {
            report.empty += 1;
            continue;
        };
        parts.retain(|p| p.0 >= largest * 0.02);
        if parts.len() > 1 {
            report.fragmented.push(piece.id);
        }
        report.volume += parts.iter().map(|p| p.0).sum::<Real>();
        let solids: Vec<Manifold> = parts.into_iter().map(|p| p.1).collect();
        let mesh = from_manifold(&if solids.len() == 1 { solids.into_iter().next().unwrap() } else { Manifold::compose(&solids) });
        out.push(ShellPiece { id: piece.id, cells: piece.cells.clone(), mesh, color: None, locked: false });
    }
    report.pieces = out.len();
    Ok((out, report))
}

// ═══════════════════════════════════════════════════════════════════════════
// PRUEBAS
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::types::BrickShape;
    use crate::bricks::voxel::{GridConfig, voxelize};

    fn v(x: Real, y: Real, z: Real) -> Vector3 {
        Vector3::new(x, y, z)
    }

    fn cuboid(min: [Real; 3], d: [Real; 3]) -> Mesh {
        from_manifold(&boxed(min, [min[0] + d[0], min[1] + d[1], min[2] + d[2]]))
    }

    fn sphere(center: [Real; 3], r: Real) -> Mesh {
        from_manifold(&Manifold::sphere(r, 64).translate(Vec3::new(center[0], center[1], center[2])))
    }

    /// Interior de prueba: una placa 1×1 por celda de dentro
    fn plates(grid: &BrickGrid) -> Vec<BrickPiece> {
        grid.cells_in(CellState::Inside).enumerate().map(|(i, c)| BrickPiece { id: i as u32 + 1, shape: BrickShape::block(1, 1, 1), cell: c, turns: 0, color: None, locked: false }).collect()
    }

    fn ready(mesh: &Mesh) -> (BrickGrid, Vec<BrickPiece>, ShellConfig) {
        let mut grid = voxelize(mesh, &GridConfig::default()).unwrap();
        let mut cfg = ShellConfig::default();
        prepare_grid(mesh, &mut grid, &cfg).unwrap();
        let interior = plates(&grid);
        cfg.first_id = interior.len() as u32 + 1;
        (grid, interior, cfg)
    }

    #[test]
    fn inside_test_on_sphere() {
        let s = Solid::new(&sphere([0.0, 0.0, 0.0], 10.0), 8.0).unwrap();
        assert!(s.inside([0.0, 0.0, 0.0]) && s.inside([6.0, -5.0, 3.0]));
        assert!(!s.inside([8.0, 8.0, 0.0]) && !s.inside([0.0, 10.5, 0.0]) && !s.inside([50.0, 0.0, 0.0]));
        let _ = v(0.0, 0.0, 0.0);
    }

    #[test]
    fn every_border_cell_has_one_piece() {
        let mesh = sphere([0.0, 20.0, 0.0], 20.0);
        let (grid, interior, cfg) = ready(&mesh);
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        let mut seen = HashSet::new();
        for p in &plan.pieces {
            assert!(!p.cells.is_empty());
            for c in &p.cells {
                assert_eq!(grid.get(*c), CellState::Border);
                assert!(seen.insert(*c), "celda repetida {c:?}");
            }
            for c in &p.slivers {
                assert_eq!(grid.get(*c), CellState::Outside);
            }
        }
        assert_eq!(seen.len(), grid.count(CellState::Border));
        assert!(plan.blocked.is_empty(), "no entran: {:?}", plan.blocked);
        assert!(plan.loose.len() * 10 <= plan.pieces.len(), "sueltas {} de {}", plan.loose.len(), plan.pieces.len());
        // el orden pone cada pieza después de las de abajo
        let order = assembly_order(&interior, &plan);
        assert_eq!(order.len(), interior.len() + plan.pieces.len());
        let at: HashMap<u32, usize> = order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        for l in &plan.links {
            assert!(at[&l.lower] < at[&l.upper]);
        }
        assert_eq!(plan, plan_shell(&mesh, &grid, &interior, &cfg).unwrap());
    }

    #[test]
    fn shell_rebuilds_the_model() {
        let mesh = sphere([0.0, 20.0, 0.0], 20.0);
        let (grid, interior, cfg) = ready(&mesh);
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        let (pieces, report) = build_shell(&mesh, &grid, &interior, &plan, &BrickFit::fdm(), &cfg).unwrap();
        assert_eq!(report.pieces, pieces.len());
        assert_eq!(report.empty, 0);
        assert!(report.studs > 0);
        for p in &pieces {
            assert!(p.mesh.volume() > 0.0, "pieza {} sin volumen", p.id);
        }
        let cell = grid.system.cell_size();
        let inside = grid.count(CellState::Inside) as Real * cell[0] * cell[1] * cell[2];
        let ratio = (report.volume + inside) / mesh.volume();
        assert!((0.9..1.02).contains(&ratio), "se reconstruye {ratio}");
        // las piezas no se pisan
        let solids: Vec<Manifold> = pieces.iter().take(12).map(|p| to_manifold(&p.mesh).unwrap()).collect();
        for i in 0..solids.len() {
            for j in 0..i {
                assert!(solids[i].intersection(&solids[j]).volume().abs() < 1e-3);
            }
        }
    }

    #[test]
    fn aligned_cube_gets_shell_with_sockets() {
        let mesh = cuboid([0.0, 0.0, 0.0], [48.0, 19.2, 48.0]);
        let (grid, interior, cfg) = ready(&mesh);
        assert!(grid.count(CellState::Border) > 0 && grid.count(CellState::Inside) > 0);
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        // el techo agarra los botones del interior
        assert!(plan.links.iter().any(|l| grid.get(add(l.cell, [0, -1, 0])) == CellState::Inside));
        assert!(plan.blocked.is_empty());
        let (pieces, report) = build_shell(&mesh, &grid, &interior, &plan, &BrickFit::fdm(), &cfg).unwrap();
        assert!(report.fragmented.is_empty());
        let cell = grid.system.cell_size();
        let border = grid.count(CellState::Border) as Real * cell[0] * cell[1] * cell[2];
        let total: Real = pieces.iter().map(|p| p.mesh.volume()).sum();
        assert!(total < border && total > 0.85 * border, "cáscara {total} de {border}");
    }

    #[test]
    fn colors_cut_the_pieces() {
        let mesh = cuboid([0.0, 0.0, 0.0], [48.0, 19.2, 48.0]);
        let (grid, interior, cfg) = ready(&mesh);
        let colors: HashMap<CellPos, usize> = grid.cells_in(CellState::Border).map(|c| (c, (c[0] >= 3) as usize)).collect();
        let plan = plan_shell_colored(&mesh, &grid, &interior, &cfg, &colors).unwrap();
        for p in &plan.pieces {
            assert!(p.cells.iter().all(|c| colors[c] == colors[&p.cells[0]]), "pieza {} mezcla colores", p.id);
        }
        assert!(plan.pieces.len() > plan_shell(&mesh, &grid, &interior, &cfg).unwrap().pieces.len());
    }

    #[test]
    fn piece_wrapping_a_brick_is_split() {
        // Una C de cáscara que abraza una placa del interior por arriba y por abajo
        let mut grid = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [2, 3, 1]);
        for c in [[0, 0, 0], [0, 1, 0], [0, 2, 0], [1, 0, 0], [1, 2, 0]] {
            grid.set(c, CellState::Border);
        }
        grid.set([1, 1, 0], CellState::Inside);
        let interior = plates(&grid);
        let cfg = ShellConfig { first_id: 10, ..Default::default() };
        let plan = group(&grid, &interior, &cfg, &|_| true, &|_| false, &|_| 0).unwrap();
        assert!(plan.splits >= 1);
        assert!(plan.blocked.is_empty());
        assert!(plan.pieces.len() >= 3);
        let order = assembly_order(&interior, &plan);
        assert_eq!(order.len(), 1 + plan.pieces.len());
    }

    #[test]
    fn thin_top_moves_cells_to_the_shell() {
        // Una cúpula baja: el interior de más arriba queda sin lugar para su botón
        let mesh = from_manifold(&Manifold::sphere(40.0, 64).scale(Vec3::new(1.0, 0.3, 1.0)).translate(Vec3::new(0.0, 12.0, 0.0)));
        let mut grid = voxelize(&mesh, &GridConfig::default()).unwrap();
        let before = grid.count(CellState::Inside);
        let moved = prepare_grid(&mesh, &mut grid, &ShellConfig::default()).unwrap();
        assert!(moved > 0 && grid.count(CellState::Inside) < before);
        let solid = Solid::new(&mesh, 8.0).unwrap();
        for c in grid.cells_in(CellState::Inside) {
            let up = add(c, [0, 1, 0]);
            assert!(grid.get(up) != CellState::Outside);
            assert!(grid.get(up) == CellState::Inside || stud_fits(&solid, &grid, up, 0.6));
        }
    }
}
