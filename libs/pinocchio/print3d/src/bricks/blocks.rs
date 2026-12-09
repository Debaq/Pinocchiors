//! Modo «de bloques»: todo el modelo con piezas de catálogo, sin cáscara a medida
//!
//! El modelo se **aproxima**: cada celda de la rejilla se llena entera o se deja vacía.
//! Así ninguna pieza es más chica que una placa 1×1 y el armado se ve hecho de bloques.
//!
//! # Regla de llenado
//!
//! - Celda sin superficie: llena si su centro está dentro del modelo.
//! - Celda que la superficie atraviesa: llena si el modelo ocupa al menos
//!   [`BlocksConfig::min_fill`] de su volumen.
//! - **Partes finas** (orejas, aletas, colas): una celda con menos llenado se conserva
//!   igual si ocupa al menos [`BlocksConfig::thin_fill`] y no tiene ninguna celda llena
//!   alrededor (ni en diagonal): es una lámina más fina que una celda, que si no
//!   desaparecería entera. Las celdas a medio llenar que la unen al cuerpo también.
//!
//! # Limpieza
//!
//! Después se quitan las **migas**: grupos sueltos de pocas celdas y placas que no
//! tienen nada arriba ni abajo donde agarrarse (los botones solo unen en vertical).

use std::collections::{HashMap, HashSet, VecDeque};

use pinocchio_math::Real;
use serde::{Deserialize, Serialize};

use super::types::{BrickGrid, BrickKind, BrickPiece, BrickShape, CellPos, CellState};

/// Cómo se decide qué celdas se llenan en el modo «de bloques»
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BlocksConfig {
    /// Llenado mínimo de una celda de la superficie para que lleve pieza (0..1)
    pub min_fill: Real,
    /// Llenado mínimo de una celda de una parte fina para conservarla (0..1)
    pub thin_fill: Real,
    /// Grupos sueltos de menos celdas que esto se quitan
    pub min_group: usize,
    /// Pone pendientes en los escalones para que las curvas no se vean como escalera
    pub slopes: bool,
    /// Solo ladrillos de alto completo: la forma se ajusta a pisos de un ladrillo (3 placas)
    /// y no se usan placas. Da muchas menos piezas
    pub bricks_only: bool,
    /// Rellena el centro con piezas propias grandes (núcleos) en vez de muchos ladrillos
    pub core: bool,
    /// Une ladrillos vecinos del mismo color en piezas grandes de hasta este lado (en botones).
    /// Menos de 2 = no unir: cada ladrillo es una pieza
    pub fuse_studs: u32,
    /// Los costados de las piezas unidas llevan botones de adorno y líneas de junta, como placas
    /// puestas de lado
    pub side_look: bool,
    /// El reparto de piezas queda igual a los dos lados del plano del medio (a lo ancho, X). Solo
    /// sirve si el modelo y la rejilla ya son simétricos; si no, se reparte normal
    pub symmetric: bool,
}

impl Default for BlocksConfig {
    fn default() -> Self {
        Self { min_fill: 0.5, thin_fill: 0.18, min_group: 6, slopes: true, bricks_only: true, core: true, fuse_studs: 16, side_look: true, symmetric: false }
    }
}

/// Lo que hizo [`block_grid`]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlocksReport {
    /// Celdas con pieza
    pub filled: usize,
    /// Celdas de partes finas que se conservaron
    pub thin_kept: usize,
    /// Núcleos (piezas propias grandes del centro)
    #[serde(default)]
    pub cores: usize,
    /// Pendientes puestas en los escalones
    #[serde(default)]
    pub slopes: usize,
    /// Escalones donde cabía una pendiente
    #[serde(default)]
    pub slope_spots: usize,
    /// Celdas quitadas por ser migas
    pub crumbs: usize,
    /// Piezas unidas (varios ladrillos impresos como una sola)
    #[serde(default)]
    pub fused: usize,
    /// Ladrillos que quedaron dentro de piezas unidas
    #[serde(default)]
    pub fused_bricks: usize,
}

