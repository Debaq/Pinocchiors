//! Interior de ladrillos estándar, trabado (fase L4)
//!
//! Las celdas [`CellState::Inside`] de una rejilla se llenan con bloques estándar
//! (placas y ladrillos de la lista permitida) de modo que el conjunto quede unido:
//! que no se desarme y que no tenga costuras largas.
//!
//! # Método
//!
//! 1. **Cursos**: el alto se reparte en cursos de [`PLATES_PER_BRICK`] placas desde la
//!    capa más baja a llenar. Un ladrillo (3 placas) solo empieza al comienzo de un
//!    curso; lo que no alcanza (escalones de una placa, techos) se llena con placas.
//!    Así las piezas de una misma capa empiezan a la misma altura y se pueden juntar.
//! 2. **Llenado goloso** de abajo hacia arriba: en cada capa se recorren las celdas
//!    libres en un orden (que cambia de sentido cada dos cursos) y en la primera libre
//!    se pone la pieza de mejor puntaje con esa esquina: volumen, menos juntas
//!    alineadas con las de abajo (más castigo si forman costura), más juntas de abajo
//!    cruzadas, más piezas de abajo agarradas, dirección dominante que se alterna capa
//!    a capa (X / Z), castigo a torres (misma huella justo encima de otra) y a piezas
//!    que no tocarían a nadie ni arriba ni abajo.
//! 3. **Fusión**: dos piezas vecinas de igual altura que juntas forman una pieza
//!    permitida se unen (menos piezas; nunca agrega juntas ni separa nada).
//! 4. **Reparación local**: con el grafo de uniones se buscan defectos (grupos sueltos,
//!    agarres débiles, costuras); alrededor de cada uno se deshacen las piezas de una
//!    ventana y se rehace con otro sentido, otra dirección y algo de azar (con semilla);
//!    se acepta solo si baja el costo global (grupos sueltos ≫ agarres débiles ≫
//!    costuras ≫ piezas). Hay un tope de intentos ([`LayoutConfig::max_repairs`]).
//!
//! # Definiciones
//!
//! - **Unión**: la pieza de arriba apoya justo sobre la de abajo y sus huellas
//!   comparten al menos un botón. Piezas lado a lado no se unen.
//! - **Junta**: dos celdas vecinas en X o Z, en la misma capa, ocupadas por piezas
//!   distintas. **Costura**: una misma junta (un borde de celda de un botón de largo)
//!   que sigue sin cortarse por [`SEAM_MIN_PLATES`] capas seguidas o más (dos alturas
//!   de ladrillo). Se cuenta una por cada tramo vertical máximo de cada borde.
//! - **Agarre débil**: en el grafo de uniones, una unión que es puente (si se quita, el
//!   grupo se parte), con [`WEAK_MAX_STUDS`] botones o menos, cuyo lado colgante pesa
//!   más de [`WEAK_CELLS_PER_STUD`] celdas por botón de la unión. El lado colgante es
//!   el que no tiene ninguna pieza apoyada en la capa más baja de su grupo. Se informa
//!   la pieza de ese lado que toca la unión.
//! - **Vigas** (modo hueco): cada [`HollowLayout::beam_every`] cursos, durante
//!   [`HollowLayout::beam_plates`] capas, se conservan llenas las filas y columnas de
//!   la rejilla de columnas, de pared a pared, para amarrarlas entre sí y con la pared.
//! - **Refuerzos**: por cada agarre débil se propone qué hacer ([`Reinforcement`]):
//!   rellenar celdas vaciadas junto a la unión, engrosar el modelo o pegar la unión.
//!   Con [`LayoutConfig::apply_reinforcements`] se aplican los rellenos y se rehace el
//!   llenado una vez.
//! - **Islas**: regiones de celdas a llenar conectadas por caras. Dos regiones que solo
//!   se tocan a través de celdas de borde son islas distintas: es válido (la cáscara
//!   las une). Los grupos sueltos se cuentan dentro de cada isla.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use pinocchio_math::Real;
use serde::{Deserialize, Serialize};

use super::system::PLATES_PER_BRICK;
use super::types::{BrickGrid, BrickKind, BrickPiece, BrickShape, CellPos, CellState};
use crate::error::{Print3dError, Result};

/// Capas seguidas con la misma junta desde las que se cuenta una costura
pub const SEAM_MIN_PLATES: u32 = 2 * PLATES_PER_BRICK;
/// Botones o menos de una unión puente para que pueda ser agarre débil
pub const WEAK_MAX_STUDS: u32 = 2;
/// Celdas que puede sostener cada botón de una unión puente antes de ser agarre débil
pub const WEAK_CELLS_PER_STUD: usize = 24;

const NONE: u32 = u32::MAX;
const COURSE: i32 = PLATES_PER_BRICK as i32;
const SEAM: i32 = SEAM_MIN_PLATES as i32;

// Pesos del puntaje de una pieza (por placa de alto donde se indica)
/// Junta alineada con la de abajo o arriba (por borde y por placa)
const W_ALIGN: f64 = 3.0;
/// Extra si esa junta ya forma costura (por borde y por placa)
const W_SEAM: f64 = 6.0;
/// Junta de abajo o arriba que la pieza cruza (por borde)
const W_CROSS: f64 = 0.75;
/// Cada pieza más que agarra abajo o arriba
const W_SUP: f64 = 2.0;
/// Torre: misma huella justo encima de otra pieza (por placa)
const W_TOWER: f64 = 4.0;
/// Pieza larga en la dirección de la capa (por placa)
const W_DIR: f64 = 1.0;
/// Pieza que no tocaría a nadie ni arriba ni abajo (fijo + por celda)
const W_FLOAT: f64 = 5.0;
const W_FLOAT_CELL: f64 = 0.9;
/// Azar del primer llenado (solo desempata)
const JITTER_FIRST: f64 = 0.01;
/// Azar de los rehechos
const JITTER_REPAIR: f64 = 0.6;
/// Rehechos que se prueban por defecto, de la ventana más chica a la más grande:
/// `(radio en X-Z, cursos arriba y abajo, cambiar dirección, solo placas, puente primero)`.
/// Los de solo placas se usan solo para unir grupos sueltos (cambian muchas piezas);
/// el puente, solo cuando el defecto es un contacto entre dos grupos.
const VARIANTS: [(i32, i32, bool, bool, bool); 6] = [
    (2, 1, false, false, false),
    (3, 1, true, false, true),
    (4, 2, false, true, false),
    (4, 2, true, true, true),
    (6, 2, false, false, true),
    (6, 3, true, true, false),
];

// ═══════════════════════════════════════════════════════════════════════════
// CONFIGURACIÓN E INFORME
// ═══════════════════════════════════════════════════════════════════════════

/// Interior hueco: pared, piso, techo, columnas y vigas
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HollowLayout {
    /// Grosor de la pared en botones, medido en horizontal desde el límite de la región
    pub wall_studs: u32,
    /// Grosor del piso y del techo en placas. Con 6 (dos cursos de ladrillos que se
    /// cruzan) quedan trabados con ladrillos; con 3 hacen falta placas
    pub floor_plates: u32,
    /// Una columna cada tantos botones en X y Z (0 = sin columnas). Las columnas
    /// son de 2 × 2 botones (1 × 1 si el paso es menor que 4) y van de piso a techo
    pub column_every: u32,
    /// Un nivel de vigas cada tantos cursos de [`PLATES_PER_BRICK`] placas (0 = sin
    /// vigas; también sin vigas si no hay columnas). Las vigas siguen las filas y
    /// columnas de la rejilla de columnas, de pared a pared
    #[serde(default = "default_beam_every")]
    pub beam_every: u32,
    /// Alto de cada viga en placas (0 = sin vigas)
    #[serde(default = "default_beam_plates")]
    pub beam_plates: u32,
}

fn default_beam_every() -> u32 {
    4
}

fn default_beam_plates() -> u32 {
    3
}

impl Default for HollowLayout {
    fn default() -> Self {
        Self { wall_studs: 2, floor_plates: 6, column_every: 8, beam_every: default_beam_every(), beam_plates: default_beam_plates() }
    }
}

/// Cómo se arma el interior
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutConfig {
    /// Piezas que se pueden usar. Solo cuentan las de tipo [`BrickKind::Block`] de 1 a
    /// 3 placas de alto (las más altas se ignoran); la placa 1 × 1 se suma siempre
    pub allowed: Vec<BrickShape>,
    /// Interior hueco (`None` = macizo)
    pub hollow: Option<HollowLayout>,
    /// Piezas fijadas a mano (`locked = true`): se respetan tal cual
    pub locked: Vec<BrickPiece>,
    /// Los ids nuevos empiezan aquí (las fijadas conservan el suyo y no se repiten)
    pub first_id: u32,
    /// Números que no se usan para piezas nuevas (los de las piezas fijadas de la cáscara)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reserved: Vec<u32>,
    /// Semilla del azar de los desempates y rehechos
    pub seed: u64,
    /// Tope de intentos de reparación
    pub max_repairs: usize,
    /// Aplicar los refuerzos [`ReinforcementKind::FillHollow`]: sus celdas se suman a
    /// lo que se llena y el llenado se rehace una vez (solo se acepta si no empeora)
    #[serde(default)]
    pub apply_reinforcements: bool,
    /// Zonas (p. ej. colores a la vista): una pieza nunca junta celdas de dos zonas
    /// distintas. Las celdas que no están aquí no restringen. No se guarda: se calcula
    #[serde(skip)]
    pub zones: HashMap<CellPos, u16>,
    /// Primero ladrillos de alto completo: una placa solo va donde no cabe un ladrillo o al reparar
    #[serde(skip)]
    pub tall_first: bool,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self { allowed: default_allowed_shapes(), hollow: None, locked: Vec::new(), first_id: 1, reserved: Vec::new(), seed: 0, max_repairs: 300, apply_reinforcements: false, tall_first: false, zones: HashMap::new() }
    }
}

/// Lista permitida por defecto: ladrillos y placas 1×1, 1×2, 1×3, 1×4, 1×6, 1×8,
/// 2×2, 2×3, 2×4, 2×6 y 2×8
pub fn default_allowed_shapes() -> Vec<BrickShape> {
    const SIZES: [[u32; 2]; 11] = [[1, 1], [1, 2], [1, 3], [1, 4], [1, 6], [1, 8], [2, 2], [2, 3], [2, 4], [2, 6], [2, 8]];
    SIZES.iter().flat_map(|&[a, b]| [BrickShape::block(a, b, 1), BrickShape::block(a, b, PLATES_PER_BRICK)]).collect()
}

/// Qué se propone para un agarre débil
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReinforcementKind {
    /// Rellenar celdas que el modo hueco dejó vacías junto a la unión
    FillHollow,
    /// El modelo es fino ahí: convendría engrosarlo (se marcan las celdas de borde vecinas)
    ThinModel,
    /// No hay forma con piezas: pegar esa unión
    Glue,
}

