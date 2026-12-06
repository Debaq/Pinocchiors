//! Lo que se pasan las fases entre sí: rejilla, piezas, encaje y modelo armado

use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::system::BrickSystem;

/// Posición de una celda: `[x, y, z]` en botones, placas, botones (Y hacia arriba)
pub type CellPos = [i32; 3];

// ═══════════════════════════════════════════════════════════════════════════
// REJILLA
// ═══════════════════════════════════════════════════════════════════════════

/// Qué hay en una celda de la rejilla
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellState {
    /// Fuera del modelo
    #[default]
    Outside,
    /// La superficie del modelo pasa por la celda: es de la cáscara
    Border,
    /// Entera dentro del modelo: es del interior
    Inside,
}

/// El modelo repartido en celdas de un botón × una placa × un botón
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrickGrid {
    /// Medidas del sistema
    pub system: BrickSystem,
    /// Esquina mínima de la celda `[0, 0, 0]` (mm)
    pub origin: [Real; 3],
    /// Celdas en X, Y, Z
    pub size: [usize; 3],
    /// Estado de cada celda; se recorre con [`BrickGrid::index`]
    pub cells: Vec<CellState>,
}

impl BrickGrid {
    /// Rejilla vacía (todo fuera)
    pub fn new(system: BrickSystem, origin: [Real; 3], size: [usize; 3]) -> Self {
        Self { system, origin, size, cells: vec![CellState::Outside; size[0] * size[1] * size[2]] }
    }

    /// Si la celda cae dentro de la rejilla
    pub fn contains(&self, c: CellPos) -> bool {
        (0..3).all(|a| c[a] >= 0 && (c[a] as usize) < self.size[a])
    }

    /// Lugar de la celda en `cells`: por capas (Y), dentro de la capa por filas (Z)
    pub fn index(&self, c: CellPos) -> Option<usize> {
        self.contains(c).then(|| c[0] as usize + self.size[0] * (c[2] as usize + self.size[2] * c[1] as usize))
    }

    /// Celda que está en el lugar `i` de `cells`
    pub fn pos(&self, i: usize) -> CellPos {
        let [nx, _, nz] = self.size;
        [(i % nx) as i32, (i / (nx * nz)) as i32, (i / nx % nz) as i32]
    }

    /// Estado de una celda; fuera de la rejilla es `Outside`
    pub fn get(&self, c: CellPos) -> CellState {
        self.index(c).map_or(CellState::Outside, |i| self.cells[i])
    }

    /// Cambia el estado de una celda (nada si cae fuera de la rejilla)
    pub fn set(&mut self, c: CellPos, state: CellState) {
        if let Some(i) = self.index(c) {
            self.cells[i] = state;
        }
    }

    /// Esquina mínima de una celda (mm)
    pub fn cell_min(&self, c: CellPos) -> Vector3 {
        let s = self.system.cell_size();
        Vector3::new(self.origin[0] + s[0] * c[0] as Real, self.origin[1] + s[1] * c[1] as Real, self.origin[2] + s[2] * c[2] as Real)
    }

    /// Centro de una celda (mm)
    pub fn cell_center(&self, c: CellPos) -> Vector3 {
        let s = self.system.cell_size();
        self.cell_min(c) + Vector3::new(s[0] * 0.5, s[1] * 0.5, s[2] * 0.5)
    }

    /// Cuántas celdas hay en un estado
    pub fn count(&self, state: CellState) -> usize {
        self.cells.iter().filter(|&&s| s == state).count()
    }

    /// Las celdas que están en un estado
    pub fn cells_in(&self, state: CellState) -> impl Iterator<Item = CellPos> + '_ {
        self.cells.iter().enumerate().filter(move |&(_, &s)| s == state).map(|(i, _)| self.pos(i))
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// PIEZAS
// ═══════════════════════════════════════════════════════════════════════════

/// Tipo de pieza estándar
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrickKind {
    /// Bloque con botones: de 1 placa de alto es una placa, de 3 un ladrillo
    Block,
    /// Baldosa lisa, sin botones arriba
    Tile,
    /// Pendiente: baja hacia `+X` (antes de girar)
    Slope,
    /// Pendiente invertida: el voladizo sale hacia `+X` (antes de girar)
    SlopeInverted,
    /// Redondo de 1 × 1
    Round,
    /// Esquina en L
    Corner,
}

/// Forma de una pieza estándar, sin lugar ni color: lo que se cuenta en la lista de piezas
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BrickShape {
    /// Tipo
    pub kind: BrickKind,
    /// Botones en X y en Z (antes de girar)
    pub studs: [u32; 2],
    /// Alto en placas
    pub plates: u32,
}

impl BrickShape {
    /// Bloque con botones
    pub fn block(x: u32, z: u32, plates: u32) -> Self {
        Self { kind: BrickKind::Block, studs: [x, z], plates }
    }

