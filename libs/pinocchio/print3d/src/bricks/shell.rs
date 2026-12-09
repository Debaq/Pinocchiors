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
//! ## Piezas fijadas
//!
//! Una pieza retocada a mano queda fijada ([`LockedShell`]): en cada replanteo
//! ([`plan_shell_locked`]) sus celdas se reservan tal cual, con su número, y el
//! resto se reparte alrededor. Sus botones y huecos son los que tenía al
//! fijarla. No se junta con otras ni se parte en capas (si no se puede poner
//! bajando, queda en `blocked`). Si la rejilla cambió y sus celdas ya no son de
//! borde, se ignora en ese reparto y se informa en `stale`. Su malla la guarda
//! quien llama y la pasa a [`build_shell_with`]; [`check_retouched`] revisa que
//! siga calzando con sus vecinas.
//!
//! - Las piezas no doblan aristas vivas (`follow_edges`): el corte cae junto a la arista.
//! - Una pieza que queda sin botones y puede entrar de lado lleva una espiga
//!   lateral hacia su vecina (`side_pegs`); si no hay cómo, se informa como suelta, para pegar.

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
    /// Sin uso: la holgura de los huecos redondos ahora se mide con la tira de
    /// prueba y vive en [`BrickFit::round_extra`]. Se conserva para leer proyectos guardados.
    pub round_socket_extra: Real,
    /// Material mínimo alrededor de un botón, en mm del sistema estándar
    pub stud_margin: Real,
    /// Número de la primera pieza (después de las del interior)
    pub first_id: u32,
    /// Cortar las piezas por las aristas del modelo: ninguna pieza dobla una arista viva
    pub follow_edges: bool,
    /// Espiga lateral para las piezas que quedan sin botones (entran de lado)
    pub side_pegs: bool,
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self { band_plates: 3, max_studs: 4, min_grip: 1, joint_gap: 0.1, round_socket_extra: 0.05, stud_margin: 0.6, first_id: 1, follow_edges: true, side_pegs: true }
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

/// Una espiga lateral: sujeta una pieza que quedó sin botones y entra de lado
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SideLink {
    /// Celda de la pieza que lleva la espiga
    pub cell: CellPos,
    /// Hacia dónde apunta la espiga (un botón en X o en Z): ahí está la pieza que la recibe
    pub dir: CellPos,
    /// Pieza que lleva la espiga (entra de lado, al final)
    pub piece: u32,
    /// Pieza que lleva el agujero
    pub into: u32,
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
    /// Fijada a mano: salió tal cual de un [`LockedShell`]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

/// Una pieza de la cáscara fijada a mano (p. ej. retocada en Diseñar): se
/// respeta tal cual en cada replanteo, con su número. Su malla no va aquí: la
/// guarda quien llama y la pasa a [`build_shell_with`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedShell {
    /// Número de la pieza: no cambia entre replanteos y ninguna pieza nueva lo usa
    pub id: u32,
    /// Celdas de borde que cubre
    pub cells: Vec<CellPos>,
    /// Celdas casi vacías que se lleva
    #[serde(default)]
    pub slivers: Vec<CellPos>,
    /// Celdas donde lleva botón hacia la pieza de arriba (la celda de arriba)
    #[serde(default)]
    pub studs: Vec<CellPos>,
    /// Celdas donde lleva hueco para el botón de la pieza de abajo
    #[serde(default)]
    pub sockets: Vec<CellPos>,
}