/// Propuesta de refuerzo para un agarre débil
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reinforcement {
    /// Pieza con agarre débil (una de [`LayoutReport::weak`])
    pub piece: u32,
    /// Qué hacer
    pub kind: ReinforcementKind,
    /// Celdas (de la rejilla) donde va el refuerzo; para `Glue`, las celdas de la unión
    pub cells: Vec<CellPos>,
    /// Botones de agarre que suma (0 para `Glue`)
    pub studs: u32,
}

/// Resultado del armado del interior
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LayoutReport {
    /// Piezas en total (con las fijadas)
    pub pieces: usize,
    /// Regiones a llenar separadas (válido: la cáscara las une)
    pub islands: usize,
    /// Grupos sueltos de más dentro de una misma región (0 = bien trabado)
    pub loose_groups: usize,
    /// Costuras largas que quedaron (ver la definición en el módulo)
    pub seams: usize,
    /// Ids de las piezas con agarre débil
    pub weak: Vec<u32>,
    /// Una propuesta por cada agarre débil, en el mismo orden que `weak`
    #[serde(default)]
    pub reinforcements: Vec<Reinforcement>,
    /// Niveles de vigas que quedaron en el modo hueco
    #[serde(default)]
    pub beams: usize,
    /// Celdas de dentro que quedaron vacías por el modo hueco
    pub hollowed_cells: usize,
    /// Centro de peso (mm): cada celda pesa igual; cuentan las celdas de las piezas
    /// y las de borde (las llenará la cáscara)
    pub center_of_mass: [Real; 3],
    /// Si el centro de peso cae sobre el polígono de apoyo (casco convexo de la capa
    /// más baja ocupada, piezas y borde)
    pub stable: bool,
    /// Piezas de cada forma (2×4 y 4×2 cuentan igual: `studs` va de menor a mayor)
    pub counts: Vec<(BrickShape, usize)>,
}

// ═══════════════════════════════════════════════════════════════════════════
// ESTADO DE TRABAJO
// ═══════════════════════════════════════════════════════════════════════════

/// Pieza en coordenadas de la caja de trabajo
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    /// Esquina mínima
    p: [i32; 3],
    /// Botones en X y Z
    f: [i32; 2],
    /// Alto en placas
    h: i32,
    /// Lugar en `cfg.locked` si es fijada
    locked: Option<usize>,
}

impl Piece {
    fn top(&self) -> i32 {
        self.p[1] + self.h
    }

    fn volume(&self) -> usize {
        (self.f[0] * self.f[1] * self.h) as usize
    }

    fn cells(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        let [x0, y0, z0] = self.p;
        let [fx, fz] = self.f;
        (y0..y0 + self.h).flat_map(move |y| (z0..z0 + fz).flat_map(move |z| (x0..x0 + fx).map(move |x| [x, y, z])))
    }
}

/// Sentido del recorrido y dirección dominante de un llenado
#[derive(Debug, Clone, Copy)]
struct Variant {
    sx: i32,
    sz: i32,
    flip: bool,
    plates_only: bool,
    jitter: f64,
}

/// Azar simple con semilla (splitmix64)
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed ^ 0x5DEE_CE66_D1CE_4E5B)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn sign(&mut self) -> i32 {
        if self.next() & 1 == 0 { 1 } else { -1 }
    }
}

/// Lo que se mide del conjunto para decidir si un rehecho mejora
struct Analysis {
    comps: usize,
    regions: usize,
    /// Piezas (lugar) con agarre débil
    weak: Vec<u32>,
    /// La pieza del otro lado de la unión débil, en el mismo orden que `weak`
    weak_par: Vec<u32>,
    /// Centro de cada costura
    seams: Vec<[i32; 3]>,
    /// Grupo de cada pieza (lugar)
    comp: Vec<u32>,
    /// Celdas de cada grupo
    comp_cells: Vec<usize>,
    pieces: usize,
}

impl Analysis {
    fn loose(&self) -> usize {
        self.comps.saturating_sub(self.regions)
    }

    fn key(&self) -> (usize, usize, usize, usize) {
        (self.loose(), self.weak.len(), self.seams.len(), self.pieces)
    }
}

/// Caja de trabajo (la de las celdas de dentro) con las piezas puestas
struct Ctx {
    /// Tamaño de la caja
    n: [i32; 3],
    /// Celda a llenar (o de una fijada)
    fill: Vec<bool>,
    /// Pieza (lugar) que ocupa cada celda
    owner: Vec<u32>,
    pieces: Vec<Option<Piece>>,
    free: Vec<u32>,
    live: usize,
    /// Capa donde empiezan los cursos
    y0: i32,
    /// Piezas candidatas `[fx, fz, h]`, de mayor a menor volumen
    cands: Vec<[i32; 3]>,
    /// Formas permitidas `[fx, fz, h]` en los dos giros (para fusionar)
    allowed: HashSet<[i32; 3]>,
    regions: usize,
    /// Zona de cada celda (0 = sin restricción); vacío si no hay zonas
    zone: Vec<u16>,
    tall_first: bool,
}

impl Ctx {
    fn at(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let [nx, ny, nz] = self.n;
        (x >= 0 && y >= 0 && z >= 0 && x < nx && y < ny && z < nz).then(|| (x + nx * (z + nz * y)) as usize)
    }

    fn pos(&self, i: usize) -> [i32; 3] {
        let i = i as i32;
        let [nx, _, nz] = self.n;
        [i % nx, i / (nx * nz), i / nx % nz]
    }

    fn own(&self, x: i32, y: i32, z: i32) -> u32 {
        self.at(x, y, z).map_or(NONE, |i| self.owner[i])
    }

    fn is_fill(&self, x: i32, y: i32, z: i32) -> bool {
        self.at(x, y, z).is_some_and(|i| self.fill[i])
    }

    /// Si hay junta entre dos columnas vecinas en la capa `y`
    fn joint(&self, a: [i32; 2], b: [i32; 2], y: i32) -> bool {
        let (p, q) = (self.own(a[0], y, a[1]), self.own(b[0], y, b[1]));
        p != NONE && q != NONE && p != q
    }

    fn add(&mut self, pc: Piece) -> u32 {
        let s = match self.free.pop() {
            Some(s) => {
                self.pieces[s as usize] = Some(pc);
                s
            }
            None => {
                self.pieces.push(Some(pc));
                (self.pieces.len() - 1) as u32
            }
        };
        for [x, y, z] in pc.cells() {
            let i = self.at(x, y, z).expect("pieza dentro de la caja");
            debug_assert_eq!(self.owner[i], NONE);
            self.owner[i] = s;
        }
        self.live += 1;
        s
    }

    /// Vuelve a poner una pieza en el lugar que tenía (para deshacer un rehecho)
    fn restore(&mut self, s: u32, pc: Piece) {
        let k = self.free.iter().rposition(|&f| f == s).expect("lugar libre");
        self.free.remove(k);
        self.pieces[s as usize] = Some(pc);
        for [x, y, z] in pc.cells() {
            let i = self.at(x, y, z).expect("pieza dentro de la caja");
            self.owner[i] = s;
        }
        self.live += 1;
    }

    fn remove(&mut self, s: u32) -> Piece {
        let pc = self.pieces[s as usize].take().expect("pieza viva");
        for [x, y, z] in pc.cells() {
            let i = self.at(x, y, z).expect("pieza dentro de la caja");
            self.owner[i] = NONE;
        }
        self.free.push(s);
        self.live -= 1;
        pc
    }

    /// Alto máximo de una pieza que empieza en la capa `y` (hasta el fin del curso)
    fn hmax(&self, y: i32) -> i32 {
        COURSE - (y - self.y0).rem_euclid(COURSE)
    }

    /// Dirección dominante (`true` = X) y sentido del recorrido de una capa
    fn layer_dir(&self, y: i32, var: Variant) -> (bool, i32, i32) {
        let l = y - self.y0;
        let c = l.div_euclid(COURSE);
        let px = (l.rem_euclid(2) == 0) != var.flip;
        let sx = if c.div_euclid(2).rem_euclid(2) == 0 { var.sx } else { -var.sx };
        let sz = if (c + 1).div_euclid(2).rem_euclid(2) == 0 { var.sz } else { -var.sz };
        (px, sx, sz)
    }

    fn free_box(&self, mx: i32, y: i32, mz: i32, fx: i32, fz: i32, h: i32) -> bool {
        for yy in y..y + h {
            for z in mz..mz + fz {
                for x in mx..mx + fx {
                    match self.at(x, yy, z) {
                        Some(i) if self.fill[i] && self.owner[i] == NONE => {}
                        _ => return false,
                    }
                }
            }
        }
        self.one_zone([mx, y, mz], [fx, fz], h)
    }

    /// La caja no junta celdas de dos zonas distintas
    fn one_zone(&self, p: [i32; 3], f: [i32; 2], h: i32) -> bool {
        if self.zone.is_empty() {
            return true;
        }
        let mut seen = 0u16;
        for yy in p[1]..p[1] + h {
            for z in p[2]..p[2] + f[1] {
                for x in p[0]..p[0] + f[0] {
                    let zn = self.at(x, yy, z).map_or(0, |i| self.zone[i]);
                    if zn != 0 {
                        if seen != 0 && seen != zn {
                            return false;
                        }
                        seen = zn;
                    }
                }
            }
        }
        true
    }

    /// Capas seguidas con junta entre `a` y `b`, desde `y` en el sentido `dy` (con tope)
    fn joint_run(&self, a: [i32; 2], b: [i32; 2], mut y: i32, dy: i32) -> i32 {
        let mut k = 0;
        while k < SEAM && y >= 0 && y < self.n[1] && self.joint(a, b, y) {
            k += 1;
            y += dy;
        }
        k
    }