/// Pasos que crece una parte fina hacia el cuerpo para quedar unida
const THIN_REACH: usize = 2;
const SIDES: [CellPos; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

fn add(c: CellPos, d: CellPos) -> CellPos {
    [c[0] + d[0], c[1] + d[1], c[2] + d[2]]
}

/// La rejilla de bloques a partir de la rejilla con borde (de [`super::voxel::voxelize_fill`]):
/// las celdas quedan `Inside` (lleva pieza) u `Outside`
pub fn block_grid(border: &BrickGrid, fills: &[f32], cfg: &BlocksConfig) -> (BrickGrid, BlocksReport) {
    let mut grid = border.clone();
    let mut report = BlocksReport::default();
    let fill = |c: CellPos| border.index(c).map_or(0.0, |i| fills[i] as Real);
    // lo que queda lleno con la regla simple
    let solid = |c: CellPos| match border.get(c) {
        CellState::Inside => true,
        CellState::Border => fill(c) >= cfg.min_fill,
        CellState::Outside => false,
    };
    for i in 0..grid.cells.len() {
        let c = border.pos(i);
        grid.cells[i] = if solid(c) { CellState::Inside } else { CellState::Outside };
    }
    // partes finas: celdas a medio llenar sin nada sólido alrededor (ni en diagonal)…
    let candidate = |c: CellPos| border.get(c) == CellState::Border && fill(c) >= cfg.thin_fill && !solid(c);
    let mut thin: HashSet<CellPos> = HashSet::new();
    for i in 0..grid.cells.len() {
        let c = border.pos(i);
        if !candidate(c) {
            continue;
        }
        let near_solid = (-1..=1).any(|dx| (-1..=1).any(|dy| (-1..=1).any(|dz| solid([c[0] + dx, c[1] + dy, c[2] + dz]))));
        if !near_solid {
            thin.insert(c);
        }
    }
    // …y las que las unen al cuerpo (dos pasos), para que la parte fina no quede flotando
    for _ in 0..THIN_REACH {
        let mut grow: Vec<CellPos> = Vec::new();
        for &c in &thin {
            for d in SIDES {
                let n = add(c, d);
                if candidate(n) && !thin.contains(&n) {
                    grow.push(n);
                }
            }
        }
        if grow.is_empty() {
            break;
        }
        thin.extend(grow);
    }
    report.thin_kept = thin.len();
    for c in thin {
        grid.set(c, CellState::Inside);
    }
    if cfg.bricks_only {
        let (snapped, thick) = snap_to_bricks(&grid);
        grid = snapped;
        report.thin_kept += thick;
    }
    report.crumbs = clean_grid(&mut grid, cfg.min_group);
    report.filled = grid.count(CellState::Inside);
    (grid, report)
}

/// Capa de placas más baja con celdas llenas (desde ahí se cuentan los pisos de ladrillo)
fn base_layer(grid: &BrickGrid) -> Option<i32> {
    grid.cells_in(CellState::Inside).map(|c| c[1]).min()
}

/// Ajusta la rejilla a pisos de un ladrillo (3 placas) contados desde la base: cada columna de un
/// piso queda entera llena si tenía 2 o 3 placas llenas, y vacía si no. Una placa sola sin nada
/// arriba ni abajo (una lámina fina) se engruesa a ladrillo para no perderla.
/// Devuelve la rejilla (un poco más alta si hace falta) y cuántas láminas engrosó
fn snap_to_bricks(grid: &BrickGrid) -> (BrickGrid, usize) {
    let Some(y0) = base_layer(grid) else { return (grid.clone(), 0) };
    let inside = |c: CellPos| grid.get(c) == CellState::Inside;
    let floors = (grid.size[1] as i32 - y0 + 2) / 3;
    let mut out = BrickGrid::new(grid.system, grid.origin, [grid.size[0], (y0 + floors * 3) as usize, grid.size[2]]);
    let mut thick = 0;
    for f in 0..floors {
        let y = y0 + f * 3;
        for z in 0..grid.size[2] as i32 {
            for x in 0..grid.size[0] as i32 {
                let n = (0..3).filter(|&k| inside([x, y + k, z])).count();
                let lone = n == 1 && !inside([x, y - 1, z]) && !inside([x, y + 3, z]);
                if n >= 2 || lone {
                    thick += lone as usize;
                    for k in 0..3 {
                        out.set([x, y + k, z], CellState::Inside);
                    }
                }
            }
        }
    }
    (out, thick)
}

/// Núcleos: piezas propias grandes que llenan el centro del modelo, donde no se ve.
///
/// El centro son los ladrillos (columna de 3 placas, contadas desde la base) rodeados de
/// lleno por los 8 lados de su piso y con lleno arriba; abajo también, salvo en el piso de la
/// base. Se sacan cajas lo más grandes posible, de hasta `max_studs` de lado y `max_bricks`
/// de alto, y al menos 2 × 2 botones y 6 ladrillos de volumen. No pisa `taken`.
/// Cada núcleo sale como un bloque con botones arriba y encaje abajo, con `id` 0
pub fn plan_core(grid: &BrickGrid, taken: &HashSet<CellPos>, max_studs: i32, max_bricks: i32) -> Vec<BrickPiece> {
    let Some(y0) = base_layer(grid) else { return Vec::new() };
    let inside = |c: CellPos| grid.get(c) == CellState::Inside;
    // en coordenadas de ladrillo [x, piso, z]
    let full = |b: [i32; 3]| (0..3).all(|k| inside([b[0], y0 + b[1] * 3 + k, b[2]]));
    let floors = (grid.size[1] as i32 - y0) / 3;
    let mut free: HashSet<[i32; 3]> = HashSet::new();
    for f in 0..floors {
        for z in 0..grid.size[2] as i32 {
            for x in 0..grid.size[0] as i32 {
                let b = [x, f, z];
                let around = (-1..=1).all(|dx| (-1..=1).all(|dz| full([x + dx, f, z + dz])));
                let hidden = around && full([x, f + 1, z]) && (f == 0 || full([x, f - 1, z]));
                if hidden && (0..3).all(|k| !taken.contains(&[x, y0 + f * 3 + k, z])) {
                    free.insert(b);
                }
            }
        }
    }
    let max = [max_studs.max(2), max_bricks.max(1), max_studs.max(2)];
    // la caja más grande que sale de `seed` como esquina mínima, probando en qué orden crecer
    let grow = |seed: [i32; 3], free: &HashSet<[i32; 3]>| -> [i32; 3] {
        let mut best = [1, 1, 1];
        for order in [[0, 2, 1], [2, 0, 1], [0, 1, 2], [2, 1, 0], [1, 0, 2], [1, 2, 0]] {
            let mut size = [1, 1, 1];
            for _ in 0..2 {
                for a in order {
                    'axis: while size[a] < max[a] {
                        // la tajada nueva entera debe estar libre
                        let mut lo = seed;
                        lo[a] += size[a];
                        let mut dim = size;
                        dim[a] = 1;
                        for i in 0..dim[0] {
                            for j in 0..dim[1] {
                                for k in 0..dim[2] {
                                    if !free.contains(&[lo[0] + i, lo[1] + j, lo[2] + k]) {
                                        break 'axis;
                                    }
                                }
                            }
                        }
                        size[a] += 1;
                    }
                }
            }
            if size[0] * size[1] * size[2] > best[0] * best[1] * best[2] {
                best = size;
            }
        }
        best
    };
    let mut out = Vec::new();
    loop {
        let mut seeds: Vec<[i32; 3]> = free.iter().copied().collect();
        seeds.sort_unstable_by_key(|b| (b[1], b[2], b[0]));
        let mut pick: Option<([i32; 3], [i32; 3])> = None;
        for seed in seeds {
            let size = grow(seed, &free);
            if size[0] >= 2 && size[2] >= 2 && size[0] * size[1] * size[2] >= 6 && pick.is_none_or(|(_, s)| size[0] * size[1] * size[2] > s[0] * s[1] * s[2]) {
                pick = Some((seed, size));
            }
        }
        let Some((seed, size)) = pick else { break };
        for i in 0..size[0] {
            for j in 0..size[1] {
                for k in 0..size[2] {
                    free.remove(&[seed[0] + i, seed[1] + j, seed[2] + k]);
                }
            }
        }
        out.push(BrickPiece { id: 0, shape: BrickShape::block(size[0] as u32, size[2] as u32, size[1] as u32 * 3), cell: [seed[0], y0 + seed[1] * 3, seed[2]], turns: 0, color: None, locked: false });
    }
    out
}