impl LockedShell {
    /// La pieza `id` del reparto tal como está ahora, con sus botones y huecos
    pub fn from_plan(plan: &ShellPlan, id: u32) -> Option<Self> {
        let d = plan.pieces.iter().find(|p| p.id == id)?;
        let studs = plan.links.iter().filter(|l| l.lower == id).map(|l| l.cell).collect();
        let sockets = plan.links.iter().filter(|l| l.upper == id).map(|l| l.cell).collect();
        Some(Self { id, cells: d.cells.clone(), slivers: d.slivers.clone(), studs, sockets })
    }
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
    /// Piezas fijadas que no se usaron porque sus celdas ya no son de borde (la
    /// rejilla cambió) o pisan a otra: esta vez se repartieron solas
    #[serde(default)]
    pub stale: Vec<u32>,
    /// Espigas laterales de las piezas sin botones
    #[serde(default)]
    pub side_links: Vec<SideLink>,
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
    /// Espigas laterales puestas
    #[serde(default)]
    pub side_pegs: usize,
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

/// Radio y largo de la espiga lateral: cabe en el alto de una placa
fn side_peg(system: &BrickSystem) -> (Real, Real) {
    (0.32 * system.plate_height, 0.3 * system.pitch)
}

/// Zonas de la superficie separadas por aristas vivas: a cada celda de borde le
/// toca el número de su zona. Dos celdas vecinas son de la misma zona si la
/// superficie mira casi hacia el mismo lado en las dos (menos de 30°); las
/// celdas que quedan sobre una arista se van con la zona vecina.
fn edge_regions(solid: &Solid, grid: &BrickGrid) -> HashMap<CellPos, i32> {
    let size = grid.system.cell_size();
    let step = 0.5 * size[0].min(size[1]);
    let mut sum: HashMap<CellPos, [Real; 3]> = HashMap::new();
    for t in &solid.tris {
        let (e1, e2) = ([0, 1, 2].map(|k| t[1][k] - t[0][k]), [0, 1, 2].map(|k| t[2][k] - t[0][k]));
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if len < 1e-12 {
            continue;
        }
        let longest = [e1, e2, [0, 1, 2].map(|k| e2[k] - e1[k])].iter().map(|e| (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt()).fold(0.0, Real::max);
        let s = ((longest / step).ceil() as usize).clamp(1, 24);
        for i in 0..s {
            for j in 0..(s - i) {
                // centro de cada triangulito, corrido un pelo hacia dentro del modelo
                let (u, v) = ((i as Real + 1.0 / 3.0) / s as Real, (j as Real + 1.0 / 3.0) / s as Real);
                let c: CellPos = [0, 1, 2].map(|k| {
                    let p = t[0][k] + e1[k] * u + e2[k] * v - n[k] / len * 1e-6 * size[k];
                    ((p - grid.origin[k]) / size[k]).floor() as i32
                });
                if grid.get(c) == CellState::Border {
                    let acc = sum.entry(c).or_insert([0.0; 3]);
                    for k in 0..3 {
                        acc[k] += n[k] / (s * s) as Real;
                    }
                }
            }
        }
    }
    let normal: HashMap<CellPos, [Real; 3]> = sum
        .into_iter()
        .filter_map(|(c, n)| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            (len > 1e-12).then(|| (c, n.map(|v| v / len)))
        })
        .collect();
    let dot = |a: &[Real; 3], b: &[Real; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut cells: Vec<CellPos> = grid.cells_in(CellState::Border).collect();
    cells.sort_by_key(|c| [c[1], c[2], c[0]]);
    // Celdas lisas: casi todos sus vecinos miran hacia el mismo lado
    let flat: HashSet<CellPos> = cells
        .iter()
        .copied()
        .filter(|c| {
            let Some(n) = normal.get(c) else { return false };
            let near: Vec<&[Real; 3]> = AROUND.iter().filter_map(|&d| normal.get(&add(*c, d))).collect();
            !near.is_empty() && near.iter().filter(|m| dot(n, m) > 0.906).count() * 3 >= near.len() * 2
        })
        .collect();
    let mut region: HashMap<CellPos, i32> = HashMap::new();
    let mut next = 0;
    for &start in &cells {
        if !flat.contains(&start) || region.contains_key(&start) {
            continue;
        }
        let (mut members, mut stack) = (vec![start], vec![start]);
        region.insert(start, next);
        while let Some(c) = stack.pop() {
            for d in AROUND {
                let m = add(c, d);
                if flat.contains(&m) && !region.contains_key(&m) && dot(&normal[&c], &normal[&m]) > 0.866 {
                    region.insert(m, next);
                    members.push(m);
                    stack.push(m);
                }
            }
        }
        if members.len() < 4 {
            members.iter().for_each(|m| {
                region.remove(m);
            });
        } else {
            next += 1;
        }
    }
    // El resto (aristas, celdas sin superficie, zonas mínimas) se va con la zona vecina
    let mut front: Vec<CellPos> = cells.iter().copied().filter(|c| region.contains_key(c)).collect();
    while !front.is_empty() {
        let mut grown = Vec::new();
        for c in front {
            for d in AROUND {
                let m = add(c, d);
                if grid.get(m) == CellState::Border && !region.contains_key(&m) {
                    region.insert(m, region[&c]);
                    grown.push(m);
                }
            }
        }
        grown.sort_by_key(|c| [c[1], c[2], c[0]]);
        front = grown;
    }
    region
}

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
    /// Lugar en la lista de fijadas, si lo es
    locked: Option<usize>,
}

/// Botones y huecos de una pieza fijada
struct Fixed {
    id: u32,
    studs: HashSet<CellPos>,
    sockets: HashSet<CellPos>,
}

struct Planner<'a> {
    grid: &'a BrickGrid,
    cfg: ShellConfig,
    owner: HashMap<CellPos, Who>,
    drafts: Vec<Draft>,
    fixed: Vec<Fixed>,
    stud_ok: &'a dyn Fn(CellPos) -> bool,
    tag: &'a dyn Fn(CellPos) -> i32,
    /// Zona entre aristas: corta las piezas, pero no impide juntar las chicas
    soft: &'a dyn Fn(CellPos) -> i32,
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
        [band, (c[0] + shift).div_euclid(m), (c[2] + shift).div_euclid(m), (self.tag)(c).wrapping_mul(100_003).wrapping_add((self.soft)(c))]
    }

    /// Si entre la celda `upper` y la de abajo hay botón
    fn linked(&mut self, upper: CellPos) -> bool {
        let lower = add(upper, [0, -1, 0]);
        let (Some(&a), Some(&b)) = (self.owner.get(&lower), self.owner.get(&upper)) else { return false };
        if a == b || self.grid.get(upper) == CellState::Outside || self.grid.get(lower) == CellState::Outside {
            return false;
        }
        // Una fijada trae los botones y huecos que tenía: no cambian
        let fixed = |w: Who| match w {
            Who::Shell(i) => self.drafts[i].locked,
            Who::Brick(_) => None,
        };
        match (fixed(a), fixed(b)) {
            (Some(k), Some(j)) => return self.fixed[k].studs.contains(&upper) && self.fixed[j].sockets.contains(&upper),
            (Some(k), None) => return self.fixed[k].studs.contains(&upper),
            (None, Some(j)) => return self.fixed[j].sockets.contains(&upper),
            (None, None) => {}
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
        self.drafts.push(Draft { cells, slivers, locked: None });
        i
    }

    /// Junta las piezas chicas o sin agarre con la vecina de su franja que más las toca
    fn merge_small(&mut self) {
        let limit = (self.cfg.max_studs + 2) as i32;
        for _ in 0..4 {
            let mut changed = false;
            for i in 0..self.drafts.len() {
                if self.drafts[i].cells.is_empty() || self.drafts[i].locked.is_some() || (self.drafts[i].cells.len() >= 2 && self.grip(i) >= self.cfg.min_grip) {
                    continue;
                }
                let band = self.band(self.drafts[i].cells[0][1]);
                let tag = (self.tag)(self.drafts[i].cells[0]);
                let mut touching: HashMap<usize, usize> = HashMap::new();
                for &c in &self.drafts[i].cells {
                    for d in AROUND {
                        let n = add(c, d);
                        if let Some(&Who::Shell(j)) = self.owner.get(&n) {
                            if j != i && self.drafts[j].locked.is_none() && self.band(n[1]) == band && self.grid.get(n) == CellState::Border && (self.tag)(n) == tag {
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
            // Las fijadas no se parten: si no entran, quedan como trabadas
            let tall: Vec<usize> = stuck.iter().copied().filter(|&i| self.drafts[i].locked.is_none() && self.drafts[i].cells.iter().any(|c| c[1] != self.drafts[i].cells[0][1])).collect();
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

#[allow(clippy::too_many_arguments)]
fn group(
    grid: &BrickGrid,
    interior: &[BrickPiece],
    cfg: &ShellConfig,
    locked: &[LockedShell],
    stud_ok: &dyn Fn(CellPos) -> bool,
    has_model: &dyn Fn(CellPos) -> bool,
    tag: &dyn Fn(CellPos) -> i32,
    soft: &dyn Fn(CellPos) -> i32,
    side_ok: &dyn Fn(CellPos, CellPos) -> bool,
) -> Result<ShellPlan> {
    if cfg.band_plates == 0 || cfg.max_studs == 0 {
        return Err(Print3dError::InvalidConfig("la franja y el lado máximo de la cáscara van desde 1".into()));
    }
    let mut p = Planner { grid, cfg: *cfg, owner: HashMap::new(), drafts: Vec::new(), fixed: Vec::new(), stud_ok, tag, soft, stud_cache: HashMap::new() };
    for (i, piece) in interior.iter().enumerate() {
        for c in piece.cells() {
            p.owner.insert(c, Who::Brick(i));
        }
    }
    // Las fijadas primero, tal cual; las que ya no calzan con la rejilla se reparten solas
    let mut stale = Vec::new();
    let interior_ids: HashSet<u32> = interior.iter().map(|b| b.id).collect();
    for lk in locked {
        let mut seen = HashSet::new();
        let fits = !lk.cells.is_empty()
            && !interior_ids.contains(&lk.id)
            && !p.fixed.iter().any(|f| f.id == lk.id)
            && lk.cells.iter().all(|&c| grid.get(c) == CellState::Border)
            && lk.slivers.iter().all(|&c| grid.get(c) == CellState::Outside)
            && lk.cells.iter().chain(&lk.slivers).all(|c| !p.owner.contains_key(c) && seen.insert(*c));
        if !fits {
            stale.push(lk.id);
            continue;
        }
        let i = p.push(lk.cells.clone(), lk.slivers.clone());
        p.drafts[i].locked = Some(p.fixed.len());
        p.fixed.push(Fixed { id: lk.id, studs: lk.studs.iter().copied().collect(), sockets: lk.sockets.iter().copied().collect() });
    }
    let border: Vec<CellPos> = grid.cells_in(CellState::Border).filter(|c| !p.owner.contains_key(c)).collect();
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
            Some(&Who::Shell(i)) if grid.get(add(c, d)) == CellState::Border && p.drafts[i].locked.is_none() => Some(i),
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
    // Las fijadas conservan su número; las demás toman los libres desde `first_id`
    // (ni el de una fijada que esta vez no se usó: su malla retocada podría caerle a otra pieza)
    let taken: HashSet<u32> = locked.iter().map(|l| l.id).collect();
    let mut next = cfg.first_id;
    let mut ids: HashMap<usize, u32> = HashMap::new();
    for &i in &order {
        let id = match p.drafts[i].locked {
            Some(k) => p.fixed[k].id,
            None => {
                while taken.contains(&next) || interior_ids.contains(&next) {
                    next += 1;
                }
                next += 1;
                next - 1
            }
        };
        ids.insert(i, id);
    }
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
    // Espigas laterales: una pieza sin ningún botón que puede salir de lado sin
    // chocar con nada entra de lado, con una o dos espigas hacia su vecina
    let mut side_links: Vec<SideLink> = Vec::new();
    if cfg.side_pegs {
        let linked: HashSet<u32> = links.iter().flat_map(|l| [l.lower, l.upper]).collect();
        let mut hosts: HashSet<u32> = HashSet::new();
        let reach = grid.size[0].max(grid.size[2]) as i32 + 2;
        for &i in &order {
            let id = ids[&i];
            if !loose.contains(&id) || linked.contains(&id) || hosts.contains(&id) || p.drafts[i].locked.is_some() {
                continue;
            }
            let all: Vec<CellPos> = p.drafts[i].cells.iter().chain(&p.drafts[i].slivers).copied().collect();
            for out in SIDES {
                let free = all.iter().all(|&c| (1..=reach).all(|k| p.owner.get(&[c[0] + out[0] * k, c[1], c[2] + out[2] * k]).is_none_or(|&w| w == Who::Shell(i))));
                if !free {
                    continue;
                }
                let dir = [-out[0], 0, -out[2]];
                let side: HashSet<u32> = side_links.iter().map(|l| l.piece).collect();
                let found: Vec<(CellPos, u32)> = p.drafts[i]
                    .cells
                    .iter()
                    .filter_map(|&c| match p.owner.get(&add(c, dir)) {
                        Some(&Who::Shell(j)) if j != i && !side.contains(&ids[&j]) && side_ok(c, dir) => Some((c, ids[&j])),
                        _ => None,
                    })
                    .collect();
                if let Some(&(first, into)) = found.first() {
                    let mut picks = vec![(first, into)];
                    if let Some(&last) = found.last().filter(|l| l.0 != first) {
                        picks.push(last);
                    }
                    for (cell, into) in picks {
                        side_links.push(SideLink { cell, dir, piece: id, into });
                        hosts.insert(into);
                    }
                    break;
                }
            }
        }
        loose.retain(|id| !side_links.iter().any(|l| l.piece == *id));
    }
    let mut blocked: Vec<u32> = stuck.iter().map(|i| ids[i]).collect();
    blocked.sort_unstable();
    let pieces = order.iter().map(|&i| ShellDraft { id: ids[&i], cells: p.drafts[i].cells.clone(), slivers: p.drafts[i].slivers.clone(), locked: p.drafts[i].locked.is_some() }).collect();
    Ok(ShellPlan { pieces, links, loose, blocked, splits, stale, side_links })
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
    plan_shell_locked(mesh, grid, interior, cfg, colors, &[])
}

/// Igual que [`plan_shell_colored`], respetando las piezas fijadas a mano:
/// sus celdas no entran al reparto, conservan su número y sus encajes. Las que
/// ya no calzan con la rejilla se informan en [`ShellPlan::stale`].
pub fn plan_shell_locked(mesh: &Mesh, grid: &BrickGrid, interior: &[BrickPiece], cfg: &ShellConfig, colors: &HashMap<CellPos, usize>, locked: &[LockedShell]) -> Result<ShellPlan> {
    let solid = Solid::new(mesh, grid.system.pitch)?;
    let size = grid.system.cell_size();
    let has_model = |c: CellPos| {
        let m = grid.cell_min(c);
        (0..27).any(|k| {
            let f = [k % 3, k / 3 % 3, k / 9].map(|i| (i as Real + 0.5) / 3.0);
            solid.inside([m.x() + size[0] * f[0], m.y() + size[1] * f[1], m.z() + size[2] * f[2]])
        })
    };
    let regions = if cfg.follow_edges { edge_regions(&solid, grid) } else { HashMap::new() };
    let side_ok = |c: CellPos, dir: CellPos| {
        let (r, len) = side_peg(&grid.system);
        let m = grid.cell_center(c);
        let face = [m.x() + dir[0] as Real * size[0] * 0.5, m.y(), m.z() + dir[2] as Real * size[2] * 0.5];
        let around = r + cfg.stud_margin * grid.system.factor() * 0.5;
        [-0.3 * size[0], len + 0.3 * grid.system.factor()].iter().all(|&t| {
            let at = [face[0] + dir[0] as Real * t, face[1], face[2] + dir[2] as Real * t];
            solid.inside(at)
                && (0..8).all(|k| {
                    let a = std::f64::consts::TAU * k as Real / 8.0;
                    // el círculo va en el plano que cruza a la espiga
                    solid.inside([at[0] + dir[2].abs() as Real * around * a.cos(), at[1] + around * a.sin(), at[2] + dir[0].abs() as Real * around * a.cos()])
                })
        })
    };
    group(
        grid,
        interior,
        cfg,
        locked,
        &|c| stud_fits(&solid, grid, c, cfg.stud_margin),
        &has_model,
        &|c| colors.get(&c).map_or(-1, |&i| i as i32),
        &|c| regions.get(&c).copied().unwrap_or(-1),
        &side_ok,
    )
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
    // Las que entran de lado van al final, cuando su vecina ya está puesta
    let side: HashSet<u32> = plan.side_links.iter().map(|l| l.piece).collect();
    let (mut first, last): (Vec<u32>, Vec<u32>) = order.into_iter().partition(|id| !side.contains(id));
    first.extend(last);
    first
}

// ═══════════════════════════════════════════════════════════════════════════
// FORMA DE LAS PIEZAS
// ═══════════════════════════════════════════════════════════════════════════

pub(super) fn to_manifold(mesh: &Mesh) -> Result<Manifold> {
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
    build_shell_with(mesh, grid, interior, plan, fit, cfg, &HashMap::new(), None)
}

/// Igual que [`build_shell`], pero las piezas de `given` (número → malla en su
/// lugar del modelo, mm) usan esa malla en vez de rehacerse: son las retocadas
/// a mano. Con `only` se construyen solo esas piezas (el resto del reparto
/// cuenta igual para juntas y encajes).
#[allow(clippy::too_many_arguments)]
pub fn build_shell_with(
    mesh: &Mesh,
    grid: &BrickGrid,
    interior: &[BrickPiece],
    plan: &ShellPlan,
    fit: &BrickFit,
    cfg: &ShellConfig,
    given: &HashMap<u32, Mesh>,
    only: Option<&[u32]>,
) -> Result<(Vec<ShellPiece>, ShellReport)> {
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
    let (peg_r, peg_len) = side_peg(system);
    let hole_r = peg_r + fit.round_socket_extra() * 0.5;
    // Espiga o agujero: un cilindro acostado desde `from` hasta `to` a lo largo de `dir`, medido desde la cara
    let side_cyl = |l: &SideLink, r: Real, from: Real, to: Real| {
        let m = grid.cell_center(l.cell);
        let face = [m.x() + l.dir[0] as Real * size[0] * 0.5, m.y(), m.z() + l.dir[2] as Real * size[2] * 0.5];
        let sign = (l.dir[0] + l.dir[2]) as Real;
        let (a, b) = if sign > 0.0 { (from, to) } else { (-to, -from) };
        let rod = Manifold::cylinder(b - a, r, r, SEGMENTS);
        if l.dir[0] != 0 { rod.rotate(0.0, 90.0, 0.0).translate(Vec3::new(face[0] + a, face[1], face[2])) } else { rod.translate(Vec3::new(face[0], face[1], face[2] + a)) }
    };
    let band = cfg.band_plates.max(1) as i32;
    let reach = (0..3).map(|a| grid.size[a] as Real * size[a] + 4.0 * size[a]).fold(0.0, Real::max);
    let mut slabs: HashMap<i32, Manifold> = HashMap::new();
    let stud_r = fit.stud_diameter(system) * 0.5;
    let socket_r = (system.stud_diameter + fit.round_socket_extra()) * 0.5;
    let crumb = 0.02 * size[0] * size[1] * size[2];

    let mut out = Vec::with_capacity(plan.pieces.len());
    let mut report = ShellReport { studs: plan.links.len(), loose: plan.loose.clone(), blocked: plan.blocked.clone(), ..Default::default() };
    for piece in &plan.pieces {
        if only.is_some_and(|o| !o.contains(&piece.id)) {
            continue;
        }
        if let Some(m) = given.get(&piece.id) {
            report.volume += m.volume().abs();
            out.push(ShellPiece { id: piece.id, cells: piece.cells.clone(), mesh: m.clone(), color: None, locked: true });
            continue;
        }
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
        for l in plan.side_links.iter().filter(|l| l.piece == piece.id) {
            shape = shape.union(&side_cyl(l, peg_r, -(cfg.joint_gap + 0.25 * size[0]), peg_len));
            report.side_pegs += 1;
        }
        for l in plan.side_links.iter().filter(|l| l.into == piece.id) {
            shape = shape.difference(&side_cyl(l, hole_r, -WELD, peg_len + 0.2 * system.factor()));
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
        out.push(ShellPiece { id: piece.id, cells: piece.cells.clone(), mesh, color: None, locked: piece.locked });
    }
    report.pieces = out.len();
    Ok((out, report))
}

// ═══════════════════════════════════════════════════════════════════════════
// PIEZAS RETOCADAS
// ═══════════════════════════════════════════════════════════════════════════

/// Cómo calza una pieza retocada a mano con lo que tiene alrededor
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RetouchCheck {
    /// Vecinas que pisa y cuánto (mm³)
    pub overlaps: Vec<(u32, Real)>,
    /// Celdas donde tenía que llevar botón (la celda de arriba, donde entra) y ya no lo tiene entero
    pub missing_studs: Vec<CellPos>,
    /// Celdas donde tenía que dejar lugar al botón de la pieza de abajo y quedó tapado
    pub blocked_sockets: Vec<CellPos>,
}

impl RetouchCheck {
    /// Calza: no pisa a nadie y conserva sus botones y huecos
    pub fn is_ok(&self) -> bool {
        self.overlaps.is_empty() && self.missing_studs.is_empty() && self.blocked_sockets.is_empty()
    }
}

/// Revisa una pieza retocada a mano (`mesh`, en su lugar del modelo, mm): que no
/// pise a sus vecinas (`neighbors`: número y malla en su lugar) y que conserve
/// los botones (`studs`: celda de arriba donde entra cada uno) y los huecos
/// (`sockets`: celda propia donde entra el botón de abajo) que necesitan las
/// piezas de al lado. Solo informa; no corrige nada.
pub fn check_retouched(grid: &BrickGrid, mesh: &Mesh, neighbors: &[(u32, Mesh)], studs: &[CellPos], sockets: &[CellPos], fit: &BrickFit) -> Result<RetouchCheck> {
    let s = &grid.system;
    let piece = to_manifold(mesh)?;
    let mut out = RetouchCheck::default();
    // Lo que se tolera por diferencias de teselado entre la pieza y sus vecinas
    let tol = 0.05 * s.factor().powi(3);
    for (id, m) in neighbors {
        let Ok(other) = to_manifold(m) else { continue };
        let v = piece.intersection(&other).volume().abs();
        if v > tol {
            out.overlaps.push((*id, v));
        }
    }
    // Un cilindro algo más chico que el botón, sin las puntas: lo que el botón llena sí o sí
    let probe = |c: CellPos, r: Real| {
        let p = grid.cell_center(c);
        let y = grid.cell_min(c).y();
        cyl_y(p.x(), p.z(), r, y + 0.15 * s.stud_height, y + 0.85 * s.stud_height)
    };
    for &c in studs {
        let core = probe(c, 0.8 * fit.stud_diameter(s) * 0.5);
        let full = core.volume().abs();
        if piece.intersection(&core).volume().abs() < 0.8 * full {
            out.missing_studs.push(c);
        }
    }
    for &c in sockets {
        let core = probe(c, 0.8 * s.stud_diameter * 0.5);
        let full = core.volume().abs();
        if piece.intersection(&core).volume().abs() > 0.1 * full {
            out.blocked_sockets.push(c);
        }
    }
    out.overlaps.sort_by_key(|o| o.0);
    Ok(out)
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
    fn loose_bump_gets_a_side_peg() {
        // Una columna de cáscara con un bulto al lado que no tiene nada arriba ni abajo
        // (la columna apoya en un ladrillo del interior)
        let mut grid = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [3, 6, 1]);
        grid.set([0, 2, 0], CellState::Inside);
        for c in [[0, 3, 0], [0, 4, 0], [0, 5, 0], [1, 4, 0]] {
            grid.set(c, CellState::Border);
        }
        let interior = plates(&grid);
        let cfg = ShellConfig { first_id: 10, ..Default::default() };
        // otro color: el bulto no se junta con la columna
        let plan = group(&grid, &interior, &cfg, &[], &|_| true, &|_| false, &|c| c[0], &|_| 0, &|_, _| true).unwrap();
        assert_eq!(plan.pieces.len(), 2);
        assert_eq!(plan.side_links.len(), 1);
        let l = plan.side_links[0];
        assert_eq!((l.cell, l.dir), ([1, 4, 0], [-1, 0, 0]));
        assert!(plan.loose.is_empty());
        assert_eq!(assembly_order(&interior, &plan).last(), Some(&l.piece));
        // sin lugar para la espiga, queda suelta
        let plan = group(&grid, &interior, &cfg, &[], &|_| true, &|_| false, &|c| c[0], &|_| 0, &|_, _| false).unwrap();
        assert!(plan.side_links.is_empty() && plan.loose.len() == 1);
    }

    #[test]
    fn side_peg_is_built() {
        // Un bloque con una aleta fina de otro color saliendo de un costado
        let body = boxed([0.0, 0.0, 0.0], [44.0, 28.8, 48.0]).union(&boxed([43.0, 9.6, 12.0], [60.0, 12.8, 36.0]));
        let mesh = from_manifold(&body);
        let (grid, interior, cfg) = ready(&mesh);
        let colors: HashMap<CellPos, usize> = grid.cells_in(CellState::Border).map(|c| (c, (c[0] >= 6) as usize)).collect();
        let plan = plan_shell_colored(&mesh, &grid, &interior, &cfg, &colors).unwrap();
        assert!(!plan.side_links.is_empty(), "sueltas {:?}", plan.loose);
        let (pieces, report) = build_shell(&mesh, &grid, &interior, &plan, &BrickFit::fdm(), &cfg).unwrap();
        assert_eq!(report.side_pegs, plan.side_links.len());
        let l = plan.side_links[0];
        let find = |id: u32| to_manifold(&pieces.iter().find(|p| p.id == id).unwrap().mesh).unwrap();
        assert!(find(l.piece).intersection(&find(l.into)).volume().abs() < 1e-3);
    }

    #[test]
    fn edges_split_the_regions() {
        // Cubo corrido medio botón: la superficie pasa por dentro de las celdas
        let mesh = cuboid([4.0, 0.0, 4.0], [40.0, 30.4, 40.0]);
        let mut grid = voxelize(&mesh, &GridConfig::default()).unwrap();
        prepare_grid(&mesh, &mut grid, &ShellConfig::default()).unwrap();
        let regions = edge_regions(&Solid::new(&mesh, 8.0).unwrap(), &grid);
        assert_eq!(regions.len(), grid.count(CellState::Border));
        // el medio de dos caras vecinas cae en zonas distintas
        let (side_x, side_z) = (regions[&[0, 4, 3]], regions[&[3, 4, 0]]);
        assert_ne!(side_x, side_z);
        assert_eq!(regions[&[0, 5, 2]], side_x);
        let kinds: HashSet<i32> = regions.values().copied().collect();
        assert!((4..=6).contains(&kinds.len()), "zonas: {}", kinds.len());
        // una esfera lisa no se llena de zonas
        let ball = sphere([0.0, 40.0, 0.0], 40.0);
        let mut g = voxelize(&ball, &GridConfig::default()).unwrap();
        prepare_grid(&ball, &mut g, &ShellConfig::default()).unwrap();
        let kinds: HashSet<i32> = edge_regions(&Solid::new(&ball, 8.0).unwrap(), &g).values().copied().collect();
        assert!(kinds.len() <= 12, "zonas en la esfera: {}", kinds.len());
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
        let plan = group(&grid, &interior, &cfg, &[], &|_| true, &|_| false, &|_| 0, &|_| 0, &|_, _| true).unwrap();
        assert!(plan.splits >= 1);
        assert!(plan.blocked.is_empty());
        assert!(plan.pieces.len() >= 3);
        let order = assembly_order(&interior, &plan);
        assert_eq!(order.len(), 1 + plan.pieces.len());
    }

    /// La pieza más grande que entra bajando y lleva botones (`studs`) o huecos
    fn pick(plan: &ShellPlan, studs: bool) -> u32 {
        plan.pieces
            .iter()
            .filter(|p| !plan.blocked.contains(&p.id) && plan.links.iter().any(|l| if studs { l.lower == p.id } else { l.upper == p.id }))
            .max_by_key(|p| (p.cells.len(), std::cmp::Reverse(p.id)))
            .map(|p| p.id)
            .expect("una pieza con encajes")
    }

    #[test]
    fn locked_piece_survives_a_new_plan() {
        let mesh = sphere([0.0, 20.0, 0.0], 20.0);
        let (grid, interior, cfg) = ready(&mesh);
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        let id = pick(&plan, true);
        let lk = LockedShell::from_plan(&plan, id).unwrap();
        assert!(!lk.studs.is_empty());
        // Otro tamaño de pieza: el resto se reparte distinto, la fijada queda igual
        let other = ShellConfig { max_studs: 3, band_plates: 2, ..cfg };
        let again = plan_shell_locked(&mesh, &grid, &interior, &other, &HashMap::new(), std::slice::from_ref(&lk)).unwrap();
        assert!(again.stale.is_empty());
        let kept = again.pieces.iter().find(|p| p.id == id).expect("la fijada sigue");
        assert!(kept.locked && kept.cells == lk.cells && kept.slivers == lk.slivers);
        assert_eq!(again.pieces.iter().filter(|p| p.id == id).count(), 1);
        assert_eq!(again.pieces.iter().filter(|p| p.locked).count(), 1);
        // Toda celda de borde en una sola pieza y sin números repetidos
        let mut seen = HashSet::new();
        for p in &again.pieces {
            for c in &p.cells {
                assert!(seen.insert(*c), "celda repetida {c:?}");
            }
        }
        assert_eq!(seen.len(), grid.count(CellState::Border));
        let ids: HashSet<u32> = again.pieces.iter().map(|p| p.id).chain(interior.iter().map(|p| p.id)).collect();
        assert_eq!(ids.len(), again.pieces.len() + interior.len());
        // Sus encajes son los que tenía
        for l in again.links.iter().filter(|l| l.lower == id) {
            assert!(lk.studs.contains(&l.cell));
        }
        for l in again.links.iter().filter(|l| l.upper == id) {
            assert!(lk.sockets.contains(&l.cell));
        }
        let order = assembly_order(&interior, &again);
        assert_eq!(order.len(), interior.len() + again.pieces.len());
    }

    #[test]
    fn locked_piece_off_the_grid_is_reported() {
        let mesh = sphere([0.0, 20.0, 0.0], 20.0);
        let (grid, interior, cfg) = ready(&mesh);
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        let mut lk = LockedShell::from_plan(&plan, pick(&plan, false)).unwrap();
        lk.id = 9000;
        // Una celda que es del interior: ya no es de borde
        lk.cells.push(interior[0].cell);
        let again = plan_shell_locked(&mesh, &grid, &interior, &cfg, &HashMap::new(), &[lk]).unwrap();
        assert_eq!(again.stale, vec![9000]);
        assert!(again.pieces.iter().all(|p| p.id != 9000 && !p.locked));
        assert_eq!(again.pieces.iter().map(|p| p.cells.len()).sum::<usize>(), grid.count(CellState::Border));
    }

    #[test]
    fn retouched_mesh_is_used_and_checked() {
        let mesh = cuboid([0.0, 0.0, 0.0], [48.0, 19.2, 48.0]);
        let (grid, interior, cfg) = ready(&mesh);
        let plan = plan_shell(&mesh, &grid, &interior, &cfg).unwrap();
        let fit = BrickFit::fdm();
        let (pieces, _) = build_shell(&mesh, &grid, &interior, &plan, &fit, &cfg).unwrap();
        for studs in [true, false] {
            let id = pick(&plan, studs);
            let mine = pieces.iter().find(|p| p.id == id).unwrap().mesh.clone();
            // Solo esa pieza, con una malla dada: sale tal cual y fijada
            let given: HashMap<u32, Mesh> = [(id, mine.clone())].into();
            let (one, report) = build_shell_with(&mesh, &grid, &interior, &plan, &fit, &cfg, &given, Some(&[id])).unwrap();
            assert_eq!(one.len(), 1);
            assert!(one[0].locked && one[0].id == id);
            assert!((report.volume - mine.volume()).abs() < 1e-6);
            // Vecinas: las piezas de la cáscara que tocan sus celdas
            let cells: HashSet<CellPos> = plan.pieces.iter().find(|p| p.id == id).unwrap().cells.iter().copied().collect();
            let near: Vec<(u32, Mesh)> = pieces
                .iter()
                .filter(|p| p.id != id && p.cells.iter().any(|c| AROUND.iter().any(|&d| cells.contains(&add(*c, d)))))
                .map(|p| (p.id, p.mesh.clone()))
                .collect();
            assert!(!near.is_empty());
            let lk = LockedShell::from_plan(&plan, id).unwrap();
            let ok = check_retouched(&grid, &mine, &near, &lk.studs, &lk.sockets, &fit).unwrap();
            assert!(ok.is_ok(), "{ok:?}");
            let piece = to_manifold(&mine).unwrap();
            let bb = piece.bounding_box();
            let (lo, hi) = ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z]);
            if studs {
                // Se le recortan los botones
                let top = lk.studs.iter().map(|c| grid.cell_min(*c).y()).fold(Real::MAX, Real::min);
                let cut = from_manifold(&piece.intersection(&boxed([lo[0] - 1.0, lo[1] - 1.0, lo[2] - 1.0], [hi[0] + 1.0, top, hi[2] + 1.0])));
                let bald = check_retouched(&grid, &cut, &near, &lk.studs, &lk.sockets, &fit).unwrap();
                assert_eq!(bald.missing_studs.len(), lk.studs.len());
            } else {
                // Le crece un bloque que se mete en las vecinas y tapa sus huecos
                let grown = from_manifold(&piece.union(&boxed([lo[0] - 8.0, lo[1], lo[2] - 8.0], [hi[0] + 8.0, hi[1], hi[2] + 8.0])));
                let bad = check_retouched(&grid, &grown, &near, &lk.studs, &lk.sockets, &fit).unwrap();
                assert!(!bad.overlaps.is_empty() && bad.blocked_sockets.len() == lk.sockets.len(), "{bad:?}");
            }
        }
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