    /// Nombre corto, p. ej. «2×4» o «placa 1×2»; solo para registros y pruebas
    pub fn label(&self) -> String {
        let [a, b] = [self.studs[0].min(self.studs[1]), self.studs[0].max(self.studs[1])];
        let kind = match (self.kind, self.plates) {
            (BrickKind::Block, 1) => "placa",
            (BrickKind::Block, _) => "ladrillo",
            (BrickKind::Tile, _) => "baldosa",
            (BrickKind::Slope, _) => "pendiente",
            (BrickKind::SlopeInverted, _) => "pendiente invertida",
            (BrickKind::Round, _) => "redondo",
            (BrickKind::Corner, _) => "esquina",
        };
        // más ancha que 2 o más alta que un ladrillo: no es de catálogo, es un núcleo propio
        if self.kind == BrickKind::Block && (a > 2 || self.plates > 3) {
            return format!("núcleo {a}×{b}, alto {}", if self.plates % 3 == 0 { format!("{} ladrillos", self.plates / 3) } else { format!("{} placas", self.plates) });
        }
        format!("{kind} {a}×{b}")
    }
}

/// Color de una pieza (RGB)
pub type BrickColor = [u8; 3];

/// Una pieza estándar puesta en la rejilla
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrickPiece {
    /// Número de la pieza, único en el modelo (interior y cáscara comparten la cuenta)
    pub id: u32,
    /// Forma
    pub shape: BrickShape,
    /// Celda de la esquina mínima, ya girada
    pub cell: CellPos,
    /// Cuartos de vuelta alrededor de Y (0–3)
    pub turns: u8,
    /// Color, si ya se eligió
    pub color: Option<BrickColor>,
    /// Fijada a mano: no se regenera
    pub locked: bool,
}

impl BrickPiece {
    /// Botones que ocupa en X y Z, con el giro aplicado
    pub fn footprint(&self) -> [u32; 2] {
        let [x, z] = self.shape.studs;
        if self.turns % 2 == 0 { [x, z] } else { [z, x] }
    }

    /// Todas las celdas que ocupa (caja completa; la esquina en L ocupa menos, ver L1)
    pub fn cells(&self) -> impl Iterator<Item = CellPos> + '_ {
        let [fx, fz] = self.footprint();
        let [cx, cy, cz] = self.cell;
        (0..self.shape.plates as i32).flat_map(move |y| (0..fz as i32).flat_map(move |z| (0..fx as i32).map(move |x| [cx + x, cy + y, cz + z])))
    }

    /// Capa de placas sobre la que apoya lo que se le ponga encima
    pub fn top(&self) -> i32 {
        self.cell[1] + self.shape.plates as i32
    }
}

/// Una pieza a medida de la cáscara: por fuera la forma real, por dentro los encajes
#[derive(Debug, Clone)]
pub struct ShellPiece {
    /// Número de la pieza, único en el modelo
    pub id: u32,
    /// Celdas de borde que cubre
    pub cells: Vec<CellPos>,
    /// La pieza lista para imprimir, en su lugar del modelo (mm)
    pub mesh: Mesh,
    /// Color, si ya se eligió
    pub color: Option<BrickColor>,
    /// Fijada a mano: no se regenera
    pub locked: bool,
}

/// El modelo armado completo
#[derive(Debug, Clone)]
pub struct BrickModel {
    /// La rejilla de la que salió
    pub grid: BrickGrid,
    /// Piezas estándar del interior
    pub interior: Vec<BrickPiece>,
    /// Piezas a medida de la cáscara
    pub shell: Vec<ShellPiece>,
}

// ═══════════════════════════════════════════════════════════════════════════
// ENCAJE
// ═══════════════════════════════════════════════════════════════════════════

/// Cuánto aprieta el encaje
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrickGrip {
    /// Para armar y desarmar muchas veces
    Soft,
    /// Agarre de siempre
    #[default]
    Normal,
    /// Para exhibir: cuesta más separar
    Firm,
}