/// Zona de color de cada celda llena: la del color a la vista más cercano, pasando por lo lleno.
/// Así un ladrillo puede tomar las placas de detrás de la superficie sin juntar dos colores
pub fn spread_zones(grid: &BrickGrid, cell_colors: &HashMap<CellPos, usize>) -> HashMap<CellPos, u16> {
    let mut zones: HashMap<CellPos, u16> = cell_colors.iter().map(|(&c, &i)| (c, i as u16 + 1)).collect();
    let mut seeds: Vec<CellPos> = zones.keys().copied().collect();
    seeds.sort_unstable();
    let mut queue: VecDeque<CellPos> = seeds.into();
    while let Some(c) = queue.pop_front() {
        let z = zones[&c];
        for d in [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]] {
            let n = [c[0] + d[0], c[1] + d[1], c[2] + d[2]];
            if grid.get(n) == CellState::Inside && !zones.contains_key(&n) {
                zones.insert(n, z);
                queue.push_back(n);
            }
        }
    }
    zones
}

/// Quita migas: grupos sueltos de menos de `min_group` celdas (se conserva siempre el
/// mayor) y placas sin nada arriba ni abajo. Devuelve cuántas celdas quitó
pub fn clean_grid(grid: &mut BrickGrid, min_group: usize) -> usize {
    let mut removed = 0;
    loop {
        let mut changed = 0;
        // placas flotantes: grupo de una capa (vecinas por los lados) sin nada arriba ni abajo
        let mut seen: HashSet<CellPos> = HashSet::new();
        let cells: Vec<CellPos> = grid.cells_in(CellState::Inside).collect();
        let total = cells.len();
        for &start in &cells {
            if !seen.insert(start) {
                continue;
            }
            let mut group = vec![start];
            let mut queue = VecDeque::from([start]);
            let mut anchored = false;
            while let Some(c) = queue.pop_front() {
                anchored |= grid.get(add(c, [0, 1, 0])) == CellState::Inside || grid.get(add(c, [0, -1, 0])) == CellState::Inside;
                for d in [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]] {
                    let n = add(c, d);
                    if grid.get(n) == CellState::Inside && seen.insert(n) {
                        group.push(n);
                        queue.push_back(n);
                    }
                }
            }
            // un modelo de una sola capa es válido: no se borra entero
            if !anchored && group.len() < total {
                group.iter().for_each(|&c| grid.set(c, CellState::Outside));
                changed += group.len();
            }
        }
        // grupos sueltos chicos
        let cells: Vec<CellPos> = grid.cells_in(CellState::Inside).collect();
        let mut seen: HashSet<CellPos> = HashSet::new();
        let mut groups: Vec<Vec<CellPos>> = Vec::new();
        for &start in &cells {
            if !seen.insert(start) {
                continue;
            }
            let mut group = vec![start];
            let mut queue = VecDeque::from([start]);
            while let Some(c) = queue.pop_front() {
                for d in SIDES {
                    let n = add(c, d);
                    if grid.get(n) == CellState::Inside && seen.insert(n) {
                        group.push(n);
                        queue.push_back(n);
                    }
                }
            }
            groups.push(group);
        }
        let biggest = groups.iter().map(Vec::len).max().unwrap_or(0);
        for g in groups.iter().filter(|g| g.len() < min_group && g.len() < biggest) {
            g.iter().for_each(|&c| grid.set(c, CellState::Outside));
            changed += g.len();
        }
        removed += changed;
        if changed == 0 {
            return removed;
        }
    }
}