    /// Puntaje de poner `pc` (mayor es mejor)
    fn score(&self, pc: &Piece, pref_x: bool) -> f64 {
        let [mx, y, mz] = pc.p;
        let [fx, fz] = pc.f;
        let (h, nx) = (pc.h, self.n[0] as usize);
        let hf = h as f64;
        let mut s = hf * (fx * fz) as f64;
        let mut linked = false;
        let mut tower = false;
        let mut sup: Vec<u32> = Vec::with_capacity(8);
        for (yy, below) in [(y - 1, true), (y + h, false)] {
            if yy < 0 || yy >= self.n[1] {
                continue;
            }
            sup.clear();
            let (mut occ, mut crossed, mut future) = (0, 0, 0);
            for z in mz..mz + fz {
                for x in mx..mx + fx {
                    let i = self.at(x, yy, z).expect("dentro");
                    let o = self.owner[i];
                    if o == NONE {
                        future += self.fill[i] as i32;
                        continue;
                    }
                    occ += 1;
                    if !sup.contains(&o) {
                        sup.push(o);
                    }
                    if x + 1 < mx + fx {
                        let q = self.owner[i + 1];
                        crossed += (q != NONE && q != o) as i32;
                    }
                    if z + 1 < mz + fz {
                        let q = self.owner[i + nx];
                        crossed += (q != NONE && q != o) as i32;
                    }
                }
            }
            if occ > 0 || (!below && future > 0) {
                linked = true;
            }
            s += W_CROSS * crossed as f64 + W_SUP * sup.len().saturating_sub(1) as f64;
            if sup.len() == 1 && occ == fx * fz {
                let q = self.pieces[sup[0] as usize].expect("viva");
                if q.p[0] == mx && q.p[2] == mz && q.f == pc.f {
                    tower = true;
                }
            }
        }
        // juntas del perímetro
        let (mut aligned, mut seam, mut open) = (0, 0, false);
        let mut edge = |c: [i32; 2], nb: [i32; 2]| {
            if !self.is_fill(nb[0], y, nb[1]) {
                return;
            }
            open = true;
            let rb = self.joint_run(c, nb, y - 1, -1);
            let ra = self.joint_run(c, nb, y + h, 1);
            if rb > 0 || ra > 0 {
                aligned += 1;
                if rb + ra + h >= SEAM {
                    seam += 1;
                }
            }
        };
        for z in mz..mz + fz {
            edge([mx, z], [mx - 1, z]);
            edge([mx + fx - 1, z], [mx + fx, z]);
        }
        for x in mx..mx + fx {
            edge([x, mz], [x, mz - 1]);
            edge([x, mz + fz - 1], [x, mz + fz]);
        }
        s -= hf * (W_ALIGN * aligned as f64 + W_SEAM * seam as f64);
        if tower && open {
            s -= W_TOWER * hf;
        }
        if fx != fz && (fx > fz) == pref_x {
            s += W_DIR * hf;
        }
        if !linked {
            s -= W_FLOAT + W_FLOAT_CELL * hf * (fx * fz) as f64;
        }
        s
    }

    /// Llena las celdas libres de la lista, capa por capa de abajo hacia arriba.
    /// Devuelve los lugares de las piezas nuevas.
    fn fill_cells(&mut self, cells: &[usize], var: Variant, rng: &mut Rng) -> Vec<u32> {
        let mut list: Vec<(i32, i32, i32, usize)> = cells
            .iter()
            .filter(|&&i| self.fill[i] && self.owner[i] == NONE)
            .map(|&i| {
                let [x, y, z] = self.pos(i);
                let (px, sx, sz) = self.layer_dir(y, var);
                let (k1, k2) = if px { (sz * z, sx * x) } else { (sx * x, sz * z) };
                (y, k1, k2, i)
            })
            .collect();
        list.sort_unstable();
        let mut added = Vec::new();
        for &(y, _, _, i) in &list {
            if self.owner[i] != NONE {
                continue;
            }
            let [x, _, z] = self.pos(i);
            let (px, sx, sz) = self.layer_dir(y, var);
            let hm = self.hmax(y);
            let mut best: Option<(f64, Piece)> = None;
            // con `tall_first`, al empezar un piso gana siempre un ladrillo de alto completo si cabe alguno
            let want_tall = self.tall_first && !var.plates_only && hm == COURSE;
            let mut best_tall: Option<(f64, Piece)> = None;
            for &[fx, fz, h] in &self.cands {
                if h > hm || (var.plates_only && h > 1) {
                    continue;
                }
                let mx = if sx > 0 { x } else { x - fx + 1 };
                let mz = if sz > 0 { z } else { z - fz + 1 };
                if !self.free_box(mx, y, mz, fx, fz, h) {
                    continue;
                }
                let pc = Piece { p: [mx, y, mz], f: [fx, fz], h, locked: None };
                let s = self.score(&pc, px) + var.jitter * rng.unit();
                if best.is_none_or(|(b, _)| s > b) {
                    best = Some((s, pc));
                }
                if want_tall && h == COURSE && best_tall.is_none_or(|(b, _)| s > b) {
                    best_tall = Some((s, pc));
                }
            }
            if best_tall.is_some() {
                best = best_tall;
            }
            let pc = best.map_or(Piece { p: [x, y, z], f: [1, 1], h: 1, locked: None }, |b| b.1);
            added.push(self.add(pc));
        }
        added
    }

    /// Si `f` justo encima o debajo de `(x, z)` repite la huella de otra pieza
    fn repeats_neighbor(&self, p: [i32; 3], f: [i32; 2], h: i32) -> bool {
        [p[1] - 1, p[1] + h].iter().any(|&yy| {
            let o = self.own(p[0], yy, p[2]);
            o != NONE && self.pieces[o as usize].is_some_and(|q| q.p[0] == p[0] && q.p[2] == p[2] && q.f == f)
        })
    }

    /// Junta piezas vecinas de igual altura que juntas forman una pieza permitida
    fn merge_all(&mut self) {
        loop {
            let mut changed = false;
            let mut order: Vec<(i32, i32, i32, u32)> = self
                .pieces
                .iter()
                .enumerate()
                .filter_map(|(s, p)| p.filter(|p| p.locked.is_none()).map(|p| (p.p[1], p.p[2], p.p[0], s as u32)))
                .collect();
            order.sort_unstable();
            for (_, _, _, s) in order {
                let Some(p) = self.pieces[s as usize] else { continue };
                if p.locked.is_some() {
                    continue;
                }
                for axis in 0..2 {
                    let q_slot = if axis == 0 { self.own(p.p[0] + p.f[0], p.p[1], p.p[2]) } else { self.own(p.p[0], p.p[1], p.p[2] + p.f[1]) };
                    if q_slot == NONE || q_slot == s {
                        continue;
                    }
                    let q = self.pieces[q_slot as usize].expect("viva");
                    if q.locked.is_some() || q.p[1] != p.p[1] || q.h != p.h {
                        continue;
                    }
                    let f = if axis == 0 {
                        if q.p[2] != p.p[2] || q.f[1] != p.f[1] || q.p[0] != p.p[0] + p.f[0] {
                            continue;
                        }
                        [p.f[0] + q.f[0], p.f[1]]
                    } else {
                        if q.p[0] != p.p[0] || q.f[0] != p.f[0] || q.p[2] != p.p[2] + p.f[1] {
                            continue;
                        }
                        [p.f[0], p.f[1] + q.f[1]]
                    };
                    if !self.allowed.contains(&[f[0], f[1], p.h]) || self.repeats_neighbor(p.p, f, p.h) || !self.one_zone(p.p, f, p.h) {
                        continue;
                    }
                    self.remove(q_slot);
                    self.remove(s);
                    self.add(Piece { p: p.p, f, h: p.h, locked: None });
                    changed = true;
                    break;
                }
            }
            if !changed {
                break;
            }
        }
    }

    /// Uniones de cada pieza: `(otra, botones)`
    fn adjacency(&self) -> Vec<Vec<(u32, u32)>> {
        let mut adj: Vec<Vec<(u32, u32)>> = vec![Vec::new(); self.pieces.len()];
        let mut local: Vec<(u32, u32)> = Vec::new();
        for (s, pc) in self.pieces.iter().enumerate() {
            let Some(pc) = pc else { continue };
            let t = pc.top();
            if t >= self.n[1] {
                continue;
            }
            local.clear();
            for z in pc.p[2]..pc.p[2] + pc.f[1] {
                for x in pc.p[0]..pc.p[0] + pc.f[0] {
                    let o = self.own(x, t, z);
                    if o == NONE {
                        continue;
                    }
                    match local.iter_mut().find(|e| e.0 == o) {
                        Some(e) => e.1 += 1,
                        None => local.push((o, 1)),
                    }
                }
            }
            for &(o, k) in &local {
                adj[s].push((o, k));
                adj[o as usize].push((s as u32, k));
            }
        }
        adj
    }

    /// Grafo de uniones (grupos, puentes débiles) y costuras
    fn analyze(&self) -> Analysis {
        let adj = self.adjacency();
        let np = self.pieces.len();
        let mut disc = vec![NONE; np];
        let mut low = vec![0u32; np];
        let mut mass = vec![0usize; np];
        let mut gnd = vec![0u32; np];
        let mut comp = vec![NONE; np];
        let mut comp_cells = Vec::new();
        let mut weak: Vec<(u32, u32)> = Vec::new();
        let mut t = 0u32;
        // las celdas van por capas: la primera pieza que aparece de cada grupo es la más baja
        for i in 0..self.owner.len() {
            let s0 = self.owner[i];
            if s0 == NONE || disc[s0 as usize] != NONE {
                continue;
            }
            let cid = comp_cells.len() as u32;
            comp_cells.push(0usize);
            let ground_y = self.pieces[s0 as usize].expect("viva").p[1];
            macro_rules! visit {
                ($v:expr) => {{
                    let v = $v as usize;
                    let pc = self.pieces[v].expect("viva");
                    disc[v] = t;
                    low[v] = t;
                    t += 1;
                    mass[v] = pc.volume();
                    gnd[v] = (pc.p[1] == ground_y) as u32;
                    comp[v] = cid;
                    comp_cells[cid as usize] += pc.volume();
                }};
            }
            visit!(s0);
            // (pieza, padre, siguiente unión, botones de la unión con el padre)
            let mut st: Vec<(u32, u32, usize, u32)> = vec![(s0, NONE, 0, 0)];
            while let Some(&(v, par, ei, studs)) = st.last() {
                let vu = v as usize;
                if ei < adj[vu].len() {
                    st.last_mut().expect("pila").2 += 1;
                    let (w, k) = adj[vu][ei];
                    if w == par {
                        continue;
                    }
                    if disc[w as usize] == NONE {
                        visit!(w);
                        st.push((w, v, 0, k));
                    } else {
                        low[vu] = low[vu].min(disc[w as usize]);
                    }
                } else {
                    st.pop();
                    if par != NONE {
                        let pu = par as usize;
                        low[pu] = low[pu].min(low[vu]);
                        mass[pu] += mass[vu];
                        gnd[pu] += gnd[vu];
                        if low[vu] > disc[pu] && studs <= WEAK_MAX_STUDS && gnd[vu] == 0 && mass[vu] > WEAK_CELLS_PER_STUD * studs as usize {
                            weak.push((v, par));
                        }
                    }
                }
            }
        }
        weak.sort_unstable();
        let (weak, weak_par) = weak.into_iter().unzip();
        Analysis { comps: comp_cells.len(), regions: self.regions, weak, weak_par, seams: self.seams(), comp, comp_cells, pieces: self.live }
    }