/// Tolerancias del encaje para una impresora y un material. Todas en mm del
/// sistema que sea: no se agrandan con el tamaño de los ladrillos,
/// porque el error de la impresora no crece con la pieza.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrickFit {
    /// Holgura medida con la tira de prueba: lo que se agranda (en diámetro) el
    /// hueco donde entra el botón. Negativa aprieta.
    pub stud_clearance: Real,
    /// Lo que salen más chicos los agujeros (en diámetro); se suma a cada hueco
    pub hole_comp: Real,
    /// Lo que salen más anchos los contornos (por lado); se resta a paredes y botones
    pub contour_comp: Real,
    /// Bisel en la base para el ensanche de la primera capa (0 = sin bisel)
    pub base_chamfer: Real,
    /// Botón hueco y tubo ranurado, que ceden y perdonan error
    pub forgiving: bool,
    /// Cuánto aprieta
    pub grip: BrickGrip,
    /// Holgura de más, en diámetro, de los huecos redondos de la cáscara (ceden menos que
    /// el hueco de paredes finas de un ladrillo). Se mide con la tira de huecos redondos
    #[serde(default = "default_round_extra")]
    pub round_extra: Real,
}

fn default_round_extra() -> Real {
    0.05
}

impl Default for BrickFit {
    fn default() -> Self {
        Self::fdm()
    }
}

impl BrickFit {
    /// Punto de partida para filamento, antes de medir
    pub fn fdm() -> Self {
        Self { stud_clearance: 0.1, hole_comp: 0.1, contour_comp: 0.0, base_chamfer: 0.3, forgiving: false, grip: BrickGrip::Normal, round_extra: 0.05 }
    }

    /// Punto de partida para resina, antes de medir
    pub fn resin() -> Self {
        Self { stud_clearance: 0.05, hole_comp: 0.0, contour_comp: 0.0, base_chamfer: 0.0, forgiving: false, grip: BrickGrip::Normal, round_extra: 0.03 }
    }

    /// Lo que mueve la holgura cada nivel de agarre (mm en diámetro)
    pub fn grip_offset(grip: BrickGrip) -> Real {
        match grip {
            BrickGrip::Soft => 0.05,
            BrickGrip::Normal => 0.0,
            BrickGrip::Firm => -0.05,
        }
    }

    /// Diámetro real del botón que se imprime
    pub fn stud_diameter(&self, system: &BrickSystem) -> Real {
        system.stud_diameter - 2.0 * self.contour_comp
    }

    /// Lo que hay que sumar al diámetro nominal de un hueco donde entra un botón
    pub fn socket_extra(&self) -> Real {
        self.stud_clearance + self.hole_comp + Self::grip_offset(self.grip)
    }

    /// Lo que hay que sumar al diámetro nominal de un hueco redondo ciego de la cáscara
    pub fn round_socket_extra(&self) -> Real {
        self.socket_extra() + self.round_extra
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_index_roundtrip() {
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0, 0.0, 0.0], [3, 4, 5]);
        for i in 0..g.cells.len() {
            assert_eq!(g.index(g.pos(i)), Some(i));
        }
        assert_eq!(g.get([-1, 0, 0]), CellState::Outside);
        g.set([2, 3, 4], CellState::Inside);
        g.set([9, 9, 9], CellState::Inside);
        assert_eq!(g.count(CellState::Inside), 1);
        assert_eq!(g.cells_in(CellState::Inside).next(), Some([2, 3, 4]));
        let c = g.cell_center([1, 1, 1]);
        assert!((c.x() - 12.0).abs() < 1e-12 && (c.y() - 4.8).abs() < 1e-12 && (c.z() - 12.0).abs() < 1e-12);
    }

    #[test]
    fn piece_cells_follow_turns() {
        let p = BrickPiece { id: 1, shape: BrickShape::block(2, 4, 3), cell: [1, 0, 1], turns: 1, color: None, locked: false };
        assert_eq!(p.footprint(), [4, 2]);
        assert_eq!(p.cells().count(), 24);
        assert!(p.cells().any(|c| c == [4, 2, 2]));
        assert_eq!(p.top(), 3);
        assert_eq!(p.shape.label(), "ladrillo 2×4");
    }

    #[test]
    fn grip_moves_the_socket() {
        let mut f = BrickFit::fdm();
        let normal = f.socket_extra();
        f.grip = BrickGrip::Firm;
        assert!(f.socket_extra() < normal);
        f.grip = BrickGrip::Soft;
        assert!(f.socket_extra() > normal);
    }
}