/// Celdas con pieza que se ven desde afuera (tienen una cara hacia el vacío)
pub fn exposed_cells(grid: &BrickGrid) -> Vec<CellPos> {
    grid.cells_in(CellState::Inside).filter(|&c| SIDES.iter().any(|&d| grid.get(add(c, d)) != CellState::Inside)).collect()
}

/// Pendientes para los escalones de la rejilla: donde la superficie sube un ladrillo de alto,
/// el ladrillo de la orilla se cambia por una pendiente que baja hacia afuera.
///
/// Cada pendiente ocupa dos filas de celdas y 3 placas: la fila alta queda bajo el escalón
/// (lleva los botones que lo sostienen) y la baja queda al aire. No junta dos `zones`
/// (colores) ni pisa las celdas de `taken`. Las piezas salen con `id` 0: lo pone quien llama
pub fn plan_slopes(grid: &BrickGrid, zones: &HashMap<CellPos, u16>, taken: &HashSet<CellPos>) -> Vec<BrickPiece> {
    let inside = |c: CellPos| grid.get(c) == CellState::Inside;
    let zone = |c: CellPos| zones.get(&c).copied().unwrap_or(0);
    // (dirección, giro): hacia dónde baja
    const DIRS: [([i32; 2], u8); 4] = [([1, 0], 0), ([-1, 0], 2), ([0, 1], 3), ([0, -1], 1)];
    let mut used: HashSet<CellPos> = taken.clone();
    let mut cells: Vec<CellPos> = grid.cells_in(CellState::Inside).collect();
    cells.sort_unstable_by_key(|c| (c[1], c[2], c[0]));
    let cells_of = |low: CellPos, d: [i32; 2]| -> [CellPos; 6] { std::array::from_fn(|k| if k < 3 { [low[0], low[1] + k as i32, low[2]] } else { [low[0] - d[0], low[1] + k as i32 - 3, low[2] - d[1]] }) };
    let fits = |low: CellPos, d: [i32; 2], used: &HashSet<CellPos>| -> bool {
        let [x, y, z] = low;
        let all = cells_of(low, d);
        all.iter().all(|&c| inside(c) && !used.contains(&c) && zone(c) == zone(low))
            && !inside([x, y + 3, z])
            && inside([x - d[0], y + 3, z - d[1]])
            && !inside([x + d[0], y + 1, z + d[1]])
            && !inside([x + d[0], y + 2, z + d[1]])
    };
    let mut out = Vec::new();
    for &low in &cells {
        for (d, turns) in DIRS {
            if !fits(low, d, &used) {
                continue;
            }
            used.extend(cells_of(low, d));
            // de 2 de ancho si la celda de al lado hace el mismo escalón
            let side = [low[0] + d[1].abs(), low[1], low[2] + d[0].abs()];
            let wide = fits(side, d, &used);
            if wide {
                used.extend(cells_of(side, d));
            }
            let cell = [low[0] - d[0].max(0), low[1], low[2] - d[1].max(0)];
            out.push(BrickPiece { id: 0, shape: BrickShape { kind: BrickKind::Slope, studs: [2, if wide { 2 } else { 1 }], plates: 3 }, cell, turns, color: None, locked: false });
            break;
        }
    }
    out
}