    /// Centro de cada costura larga
    fn seams(&self) -> Vec<[i32; 3]> {
        let [nx, ny, nz] = self.n;
        let mut rx = vec![0i32; (nx * nz) as usize];
        let mut rz = vec![0i32; (nx * nz) as usize];
        let mut out = Vec::new();
        for y in 0..=ny {
            for z in 0..nz {
                for x in 0..nx {
                    let e = (x + nx * z) as usize;
                    let base = (y < ny).then(|| (x + nx * (z + nz * y)) as usize);
                    let o = base.map_or(NONE, |i| self.owner[i]);
                    for (run, ok, d) in [(&mut rx, x + 1 < nx, 1usize), (&mut rz, z + 1 < nz, nx as usize)] {
                        if !ok {
                            continue;
                        }
                        let j = base.is_some_and(|i| {
                            let q = self.owner[i + d];
                            o != NONE && q != NONE && o != q
                        });
                        if j {
                            run[e] += 1;
                        } else {
                            let r = run[e];
                            if r >= SEAM {
                                out.push([x, y - r + r / 2, z]);
                            }
                            run[e] = 0;
                        }
                    }
                }
            }
        }
        out
    }

    /// El próximo defecto a reparar que no se haya probado: `(tipo, centro)`
    fn pick_defect(&self, a: &Analysis, tried: &HashSet<(u8, [i32; 3])>) -> Option<(u8, [i32; 3])> {
        if a.loose() > 0 {
            let mut contacts: Vec<(usize, u8, [i32; 3])> = Vec::new();
            for i in 0..self.owner.len() {
                let o = self.owner[i];
                if o == NONE {
                    continue;
                }
                let [x, y, z] = self.pos(i);
                for (kind, [dx, dz]) in [(0u8, [1, 0]), (3u8, [0, 1])] {
                    let q = self.own(x + dx, y, z + dz);
                    if q == NONE {
                        continue;
                    }
                    let (ca, cb) = (a.comp[o as usize], a.comp[q as usize]);
                    if ca != cb {
                        contacts.push((a.comp_cells[ca as usize].min(a.comp_cells[cb as usize]), kind, [x, y, z]));
                    }
                }
            }
            contacts.sort_unstable();
            if let Some(&(_, kind, c)) = contacts.iter().find(|(_, k, c)| !tried.contains(&(*k, *c))) {
                return Some((kind, c));
            }
        }
        for &w in &a.weak {
            let pc = self.pieces[w as usize].expect("viva");
            let c = [pc.p[0] + pc.f[0] / 2, pc.p[1], pc.p[2] + pc.f[1] / 2];
            if !tried.contains(&(1, c)) {
                return Some((1, c));
            }
        }
        a.seams.iter().find(|c| !tried.contains(&(2, **c))).map(|&c| (2, c))
    }

    /// Saca las piezas (no fijadas) que tocan una ventana alrededor de `c`
    fn clear_window(&mut self, c: [i32; 3], r: i32, ry: i32) -> Vec<(u32, Piece)> {
        let mut slots = Vec::new();
        for y in c[1] - ry..=c[1] + ry {
            for z in c[2] - r..=c[2] + r {
                for x in c[0] - r..=c[0] + r {
                    let o = self.own(x, y, z);
                    if o != NONE && self.pieces[o as usize].is_some_and(|p| p.locked.is_none()) {
                        slots.push(o);
                    }
                }
            }
        }
        slots.sort_unstable();
        slots.dedup();
        slots.into_iter().map(|s| (s, self.remove(s))).collect()
    }

    /// Pone primero una pieza que cruza el contacto entre `c` y `d` (vecinas en X o
    /// Z) y que pueda agarrarse arriba o abajo de los dos lados
    fn place_bridge(&mut self, c: [i32; 3], d: [i32; 3], plates_only: bool) -> Option<u32> {
        let y = c[1];
        let hm = self.hmax(y);
        let (lo, hi) = ([c[0].min(d[0]), c[2].min(d[2])], [c[0].max(d[0]), c[2].max(d[2])]);
        let axis = if c[0] != d[0] { 0 } else { 1 };
        let mut best: Option<((i32, i32), Piece)> = None;
        for &[fx, fz, h] in &self.cands {
            if fx * fz < 2 || h > hm || (plates_only && h > 1) {
                continue;
            }
            for mz in hi[1] - fz + 1..=lo[1] {
                for mx in hi[0] - fx + 1..=lo[0] {
                    if !self.free_box(mx, y, mz, fx, fz, h) {
                        continue;
                    }
                    // celdas que se podrán agarrar arriba o abajo, de cada lado del contacto
                    let mut side = [0, 0];
                    for z in mz..mz + fz {
                        for x in mx..mx + fx {
                            let k = (self.is_fill(x, y - 1, z) as i32) + (self.is_fill(x, y + h, z) as i32);
                            let on_c = if axis == 0 { x <= lo[0] } else { z <= lo[1] };
                            side[(!on_c) as usize] += k;
                        }
                    }
                    let key = (side[0].min(side[1]), fx * fz * h);
                    if key.0 > 0 && best.is_none_or(|(b, _)| key > b) {
                        best = Some((key, Piece { p: [mx, y, mz], f: [fx, fz], h, locked: None }));
                    }
                }
            }
        }
        best.map(|(_, pc)| self.add(pc))
    }