/// Color (índice de la paleta) de cada celda a la vista de la rejilla de bloques.
/// `border_colors` son los de la rejilla con borde ([`super::colors::cell_colors_with`]);
/// una celda a la vista sin color propio toma el de la celda con color más cercana
pub fn block_colors(grid: &BrickGrid, border_colors: &HashMap<CellPos, usize>) -> HashMap<CellPos, usize> {
    let mut out: HashMap<CellPos, usize> = HashMap::new();
    if border_colors.is_empty() {
        return out;
    }
    let exposed = exposed_cells(grid);
    let want: HashSet<CellPos> = exposed.iter().copied().collect();
    // se propaga desde todas las celdas con color, por vecinas de 26, hasta cubrir las que se ven
    let mut known: HashMap<CellPos, usize> = border_colors.clone();
    let mut seeds: Vec<CellPos> = known.keys().copied().collect();
    seeds.sort_unstable();
    let mut queue: VecDeque<(CellPos, u8)> = seeds.into_iter().map(|c| (c, 0)).collect();
    let mut missing = want.iter().filter(|c| !known.contains_key(*c)).count();
    while let Some((c, depth)) = queue.pop_front() {
        if missing == 0 || depth >= 6 {
            break;
        }
        let color = known[&c];
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let n = [c[0] + dx, c[1] + dy, c[2] + dz];
                    if !known.contains_key(&n) && (want.contains(&n) || grid.index(n).is_some()) {
                        known.insert(n, color);
                        missing -= want.contains(&n) as usize;
                        queue.push_back((n, depth + 1));
                    }
                }
            }
        }
    }
    for c in exposed {
        if let Some(&i) = known.get(&c) {
            out.insert(c, i);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::system::BrickSystem;

    fn grid(size: [usize; 3]) -> (BrickGrid, Vec<f32>) {
        let g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], size);
        let n = g.cells.len();
        (g, vec![0.0; n])
    }

    #[test]
    fn border_fills_by_volume() {
        let (mut g, mut f) = grid([4, 3, 1]);
        // (la columna a medio llenar tiene sólido al lado: no es una parte fina)
        for x in 0..4 {
            for y in 0..3 {
                g.set([x, y, 0], if x < 2 { CellState::Inside } else { CellState::Border });
            }
        }
        for y in 0..3 {
            let (a, b) = (g.index([2, y, 0]).unwrap(), g.index([3, y, 0]).unwrap());
            f[a] = 0.7;
            f[b] = 0.3;
        }
        let (b, r) = block_grid(&g, &f, &BlocksConfig::default());
        assert_eq!(b.get([2, 1, 0]), CellState::Inside);
        assert_eq!(b.get([3, 1, 0]), CellState::Outside);
        assert_eq!((r.filled, r.thin_kept, b.count(CellState::Border)), (9, 0, 0));
    }

    #[test]
    fn thin_sheet_is_kept() {
        // una lámina de una celda de ancho, llena al 30 %, pegada a un bloque
        let (mut g, mut f) = grid([5, 8, 5]);
        for x in 0..5 {
            for y in 0..3 {
                for z in 0..5 {
                    g.set([x, y, z], CellState::Inside);
                }
            }
        }
        for x in 0..5 {
            for y in 3..8 {
                g.set([x, y, 2], CellState::Border);
                let i = g.index([x, y, 2]).unwrap();
                f[i] = 0.3;
            }
        }
        let (b, r) = block_grid(&g, &f, &BlocksConfig::default());
        // todas: las de arriba por finas y las dos filas de abajo por unirlas al bloque
        assert_eq!(r.thin_kept, 25);
        assert_eq!(b.get([2, 7, 2]), CellState::Inside);
        assert_eq!(b.get([2, 3, 2]), CellState::Inside);
    }

    #[test]
    fn crumbs_are_removed() {
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [8, 6, 3]);
        for x in 0..4 {
            for y in 0..6 {
                for z in 0..3 {
                    g.set([x, y, z], CellState::Inside);
                }
            }
        }
        // una placa suelta al lado, a media altura: no tiene dónde agarrarse
        g.set([4, 3, 1], CellState::Inside);
        g.set([5, 3, 1], CellState::Inside);
        // un grupito aparte
        g.set([7, 0, 0], CellState::Inside);
        g.set([7, 1, 0], CellState::Inside);
        let removed = clean_grid(&mut g, 6);
        // la placa del costado se queda: sale del cuerpo en su misma capa
        assert_eq!(removed, 2);
        assert_eq!(g.count(CellState::Inside), 74);
    }

    #[test]
    fn exposed_cells_take_nearby_color() {
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [3, 3, 3]);
        for i in 0..27 {
            let c = g.pos(i);
            g.set(c, CellState::Inside);
        }
        let colors = HashMap::from([([0, 0, 0], 1usize), ([2, 2, 2], 0usize)]);
        let out = block_colors(&g, &colors);
        assert_eq!(out.len(), 26); // todas menos la del centro
        assert_eq!(out[&[0, 1, 0]], 1);
        assert_eq!(out[&[2, 1, 2]], 0);
    }

    #[test]
    fn slopes_go_on_steps() {
        // Escalera: base de 3 de largo y 3 placas, y encima un bloque sobre la mitad de -X
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [3, 6, 2]);
        for z in 0..2 {
            for y in 0..6 {
                for x in 0..3 {
                    if y < 3 || x < 2 {
                        g.set([x, y, z], CellState::Inside);
                    }
                }
            }
        }
        let s = plan_slopes(&g, &HashMap::new(), &HashSet::new());
        assert_eq!(s.len(), 1, "{s:?}");
        let p = &s[0];
        assert_eq!((p.shape.kind, p.shape.studs, p.turns, p.cell), (BrickKind::Slope, [2, 2], 0, [1, 0, 0]));
        // con otro color en la fila baja no se pone
        let zones: HashMap<CellPos, u16> = (0..2).map(|z| ([2, 0, z], 5)).collect();
        assert!(plan_slopes(&g, &zones, &HashSet::new()).is_empty());
        // un bloque liso no lleva pendientes
        let mut flat = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [4, 3, 2]);
        for c in [[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0], [0, 2, 0], [1, 2, 0]] {
            flat.set(c, CellState::Inside);
        }
        assert!(plan_slopes(&flat, &HashMap::new(), &HashSet::new()).is_empty());
    }

    #[test]
    fn bricks_only_snaps_floors_and_core_fills_the_middle() {
        // caja de 8 × 8 botones y 13 placas: queda en 4 pisos (la placa suelta de arriba se va)
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [8, 13, 8]);
        for i in 0..g.cells.len() {
            g.cells[i] = CellState::Inside;
        }
        let (s, thick) = snap_to_bricks(&g);
        assert_eq!((s.count(CellState::Inside), thick), (8 * 8 * 12, 0));
        // el centro: 6 × 6 botones, pisos 0 a 2 (el de arriba queda de techo)
        let core = plan_core(&s, &HashSet::new(), 10, 6);
        assert_eq!(core.len(), 1, "{core:?}");
        assert_eq!((core[0].shape.studs, core[0].shape.plates, core[0].cell), ([6, 6], 9, [1, 0, 1]));
        // con tope de tamaño salen varios, sin pisarse
        let small = plan_core(&s, &HashSet::new(), 4, 2);
        let cells: Vec<CellPos> = small.iter().flat_map(|p| p.cells().collect::<Vec<_>>()).collect();
        assert!(small.len() > 1 && cells.len() == cells.iter().collect::<HashSet<_>>().len());
        assert!(small.iter().all(|p| p.shape.studs[0] <= 4 && p.shape.studs[1] <= 4 && p.shape.plates <= 6));
        // una lámina de una placa se engruesa
        let mut thin = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [2, 6, 1]);
        for c in [[0, 0, 0], [0, 1, 0], [0, 2, 0], [0, 4, 0], [1, 4, 0]] {
            thin.set(c, CellState::Inside);
        }
        let (t, thick) = snap_to_bricks(&thin);
        assert_eq!((t.count(CellState::Inside), thick), (6, 1));
        // las zonas pasan hacia adentro
        let z = spread_zones(&s, &HashMap::from([([0, 0, 0], 2usize)]));
        assert!(z.len() == s.count(CellState::Inside) && z.values().all(|&v| v == 3));
    }
}