    /// Rehace ventanas alrededor de los defectos mientras baje el costo
    fn repair(&mut self, max: usize, rng: &mut Rng) {
        if max == 0 || !self.cands.iter().any(|c| c[0] * c[1] > 1) {
            return;
        }
        let mut best = self.analyze();
        let mut tried: HashSet<(u8, [i32; 3])> = HashSet::new();
        let mut attempts = 0;
        while attempts < max {
            let Some((kind, center)) = self.pick_defect(&best, &tried) else { break };
            tried.insert((kind, center));
            // contacto entre dos grupos: la celda vecina del otro grupo
            let other = match kind {
                0 => Some([center[0] + 1, center[1], center[2]]),
                3 => Some([center[0], center[1], center[2] + 1]),
                _ => None,
            };
            for &(r, courses, flip, plates_only, bridge) in &VARIANTS {
                if attempts >= max {
                    break;
                }
                if plates_only && other.is_none() {
                    continue;
                }
                attempts += 1;
                let removed = self.clear_window(center, r, COURSE * courses);
                if removed.is_empty() {
                    continue;
                }
                let freed: Vec<usize> = removed.iter().flat_map(|(_, p)| p.cells().map(|[x, y, z]| self.at(x, y, z).expect("dentro")).collect::<Vec<_>>()).collect();
                let var = Variant { sx: rng.sign(), sz: rng.sign(), flip, plates_only, jitter: JITTER_REPAIR };
                let mut added = Vec::new();
                if let (true, Some(d)) = (bridge, other) {
                    added.extend(self.place_bridge(center, d, plates_only));
                }
                added.extend(self.fill_cells(&freed, var, rng));
                let a = self.analyze();
                if a.key() < best.key() {
                    best = a;
                    break;
                }
                for s in added {
                    self.remove(s);
                }
                for (s, p) in removed.into_iter().rev() {
                    self.restore(s, p);
                }
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// ENTRADA
// ═══════════════════════════════════════════════════════════════════════════

/// Arma el interior de una rejilla con ladrillos estándar, trabado.
///
/// Devuelve las piezas (las fijadas tal cual y las nuevas con ids desde
/// `cfg.first_id`, ordenadas de abajo hacia arriba) y el informe.
/// Error si una forma permitida tiene medidas en cero o si una pieza fijada cae
/// fuera de las celdas de dentro o pisa a otra fijada.
pub fn layout_interior(grid: &BrickGrid, cfg: &LayoutConfig) -> Result<(Vec<BrickPiece>, LayoutReport)> {
    // piezas candidatas
    let mut allowed: HashSet<[i32; 3]> = HashSet::new();
    let mut cands: Vec<[i32; 3]> = Vec::new();
    for s in cfg.allowed.iter().filter(|s| s.kind == BrickKind::Block) {
        if s.studs[0] == 0 || s.studs[1] == 0 || s.plates == 0 {
            return Err(Print3dError::InvalidConfig(format!("la pieza permitida {} tiene medidas en cero", s.label())));
        }
        let [a, b, h] = [s.studs[0] as i32, s.studs[1] as i32, s.plates as i32];
        for c in [[a, b, h], [b, a, h]] {
            allowed.insert(c);
            if h <= COURSE && !cands.contains(&c) {
                cands.push(c);
            }
        }
    }
    allowed.insert([1, 1, 1]);
    if !cands.contains(&[1, 1, 1]) {
        cands.push([1, 1, 1]);
    }
    cands.sort_by_key(|c| (Reverse(c[0] * c[1] * c[2]), Reverse(c[2]), Reverse(c[0]), c[1]));

    // fijadas: dentro y sin pisarse
    let mut taken: HashSet<CellPos> = HashSet::new();
    for lp in &cfg.locked {
        if lp.shape.studs[0] == 0 || lp.shape.studs[1] == 0 || lp.shape.plates == 0 {
            return Err(Print3dError::InvalidConfig(format!("la pieza fijada {} tiene medidas en cero", lp.id)));
        }
        for c in lp.cells() {
            if grid.get(c) != CellState::Inside {
                return Err(Print3dError::InvalidConfig(format!("la pieza fijada {} ocupa la celda {c:?}, que no es del interior", lp.id)));
            }
            if !taken.insert(c) {
                return Err(Print3dError::InvalidConfig(format!("la pieza fijada {} pisa a otra pieza fijada en {c:?}", lp.id)));
            }
        }
    }

    // caja de trabajo
    let inside: Vec<CellPos> = grid.cells_in(CellState::Inside).collect();
    if inside.is_empty() {
        let (center_of_mass, stable) = stability(grid, &[]);
        return Ok((Vec::new(), LayoutReport { center_of_mass, stable, ..LayoutReport::default() }));
    }
    let mut lo = inside[0];
    let mut hi = inside[0];
    for c in &inside {
        for a in 0..3 {
            lo[a] = lo[a].min(c[a]);
            hi[a] = hi[a].max(c[a]);
        }
    }
    let n = [hi[0] - lo[0] + 1, hi[1] - lo[1] + 1, hi[2] - lo[2] + 1];
    let len = (n[0] * n[1] * n[2]) as usize;
    let mut is_inside = vec![false; len];
    for c in &inside {
        let (x, y, z) = (c[0] - lo[0], c[1] - lo[1], c[2] - lo[2]);
        is_inside[(x + n[0] * (z + n[2] * y)) as usize] = true;
    }

    // macizo o hueco
    let (keep, beams) = match &cfg.hollow {
        Some(hl) => {
            if hl.wall_studs == 0 || hl.floor_plates == 0 {
                return Err(Print3dError::InvalidConfig("el modo hueco necesita pared y piso de al menos 1".into()));
            }
            hollow_keep(&is_inside, n, hl)
        }
        None => (is_inside.clone(), 0),
    };

    // zonas en coordenadas de la caja
    let mut zone: Vec<u16> = Vec::new();
    if !cfg.zones.is_empty() {
        zone = vec![0; len];
        for (c, &zn) in &cfg.zones {
            let (x, y, z) = (c[0] - lo[0], c[1] - lo[1], c[2] - lo[2]);
            if x >= 0 && y >= 0 && z >= 0 && x < n[0] && y < n[1] && z < n[2] {
                zone[(x + n[0] * (z + n[2] * y)) as usize] = zn;
            }
        }
    }

    // llenado, fusión, reparación (se puede repetir con celdas extra a llenar)
    let solve = |extra: &HashSet<usize>| -> (Ctx, Analysis, usize) {
        let mut ctx = Ctx {
            n,
            fill: vec![false; len],
            owner: vec![NONE; len],
            pieces: Vec::new(),
            free: Vec::new(),
            live: 0,
            y0: 0,
            cands: cands.clone(),
            allowed: allowed.clone(),
            regions: 0,
            zone: zone.clone(),
            tall_first: cfg.tall_first,
        };
        for (k, lp) in cfg.locked.iter().enumerate() {
            let [fx, fz] = lp.footprint();
            ctx.add(Piece { p: [lp.cell[0] - lo[0], lp.cell[1] - lo[1], lp.cell[2] - lo[2]], f: [fx as i32, fz as i32], h: lp.shape.plates as i32, locked: Some(k) });
        }
        let mut hollowed = 0;
        for i in 0..len {
            ctx.fill[i] = is_inside[i] && (keep[i] || extra.contains(&i) || ctx.owner[i] != NONE);
            hollowed += (is_inside[i] && !ctx.fill[i]) as usize;
        }
        ctx.y0 = (0..len).filter(|&i| ctx.fill[i]).map(|i| ctx.pos(i)[1]).min().unwrap_or(0);
        ctx.regions = count_regions(&ctx);
        let mut rng = Rng::new(cfg.seed);
        let all: Vec<usize> = (0..len).filter(|&i| ctx.fill[i]).collect();
        ctx.fill_cells(&all, Variant { sx: 1, sz: 1, flip: false, plates_only: false, jitter: JITTER_FIRST }, &mut rng);
        ctx.merge_all();
        ctx.repair(cfg.max_repairs, &mut rng);
        ctx.merge_all();
        let a = ctx.analyze();
        (ctx, a, hollowed)
    };
    let (mut ctx, mut a, mut hollowed_cells) = solve(&HashSet::new());
    let mut proposals = propose_reinforcements(&ctx, &a, grid, lo, &is_inside);
    if cfg.apply_reinforcements {
        let extra: HashSet<usize> = proposals
            .iter()
            .filter(|r| r.1 == ReinforcementKind::FillHollow)
            .flat_map(|r| r.2.iter())
            .filter_map(|c| ctx.at(c[0] - lo[0], c[1] - lo[1], c[2] - lo[2]))
            .collect();
        if !extra.is_empty() {
            let (ctx2, a2, h2) = solve(&extra);
            if (a2.loose(), a2.weak.len()) < (a.loose(), a.weak.len()) {
                (ctx, a, hollowed_cells) = (ctx2, a2, h2);
                proposals = propose_reinforcements(&ctx, &a, grid, lo, &is_inside);
            }
        }
    }

    // piezas de salida, de abajo hacia arriba
    let mut order: Vec<(i32, i32, i32, u32)> = ctx.pieces.iter().enumerate().filter_map(|(s, p)| p.map(|p| (p.p[1], p.p[2], p.p[0], s as u32))).collect();
    order.sort_unstable();
    let locked_ids: HashSet<u32> = cfg.locked.iter().map(|p| p.id).chain(cfg.reserved.iter().copied()).collect();
    let mut next = cfg.first_id;
    let mut id_of = vec![0u32; ctx.pieces.len()];
    let mut pieces = Vec::with_capacity(order.len());
    for &(_, _, _, s) in &order {
        let pc = ctx.pieces[s as usize].expect("viva");
        let bp = match pc.locked {
            Some(k) => cfg.locked[k].clone(),
            None => {
                while locked_ids.contains(&next) {
                    next += 1;
                }
                let id = next;
                next += 1;
                BrickPiece {
                    id,
                    shape: BrickShape::block(pc.f[0] as u32, pc.f[1] as u32, pc.h as u32),
                    cell: [pc.p[0] + lo[0], pc.p[1] + lo[1], pc.p[2] + lo[2]],
                    turns: 0,
                    color: None,
                    locked: false,
                }
            }
        };
        id_of[s as usize] = bp.id;
        pieces.push(bp);
    }

    let mut counts: BTreeMap<BrickShape, usize> = BTreeMap::new();
    for p in &pieces {
        *counts.entry(normalized(p.shape)).or_default() += 1;
    }
    let (center_of_mass, stable) = stability(grid, &pieces);
    let mut weak: Vec<u32> = a.weak.iter().map(|&s| id_of[s as usize]).collect();
    weak.sort_unstable();
    let mut reinforcements: Vec<Reinforcement> =
        proposals.into_iter().map(|(slot, kind, cells, studs)| Reinforcement { piece: id_of[slot as usize], kind, cells, studs }).collect();
    reinforcements.sort_by_key(|r| r.piece);
    let report = LayoutReport {
        pieces: pieces.len(),
        islands: a.regions,
        loose_groups: a.loose(),
        seams: a.seams.len(),
        weak,
        reinforcements,
        beams,
        hollowed_cells,
        center_of_mass,
        stable,
        counts: counts.into_iter().collect(),
    };
    Ok((pieces, report))
}

/// Forma con los botones de menor a mayor (2×4 y 4×2 son la misma pieza)
fn normalized(s: BrickShape) -> BrickShape {
    BrickShape { studs: [s.studs[0].min(s.studs[1]), s.studs[0].max(s.studs[1])], ..s }
}

/// Regiones de celdas a llenar conectadas por caras
fn count_regions(ctx: &Ctx) -> usize {
    let mut seen = vec![false; ctx.fill.len()];
    let mut stack = Vec::new();
    let mut regions = 0;
    for start in 0..ctx.fill.len() {
        if !ctx.fill[start] || seen[start] {
            continue;
        }
        regions += 1;
        seen[start] = true;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let [x, y, z] = ctx.pos(i);
            for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
                if let Some(j) = ctx.at(x + d[0], y + d[1], z + d[2]) {
                    if ctx.fill[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
    }
    regions
}

/// Celdas de dentro que quedan en modo hueco (pared, piso, techo, columnas y vigas) y
/// niveles de vigas que sumaron celdas
fn hollow_keep(inside: &[bool], n: [i32; 3], hl: &HollowLayout) -> (Vec<bool>, usize) {
    let [nx, ny, nz] = n;
    let idx = |x: i32, y: i32, z: i32| (x + nx * (z + nz * y)) as usize;
    let mut keep = vec![false; inside.len()];
    // pared: distancia de tablero (8 vecinos) al borde de la región en la capa
    let w = hl.wall_studs as i32;
    let mut d = vec![0i32; (nx * nz) as usize];
    let dist = |d: &[i32], x: i32, z: i32| if x < 0 || z < 0 || x >= nx || z >= nz { 0 } else { d[(x + nx * z) as usize] };
    for y in 0..ny {
        for z in 0..nz {
            for x in 0..nx {
                let i = (x + nx * z) as usize;
                d[i] = if inside[idx(x, y, z)] {
                    1 + [[-1, 0], [-1, -1], [0, -1], [1, -1]].iter().map(|o| dist(&d, x + o[0], z + o[1])).min().unwrap_or(0)
                } else {
                    0
                };
            }
        }
        for z in (0..nz).rev() {
            for x in (0..nx).rev() {
                let i = (x + nx * z) as usize;
                if d[i] > 0 {
                    let m = [[1, 0], [1, 1], [0, 1], [-1, 1]].iter().map(|o| dist(&d, x + o[0], z + o[1])).min().unwrap_or(0);
                    d[i] = d[i].min(m + 1);
                }
            }
        }
        for z in 0..nz {
            for x in 0..nx {
                let d0 = d[(x + nx * z) as usize];
                if d0 > 0 && d0 <= w {
                    keep[idx(x, y, z)] = true;
                }
            }
        }
    }
    // piso y techo
    let f = hl.floor_plates as i32;
    for z in 0..nz {
        for x in 0..nx {
            let mut run = 0;
            for y in 0..ny {
                run = if inside[idx(x, y, z)] { run + 1 } else { 0 };
                if run > 0 && run <= f {
                    keep[idx(x, y, z)] = true;
                }
            }
            run = 0;
            for y in (0..ny).rev() {
                run = if inside[idx(x, y, z)] { run + 1 } else { 0 };
                if run > 0 && run <= f {
                    keep[idx(x, y, z)] = true;
                }
            }
        }
    }
    // columnas
    if hl.column_every > 0 {
        let k = hl.column_every as i32;
        let cw = if k >= 4 { 2 } else { 1 };
        for y in 0..ny {
            for z in (0..nz).filter(|z| z % k < cw) {
                for x in (0..nx).filter(|x| x % k < cw) {
                    let i = idx(x, y, z);
                    keep[i] = keep[i] || inside[i];
                }
            }
        }
    }
    // vigas: las filas y columnas de la rejilla de columnas, de pared a pared
    let mut beams = 0;
    if hl.column_every > 0 && hl.beam_every > 0 && hl.beam_plates > 0 {
        let k = hl.column_every as i32;
        let cw = if k >= 4 { 2 } else { 1 };
        let period = hl.beam_every as i32 * COURSE;
        let mut y0 = period;
        while y0 < ny {
            let mut added = false;
            for y in y0..(y0 + hl.beam_plates as i32).min(ny) {
                for z in 0..nz {
                    for x in 0..nx {
                        let i = idx(x, y, z);
                        if inside[i] && !keep[i] && (x % k < cw || z % k < cw) {
                            keep[i] = true;
                            added = true;
                        }
                    }
                }
            }
            beams += added as usize;
            y0 += period;
        }
    }
    for i in 0..keep.len() {
        keep[i] = keep[i] && inside[i];
    }
    (keep, beams)
}

/// Cuántas celdas alrededor de una unión débil se miran para proponer el refuerzo
const REINFORCE_RADIUS: i32 = 2;

/// Propuesta cruda por agarre débil: `(lugar de la pieza, tipo, celdas, botones)`.
///
/// Se miran las dos capas que se tocan en la unión, ampliando su huella
/// [`REINFORCE_RADIUS`] botones: primero celdas vaciadas por el modo hueco, luego
/// celdas de borde y si no hay nada, pegar. Los botones son las columnas de esa zona
/// donde las dos capas quedarían ocupadas (cuenta aproximada: supone que el llenado
/// pone piezas que terminan y empiezan justo en esas dos capas).
fn propose_reinforcements(ctx: &Ctx, a: &Analysis, grid: &BrickGrid, lo: CellPos, inside: &[bool]) -> Vec<(u32, ReinforcementKind, Vec<CellPos>, u32)> {
    let mut out = Vec::with_capacity(a.weak.len());
    for (&v, &par) in a.weak.iter().zip(&a.weak_par) {
        let (pv, pp) = (ctx.pieces[v as usize].expect("viva"), ctx.pieces[par as usize].expect("viva"));
        let (low, up) = if pv.top() == pp.p[1] { (pv, pp) } else { (pp, pv) };
        let (yl, yu) = (low.top() - 1, up.p[1]);
        let (x0, x1) = (low.p[0].max(up.p[0]), (low.p[0] + low.f[0]).min(up.p[0] + up.f[0]));
        let (z0, z1) = (low.p[2].max(up.p[2]), (low.p[2] + low.f[1]).min(up.p[2] + up.f[1]));
        let abs = |x: i32, y: i32, z: i32| [x + lo[0], y + lo[1], z + lo[2]];
        let mut hollow: Vec<CellPos> = Vec::new();
        let mut hollow_cols = 0;
        let mut border: Vec<CellPos> = Vec::new();
        let mut border_cols = 0;
        for z in z0 - REINFORCE_RADIUS..z1 + REINFORCE_RADIUS {
            for x in x0 - REINFORCE_RADIUS..x1 + REINFORCE_RADIUS {
                if let (Some(il), Some(iu)) = (ctx.at(x, yl, z), ctx.at(x, yu, z)) {
                    if inside[il] && inside[iu] && !(ctx.fill[il] && ctx.fill[iu]) {
                        hollow_cols += 1;
                        for (i, y) in [(il, yl), (iu, yu)] {
                            if !ctx.fill[i] {
                                hollow.push(abs(x, y, z));
                            }
                        }
                    }
                }
                let (cl, cu) = (abs(x, yl, z), abs(x, yu, z));
                let (sl, su) = (grid.get(cl), grid.get(cu));
                let (bl, bu) = (sl == CellState::Border, su == CellState::Border);
                if bl || bu {
                    border.extend([(bl, cl), (bu, cu)].into_iter().filter(|b| b.0).map(|b| b.1));
                    border_cols += (sl != CellState::Outside && su != CellState::Outside) as u32;
                }
            }
        }
        hollow.sort_unstable();
        hollow.dedup();
        border.sort_unstable();
        border.dedup();
        out.push(if !hollow.is_empty() {
            (v, ReinforcementKind::FillHollow, hollow, hollow_cols)
        } else if !border.is_empty() {
            (v, ReinforcementKind::ThinModel, border, border_cols)
        } else {
            let glue = (z0..z1).flat_map(|z| (x0..x1).map(move |x| abs(x, yu, z))).collect();
            (v, ReinforcementKind::Glue, glue, 0)
        });
    }
    out
}

// ═══════════════════════════════════════════════════════════════════════════
// ESTABILIDAD
// ═══════════════════════════════════════════════════════════════════════════

/// Centro de peso (mm) y si cae sobre el polígono de apoyo
fn stability(grid: &BrickGrid, pieces: &[BrickPiece]) -> ([Real; 3], bool) {
    let s = grid.system.cell_size();
    let mut sum = [0.0 as Real; 3];
    let mut mass = 0.0 as Real;
    let mut y_low = i32::MAX;
    for p in pieces {
        let [fx, fz] = p.footprint();
        let size = [fx as Real, p.shape.plates as Real, fz as Real];
        let v = size[0] * size[1] * size[2];
        for a in 0..3 {
            sum[a] += v * (grid.origin[a] + s[a] * (p.cell[a] as Real + 0.5 * size[a]));
        }
        mass += v;
        y_low = y_low.min(p.cell[1]);
    }
    let border: Vec<CellPos> = grid.cells_in(CellState::Border).collect();
    for c in &border {
        for a in 0..3 {
            sum[a] += grid.origin[a] + s[a] * (c[a] as Real + 0.5);
        }
        mass += 1.0;
        y_low = y_low.min(c[1]);
    }
    if mass == 0.0 {
        return ([0.0; 3], true);
    }
    let com = [sum[0] / mass, sum[1] / mass, sum[2] / mass];
    let mut pts: Vec<[Real; 2]> = Vec::new();
    let mut rect = |x0: i32, z0: i32, fx: i32, fz: i32| {
        let (ax, az) = (grid.origin[0] + s[0] * x0 as Real, grid.origin[2] + s[2] * z0 as Real);
        let (bx, bz) = (ax + s[0] * fx as Real, az + s[2] * fz as Real);
        pts.extend([[ax, az], [bx, az], [ax, bz], [bx, bz]]);
    };
    for p in pieces.iter().filter(|p| p.cell[1] == y_low) {
        let [fx, fz] = p.footprint();
        rect(p.cell[0], p.cell[2], fx as i32, fz as i32);
    }
    for c in border.iter().filter(|c| c[1] == y_low) {
        rect(c[0], c[2], 1, 1);
    }
    let hull = convex_hull(pts);
    (com, point_in_hull(&hull, [com[0], com[2]]))
}

/// Casco convexo en sentido antihorario (cadena monótona)
fn convex_hull(mut pts: Vec<[Real; 2]>) -> Vec<[Real; 2]> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [Real; 2], a: [Real; 2], b: [Real; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[Real; 2]> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = hull.len();
        let iter: Box<dyn Iterator<Item = &[Real; 2]>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// Si el punto cae dentro del casco (o sobre su borde)
fn point_in_hull(hull: &[[Real; 2]], p: [Real; 2]) -> bool {
    if hull.len() < 3 {
        return false;
    }
    (0..hull.len()).all(|i| {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= -1e-9
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// UNIONES Y ORDEN DE ARMADO
// ═══════════════════════════════════════════════════════════════════════════

/// Uniones entre piezas: (id de abajo, id de arriba, botones compartidos), ordenadas.
/// La usarán la cáscara y las instrucciones.
pub fn piece_links(pieces: &[BrickPiece]) -> Vec<(u32, u32, u32)> {
    let mut bottom: HashMap<CellPos, u32> = HashMap::new();
    for p in pieces {
        let [fx, fz] = p.footprint();
        for z in 0..fz as i32 {
            for x in 0..fx as i32 {
                bottom.insert([p.cell[0] + x, p.cell[1], p.cell[2] + z], p.id);
            }
        }
    }
    let mut links: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for p in pieces {
        let [fx, fz] = p.footprint();
        let t = p.top();
        for z in 0..fz as i32 {
            for x in 0..fx as i32 {
                if let Some(&q) = bottom.get(&[p.cell[0] + x, t, p.cell[2] + z]) {
                    if q != p.id {
                        *links.entry((p.id, q)).or_default() += 1;
                    }
                }
            }
        }
    }
    links.into_iter().map(|((a, b), k)| (a, b, k)).collect()
}

/// Orden de armado: de abajo hacia arriba, cada pieza después de las que la sostienen.
/// La usarán las instrucciones.
///
/// Una pieza **apoyada** es la que está en la capa más baja de su grupo o se apoya en
/// alguna apoyada: va después de todas las apoyadas que tiene debajo. Una pieza
/// **colgada** (solo se agarra de piezas de arriba, p. ej. bajo un techo) va después
/// de la primera pieza de arriba a la que se agarra. Entre las listas, primero la
/// más baja (y luego por Z, X e id).
pub fn build_order(pieces: &[BrickPiece]) -> Vec<u32> {
    let n = pieces.len();
    let index: HashMap<u32, usize> = pieces.iter().enumerate().map(|(i, p)| (p.id, i)).collect();
    let mut lower: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut upper: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut uf: Vec<usize> = (0..n).collect();
    fn find(uf: &mut [usize], mut i: usize) -> usize {
        while uf[i] != i {
            uf[i] = uf[uf[i]];
            i = uf[i];
        }
        i
    }
    for (a, b, _) in piece_links(pieces) {
        let (Some(&ia), Some(&ib)) = (index.get(&a), index.get(&b)) else { continue };
        upper[ia].push(ib);
        lower[ib].push(ia);
        let (ra, rb) = (find(&mut uf, ia), find(&mut uf, ib));
        uf[ra] = rb;
    }
    let key = |i: usize| (pieces[i].cell[1], pieces[i].cell[2], pieces[i].cell[0], pieces[i].id, i);
    let mut by_key: Vec<usize> = (0..n).collect();
    by_key.sort_by_key(|&i| key(i));
    let mut min_bottom: HashMap<usize, i32> = HashMap::new();
    for i in 0..n {
        let r = find(&mut uf, i);
        let e = min_bottom.entry(r).or_insert(i32::MAX);
        *e = (*e).min(pieces[i].cell[1]);
    }
    let mut grounded = vec![false; n];
    for &i in &by_key {
        grounded[i] = if lower[i].is_empty() { pieces[i].cell[1] == min_bottom[&find(&mut uf, i)] } else { lower[i].iter().any(|&l| grounded[l]) };
    }
    let mut need: Vec<usize> = (0..n).map(|i| if grounded[i] { lower[i].iter().filter(|&&l| grounded[l]).count() } else { 1 }).collect();
    let mut queued = vec![false; n];
    let mut heap = BinaryHeap::new();
    for &i in &by_key {
        if grounded[i] && need[i] == 0 {
            queued[i] = true;
            heap.push(Reverse(key(i)));
        }
    }
    let mut out = Vec::with_capacity(n);
    let mut cursor = 0;
    while out.len() < n {
        let i = match heap.pop() {
            Some(Reverse(k)) => k.4,
            None => {
                // no debería pasar; por las dudas, la más baja que falte
                while cursor < n && queued[by_key[cursor]] {
                    cursor += 1;
                }
                if cursor == n {
                    break;
                }
                queued[by_key[cursor]] = true;
                by_key[cursor]
            }
        };
        out.push(pieces[i].id);
        for &u in &upper[i] {
            if queued[u] {
                continue;
            }
            if grounded[u] {
                if grounded[i] {
                    need[u] -= 1;
                    if need[u] == 0 {
                        queued[u] = true;
                        heap.push(Reverse(key(u)));
                    }
                }
            } else {
                queued[u] = true;
                heap.push(Reverse(key(u)));
            }
        }
        for &l in &lower[i] {
            if !queued[l] && !grounded[l] {
                queued[l] = true;
                heap.push(Reverse(key(l)));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::system::BrickSystem;
    use super::super::voxel::{GridConfig, seal_grid, voxelize};
    use super::*;
    use pinocchio_math::Vector3;
    use pinocchio_mesh::Mesh;
    use std::time::Instant;

    fn grid_where(size: [usize; 3], f: impl Fn(i32, i32, i32) -> bool) -> BrickGrid {
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], size);
        for y in 0..size[1] as i32 {
            for z in 0..size[2] as i32 {
                for x in 0..size[0] as i32 {
                    if f(x, y, z) {
                        g.set([x, y, z], CellState::Inside);
                    }
                }
            }
        }
        g
    }

    fn boxed(size: [usize; 3]) -> BrickGrid {
        grid_where(size, |_, _, _| true)
    }

    /// Esfera UV cerrada
    fn sphere(r: Real, lat: usize, lon: usize) -> Mesh {
        let v = Vector3::new;
        let mut p = vec![v(0.0, r, 0.0)];
        for i in 1..lat {
            let th = std::f64::consts::PI * i as Real / lat as Real;
            for j in 0..lon {
                let ph = 2.0 * std::f64::consts::PI * j as Real / lon as Real;
                p.push(v(r * th.sin() * ph.cos(), r * th.cos(), r * th.sin() * ph.sin()));
            }
        }
        p.push(v(0.0, -r, 0.0));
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

    fn sphere_grid(r: Real) -> BrickGrid {
        let mut g = voxelize(&sphere(r, 48, 64), &GridConfig::default()).unwrap();
        seal_grid(&mut g);
        g
    }

    /// Cada celda de dentro con exactamente una pieza (salvo las vaciadas), ninguna
    /// fuera, formas permitidas
    fn check(grid: &BrickGrid, pieces: &[BrickPiece], allowed: &[BrickShape], hollow: bool) {
        let mut seen: HashSet<CellPos> = HashSet::new();
        let allowed: HashSet<BrickShape> = allowed.iter().map(|&s| normalized(s)).collect();
        for p in pieces {
            let s = normalized(p.shape);
            assert!(p.locked || s == BrickShape::block(1, 1, 1) || allowed.contains(&s), "forma no permitida {s:?}");
            for c in p.cells() {
                assert_eq!(grid.get(c), CellState::Inside, "pieza {} fuera del interior en {c:?}", p.id);
                assert!(seen.insert(c), "celda {c:?} con dos piezas");
            }
        }
        if !hollow {
            for c in grid.cells_in(CellState::Inside) {
                assert!(seen.contains(&c), "celda {c:?} sin pieza");
            }
        }
        let ids: HashSet<u32> = pieces.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), pieces.len(), "ids repetidos");
    }

    /// Torres de dos o más piezas con la misma huella, de al menos 6 placas, que van
    /// desde donde empieza el interior hasta donde termina
    fn full_towers(grid: &BrickGrid, pieces: &[BrickPiece]) -> usize {
        let by_cell: HashMap<CellPos, usize> = pieces.iter().enumerate().map(|(i, p)| (p.cell, i)).collect();
        let mut towers = 0;
        for p in pieces {
            if grid.get([p.cell[0], p.cell[1] - 1, p.cell[2]]) == CellState::Inside {
                continue;
            }
            let (mut cur, mut count, mut height) = (p, 1, p.shape.plates);
            while let Some(&j) = by_cell.get(&[cur.cell[0], cur.top(), cur.cell[2]]) {
                if pieces[j].footprint() != p.footprint() {
                    break;
                }
                cur = &pieces[j];
                count += 1;
                height += cur.shape.plates;
            }
            let ends = grid.get([cur.cell[0], cur.top(), cur.cell[2]]) != CellState::Inside;
            if ends && count >= 2 && height >= 6 {
                towers += 1;
            }
        }
        towers
    }

    fn run(grid: &BrickGrid, cfg: &LayoutConfig) -> (Vec<BrickPiece>, LayoutReport) {
        let t = Instant::now();
        let (p, r) = layout_interior(grid, cfg).unwrap();
        eprintln!(
            "celdas {} piezas {} sueltos {} costuras {} débiles {} islas {} ({:.0} ms)",
            grid.count(CellState::Inside),
            r.pieces,
            r.loose_groups,
            r.seams,
            r.weak.len(),
            r.islands,
            t.elapsed().as_secs_f64() * 1000.0
        );
        (p, r)
    }

    #[test]
    fn invariants_on_many_shapes() {
        let cfg = LayoutConfig::default();
        let shapes: Vec<(&str, BrickGrid)> = vec![
            ("caja", boxed([8, 9, 8])),
            ("caja alto 10", boxed([6, 10, 5])),
            ("escalera", grid_where([12, 14, 4], |x, y, _| y >= x)),
            ("L", grid_where([10, 7, 10], |x, _, z| x < 3 || z < 3)),
            ("esfera", sphere_grid(40.0)),
            ("cuello", grid_where([13, 6, 6], |x, y, z| x < 5 || x > 7 || (y == 2 && z == 2))),
        ];
        for (name, g) in &shapes {
            eprintln!("{name}");
            let (p, r) = run(g, &cfg);
            check(g, &p, &cfg.allowed, false);
            assert_eq!(r.pieces, p.len());
            assert_eq!(r.counts.iter().map(|c| c.1).sum::<usize>(), p.len());
        }
        // solo 1×1
        let only = LayoutConfig { allowed: vec![BrickShape::block(1, 1, 1)], ..LayoutConfig::default() };
        let g = boxed([4, 5, 3]);
        let (p, r) = run(&g, &only);
        check(&g, &p, &only.allowed, false);
        assert_eq!(p.len(), 60);
        assert_eq!(r.counts, vec![(BrickShape::block(1, 1, 1), 60)]);
    }

    #[test]
    fn box_and_sphere_are_interlocked() {
        let cfg = LayoutConfig::default();
        let g = boxed([8, 9, 8]);
        let (p, r) = run(&g, &cfg);
        assert_eq!(r.loose_groups, 0);
        assert_eq!(r.islands, 1);
        assert_eq!(full_towers(&g, &p), 0);
        assert_eq!(r.seams, 0);
        assert!(r.pieces <= 16, "{}", r.pieces);

        let g = boxed([16, 24, 12]);
        let (p, r) = run(&g, &cfg);
        assert_eq!(r.loose_groups, 0);
        assert_eq!(full_towers(&g, &p), 0);
        assert!(r.seams <= 4, "{}", r.seams);

        let g = sphere_grid(64.0);
        let (p, r) = run(&g, &cfg);
        check(&g, &p, &cfg.allowed, false);
        assert_eq!(r.loose_groups, 0);
        assert_eq!(full_towers(&g, &p), 0);
        assert!(r.seams * 50 <= g.count(CellState::Inside), "{} costuras", r.seams);
    }

    #[test]
    fn thin_wall_is_bonded() {
        let g = grid_where([20, 9, 1], |_, _, _| true);
        let (p, r) = run(&g, &LayoutConfig::default());
        check(&g, &p, &LayoutConfig::default().allowed, false);
        assert_eq!(r.loose_groups, 0);
        assert_eq!(r.seams, 0);
        // juntas alternadas: ninguna junta de un curso se repite en el de arriba
        let joints = |y: i32| -> HashSet<i32> { p.iter().filter(|q| q.cell[1] == y && q.cell[0] > 0).map(|q| q.cell[0]).collect() };
        for y in [0, 3] {
            assert!(joints(y).is_disjoint(&joints(y + 3)), "{:?} {:?}", joints(y), joints(y + 3));
        }
    }

    #[test]
    fn separate_regions_are_islands() {
        let g = grid_where([12, 6, 4], |x, _, _| x < 5 || x > 6);
        let (p, r) = run(&g, &LayoutConfig::default());
        check(&g, &p, &LayoutConfig::default().allowed, false);
        assert_eq!(r.islands, 2);
        assert_eq!(r.loose_groups, 0);
    }

    #[test]
    fn locked_pieces_are_kept() {
        let g = boxed([8, 6, 8]);
        let lp = BrickPiece { id: 500, shape: BrickShape::block(2, 2, 3), cell: [3, 0, 3], turns: 0, color: Some([255, 0, 0]), locked: true };
        let cfg = LayoutConfig { locked: vec![lp.clone()], first_id: 499, ..LayoutConfig::default() };
        let (p, _) = run(&g, &cfg);
        check(&g, &p, &cfg.allowed, false);
        assert!(p.contains(&lp));
        assert_eq!(p.iter().filter(|q| q.id == 500).count(), 1);
        assert!(p.iter().all(|q| q.id >= 499));
        // fuera del interior
        let bad = BrickPiece { cell: [7, 0, 7], ..lp.clone() };
        assert!(layout_interior(&g, &LayoutConfig { locked: vec![bad], ..LayoutConfig::default() }).is_err());
        // pisándose
        let other = BrickPiece { id: 501, cell: [4, 1, 4], ..lp.clone() };
        assert!(layout_interior(&g, &LayoutConfig { locked: vec![lp, other], ..LayoutConfig::default() }).is_err());
    }

    #[test]
    fn hollow_saves_pieces() {
        let g = boxed([32, 30, 32]);
        let (solid, rs) = run(&g, &LayoutConfig::default());
        let cfg = LayoutConfig { hollow: Some(HollowLayout::default()), ..LayoutConfig::default() };
        let (p, r) = run(&g, &cfg);
        check(&g, &p, &cfg.allowed, true);
        assert!(r.hollowed_cells > 0);
        assert!(r.pieces < rs.pieces, "{} vs {}", r.pieces, solid.len());
        assert_eq!(r.loose_groups, 0);
        let covered: HashSet<CellPos> = p.iter().flat_map(|q| q.cells().collect::<Vec<_>>()).collect();
        assert_eq!(covered.len() + r.hollowed_cells, g.count(CellState::Inside));
        // columna en (8, 15, 8) a media altura; (5, 15, 5) vacío
        assert!(covered.contains(&[8, 15, 8]) && covered.contains(&[9, 15, 9]));
        assert!(!covered.contains(&[5, 15, 5]));
    }

    #[test]
    fn stability_of_t_and_overhang() {
        // T invertida: base ancha, poste al centro
        let t = grid_where([10, 15, 10], |x, y, z| y < 3 || ((4..6).contains(&x) && (4..6).contains(&z)));
        let (_, r) = run(&t, &LayoutConfig::default());
        assert_eq!(r.loose_groups, 0);
        assert!(r.stable);
        assert!((r.center_of_mass[0] - 40.0).abs() < 1e-6 && (r.center_of_mass[2] - 40.0).abs() < 1e-6);
        // voladizo: apoyo chico a un lado, losa grande arriba
        let o = grid_where([20, 9, 4], |x, y, _| y >= 3 || x < 2);
        let (_, r) = run(&o, &LayoutConfig::default());
        assert!(!r.stable);
        assert_eq!(r.loose_groups, 0);
    }

    #[test]
    fn weak_grip_is_reported() {
        // losa grande colgada de una columna de 1 × 1 sobre una base
        let g = grid_where([8, 9, 8], |x, y, z| y < 3 && x < 4 && z < 4 || y < 6 && x == 0 && z == 0 || y >= 6);
        let (p, r) = run(&g, &LayoutConfig::default());
        check(&g, &p, &LayoutConfig::default().allowed, false);
        assert_eq!(r.loose_groups, 0);
        assert!(!r.weak.is_empty());
        let ids: HashSet<u32> = p.iter().map(|q| q.id).collect();
        assert!(r.weak.iter().all(|w| ids.contains(w)));
        // la caja maciza no tiene agarres débiles
        let (_, r) = run(&boxed([8, 9, 8]), &LayoutConfig::default());
        assert!(r.weak.is_empty());
    }

    #[test]
    fn zones_are_never_mixed() {
        // mitad izquierda zona 1, mitad derecha zona 2: ninguna pieza cruza
        let grid = boxed([8, 6, 4]);
        let zones: HashMap<CellPos, u16> = grid.cells_in(CellState::Inside).map(|c| (c, if c[0] < 4 { 1 } else { 2 })).collect();
        let cfg = LayoutConfig { zones, ..Default::default() };
        let (pieces, _) = run(&grid, &cfg);
        for p in &pieces {
            let xs: Vec<i32> = p.cells().map(|c| c[0]).collect();
            assert!(xs.iter().all(|&x| x < 4) || xs.iter().all(|&x| x >= 4), "la pieza {} cruza zonas", p.id);
        }
        // solo la cara de afuera con zona: el interior sin zona se junta con cualquiera
        let zones: HashMap<CellPos, u16> = grid.cells_in(CellState::Inside).filter(|c| c[2] == 0).map(|c| (c, if c[0] < 4 { 1 } else { 2 })).collect();
        let (pieces, report) = run(&grid, &LayoutConfig { zones, ..Default::default() });
        assert_eq!(report.loose_groups, 0);
        assert!(pieces.iter().any(|p| p.cells().any(|c| c[0] < 4) && p.cells().any(|c| c[0] >= 4)));
    }

    #[test]
    fn same_seed_same_result() {
        let g = sphere_grid(40.0);
        let cfg = LayoutConfig { seed: 7, ..LayoutConfig::default() };
        let a = layout_interior(&g, &cfg).unwrap();
        let b = layout_interior(&g, &cfg).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn links_and_build_order_agree() {
        let g = boxed([10, 12, 8]);
        let (p, _) = run(&g, &LayoutConfig::default());
        let links = piece_links(&p);
        assert!(!links.is_empty());
        let by_id: HashMap<u32, &BrickPiece> = p.iter().map(|q| (q.id, q)).collect();
        for &(a, b, k) in &links {
            let (pa, pb) = (by_id[&a], by_id[&b]);
            assert_eq!(pa.top(), pb.cell[1]);
            assert!(k >= 1);
        }
        let order = build_order(&p);
        assert_eq!(order.len(), p.len());
        let pos: HashMap<u32, usize> = order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
        assert_eq!(pos.len(), p.len());
        for &(a, b, _) in &links {
            assert!(pos[&a] < pos[&b], "{a} debe ir antes que {b}");
        }
        // pieza colgada bajo un techo: va después de la de arriba
        let roof = vec![
            BrickPiece { id: 1, shape: BrickShape::block(1, 1, 3), cell: [0, 0, 0], turns: 0, color: None, locked: false },
            BrickPiece { id: 2, shape: BrickShape::block(1, 4, 1), cell: [0, 3, 0], turns: 1, color: None, locked: false },
            BrickPiece { id: 3, shape: BrickShape::block(1, 1, 1), cell: [3, 2, 0], turns: 0, color: None, locked: false },
        ];
        assert_eq!(build_order(&roof), vec![1, 2, 3]);
    }

    #[test]
    fn medium_box_finishes() {
        let g = boxed([20, 30, 20]);
        let (p, r) = run(&g, &LayoutConfig::default());
        check(&g, &p, &LayoutConfig::default().allowed, false);
        assert_eq!(r.loose_groups, 0);
    }

    #[test]
    #[ignore = "grande: correr en release"]
    fn big_sphere_finishes() {
        let mut g = voxelize(&sphere(200.0, 160, 200), &GridConfig::default()).unwrap();
        seal_grid(&mut g);
        assert!(g.count(CellState::Inside) > 100_000);
        let (p, r) = run(&g, &LayoutConfig::default());
        check(&g, &p, &LayoutConfig::default().allowed, false);
        assert_eq!(r.loose_groups, 0);
    }

    #[test]
    #[ignore = "grande: correr en release"]
    fn big_box_finishes() {
        let g = boxed([40, 60, 40]);
        let (p, r) = run(&g, &LayoutConfig::default());
        check(&g, &p, &LayoutConfig::default().allowed, false);
        assert_eq!(r.loose_groups, 0);
    }

    fn covered_cells(p: &[BrickPiece]) -> HashSet<CellPos> {
        p.iter().flat_map(|q| q.cells().collect::<Vec<_>>()).collect()
    }

    #[test]
    fn beams_tie_columns_to_walls() {
        let g = boxed([32, 30, 32]);
        let cfg_of = |beam_every| LayoutConfig { hollow: Some(HollowLayout { beam_every, ..HollowLayout::default() }), ..LayoutConfig::default() };
        let (p0, r0) = run(&g, &cfg_of(0));
        let (p1, r1) = run(&g, &cfg_of(4));
        let (_, rs) = run(&g, &LayoutConfig::default());
        check(&g, &p1, &LayoutConfig::default().allowed, true);
        let (c0, c1) = (covered_cells(&p0), covered_cells(&p1));
        // el segundo nivel (y = 24) cae en el techo y no suma nada
        assert_eq!((r0.beams, r1.beams), (0, 1));
        assert!(c1.len() > c0.len() && c1.len() < g.count(CellState::Inside));
        assert_eq!(c1.len() + r1.hollowed_cells, g.count(CellState::Inside));
        assert!(r1.hollowed_cells > 0 && r1.hollowed_cells < r0.hollowed_cells);
        assert_eq!(r1.loose_groups, 0);
        assert!(r1.pieces > r0.pieces && r1.pieces < rs.pieces);
        // sin vigas: igual que antes (la celda de viga queda vacía y la columna sigue)
        assert!(!c0.contains(&[4, 13, 8]) && c1.contains(&[4, 13, 8]));
        assert!(c0.contains(&[8, 13, 8]) && c1.contains(&[8, 13, 8]));
        // en la capa media de cada nivel de vigas, cada columna interna llega a una pared
        for y in [13] {
            let mut seen: HashSet<CellPos> = HashSet::new();
            let mut stack: Vec<CellPos> = (0..32).flat_map(|a| [[0, y, a], [31, y, a], [a, y, 0], [a, y, 31]]).filter(|c| c1.contains(c)).collect();
            seen.extend(stack.iter().copied());
            while let Some(c) = stack.pop() {
                for d in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
                    let q = [c[0] + d[0], y, c[2] + d[2]];
                    if c1.contains(&q) && seen.insert(q) {
                        stack.push(q);
                    }
                }
            }
            for cz in (8..24).step_by(8) {
                for cx in (8..24).step_by(8) {
                    assert!(seen.contains(&[cx, y, cz]) && seen.contains(&[cx + 1, y, cz + 1]), "columna ({cx}, {cz}) suelta en y={y}");
                }
            }
        }
        // sin vigas, la columna del centro no llega a la pared en esa capa
        assert!(!c0.contains(&[12, 13, 8]) && c1.contains(&[12, 13, 8]));
    }

    /// Cuerpo hueco chico colgado de la esquina de uno grande, tocándose por pocos botones
    fn hanging_slab() -> (BrickGrid, LayoutConfig) {
        let g = grid_where([16, 30, 16], |x, y, z| (y < 12 && x < 8 && z < 8) || (y >= 12 && x < 14 && z < 14));
        let hollow = HollowLayout { wall_studs: 2, floor_plates: 3, column_every: 0, ..HollowLayout::default() };
        (g, LayoutConfig { hollow: Some(hollow), ..LayoutConfig::default() })
    }

    #[test]
    fn hollow_weak_grip_gets_fill_proposal() {
        let (g, cfg) = hanging_slab();
        let (_, r) = run(&g, &cfg);
        assert_eq!(r.loose_groups, 0);
        assert_eq!(r.weak.len(), 1);
        assert_eq!(r.reinforcements.len(), 1);
        let re = &r.reinforcements[0];
        assert_eq!((re.piece, re.kind), (r.weak[0], ReinforcementKind::FillHollow));
        assert!(!re.cells.is_empty() && re.studs > 0);
        assert!(re.cells.iter().all(|&c| g.get(c) == CellState::Inside));
        // aplicado: baja el número de débiles y se llenan celdas
        let (p2, r2) = run(&g, &LayoutConfig { apply_reinforcements: true, ..cfg.clone() });
        check(&g, &p2, &cfg.allowed, true);
        assert!(r2.weak.len() < r.weak.len());
        assert_eq!(r2.loose_groups, 0);
        assert!(r2.hollowed_cells < r.hollowed_cells);
        assert!(r2.reinforcements.len() == r2.weak.len());
        // determinista
        assert_eq!(layout_interior(&g, &LayoutConfig { apply_reinforcements: true, ..cfg.clone() }).unwrap(), (p2, r2));
    }

    #[test]
    fn solid_neck_gets_thin_or_glue() {
        let mk = || grid_where([8, 9, 8], |x, y, z| y < 3 && x < 4 && z < 4 || y < 6 && x == 0 && z == 0 || y >= 6);
        // sin borde: pegar
        let (_, r) = run(&mk(), &LayoutConfig::default());
        assert!(!r.weak.is_empty() && r.reinforcements.len() == r.weak.len());
        assert!(r.reinforcements.iter().all(|x| x.kind == ReinforcementKind::Glue && x.studs == 0 && !x.cells.is_empty()));
        // con borde junto a la unión: engrosar
        let mut g = mk();
        g.set([1, 5, 0], CellState::Border);
        g.set([0, 5, 1], CellState::Border);
        let (_, r) = run(&g, &LayoutConfig::default());
        assert!(r.reinforcements.iter().any(|x| x.kind == ReinforcementKind::ThinModel && x.cells.contains(&[1, 5, 0]) && x.studs > 0));
        assert!(r.reinforcements.iter().all(|x| x.kind != ReinforcementKind::FillHollow));
        // sin débiles: lista vacía
        let (_, r) = run(&boxed([8, 9, 8]), &LayoutConfig::default());
        assert!(r.weak.is_empty() && r.reinforcements.is_empty());
    }

    #[test]
    fn old_projects_still_load() {
        let hl: HollowLayout = serde_json::from_str(r#"{"wall_studs":2,"floor_plates":6,"column_every":8}"#).unwrap();
        assert_eq!((hl.beam_every, hl.beam_plates), (4, 3));
        let mut v = serde_json::to_value(LayoutReport::default()).unwrap();
        v.as_object_mut().unwrap().retain(|k, _| k != "reinforcements" && k != "beams");
        let r: LayoutReport = serde_json::from_value(v).unwrap();
        assert!(r.reinforcements.is_empty() && r.beams == 0);
        let c: LayoutConfig = serde_json::from_str("{}").unwrap();
        assert!(!c.apply_reinforcements);
    }
}
