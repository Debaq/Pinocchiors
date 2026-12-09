//! El camino completo de un modelo de ladrillos, en dos tiempos
//!
//! - [`plan_bricks`]: rejilla, interior, reparto de la cáscara, colores y orden
//!   de armado. No hace booleanas: sirve para la vista previa mientras el
//!   usuario mueve ajustes.
//! - [`build_bricks`]: le da forma a las piezas de la cáscara. Es lo lento.
//!
//! Piezas fijadas a mano: las del interior van en `layout.locked` y las de la
//! cáscara en `shell_locked`; las dos conservan su número entre replanteos. Si
//! se retocaron, `retouched` dice de dónde saca la app su malla (la malla no se
//! guarda aquí) y se pasa a [`build_bricks_with`].

use std::collections::{HashMap, HashSet};

use pinocchio_math::Real;
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::blocks::{BlocksConfig, BlocksReport, block_colors, block_grid, plan_core, plan_slopes, spread_zones};
use super::colors::{BrickPalette, ColorOverrides, PieceColor, SurfaceColors, apply_colors_with, cell_colors_with, color_shell_with};
use super::layout::{LayoutConfig, LayoutReport, layout_interior};
use super::fuse::{Lump, fuse_pieces, lump_mesh, plan_sides};
use super::shell::{LockedShell, ShellConfig, ShellDraft, ShellPlan, ShellReport, assembly_order, build_shell_with, plan_shell_locked, prepare_grid};
use super::types::{BrickColor, BrickFit, BrickGrid, BrickModel, BrickPiece, CellPos, CellState, ShellPiece};
use super::voxel::{GridConfig, GridTarget, fit_scale, voxelize, voxelize_fill};
use crate::error::Result;

/// Cómo se arma el modelo
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrickMode {
    /// De bloques: todo con piezas de catálogo, el modelo se aproxima (lo normal)
    #[default]
    Blocks,
    /// Forma exacta: interior de ladrillos y cáscara de piezas a medida
    Exact,
}

/// Todos los ajustes de un modelo de ladrillos: lo que se guarda en el proyecto
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BrickJob {
    /// De bloques (piezas de catálogo) o forma exacta (cáscara a medida)
    pub mode: BrickMode,
    /// Modo de bloques: qué celdas se llenan
    pub blocks: BlocksConfig,
    /// Rejilla: tamaño del sistema y corrimiento
    pub grid: GridConfig,
    /// Interior: piezas disponibles, hueco, piezas fijadas
    pub layout: LayoutConfig,
    /// Cáscara: tamaño de pieza, juntas
    pub shell: ShellConfig,
    /// Encaje medido para la impresora y el material
    pub fit: BrickFit,
    /// Colores disponibles; vacía = sin colores
    pub palette: BrickPalette,
    /// Lo pintado a mano
    pub overrides: ColorOverrides,
    /// Color de los ladrillos del interior (no se ven)
    pub interior_color: BrickColor,
    /// Piezas de la cáscara fijadas a mano: se respetan tal cual en cada replanteo
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shell_locked: Vec<LockedShell>,
    /// Piezas retocadas a mano (del interior o de la cáscara, fijadas): de dónde saca su malla la app
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retouched: Vec<Retouched>,
}

/// Una pieza retocada a mano: su número y dónde vive su malla. `source` es una
/// referencia que entiende solo la app (p. ej. la pestaña de Diseñar donde se retocó).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retouched {
    pub id: u32,
    pub source: u64,
}

impl Default for BrickJob {
    fn default() -> Self {
        Self {
            mode: BrickMode::default(),
            blocks: BlocksConfig::default(),
            grid: GridConfig::default(),
            layout: LayoutConfig::default(),
            shell: ShellConfig::default(),
            fit: BrickFit::default(),
            palette: BrickPalette { colors: Vec::new() },
            overrides: ColorOverrides::default(),
            interior_color: [160, 160, 160],
            shell_locked: Vec::new(),
            retouched: Vec::new(),
        }
    }
}

/// El modelo repartido en piezas, antes de darle forma a la cáscara
#[derive(Debug, Clone)]
pub struct BrickPlanned {
    /// La rejilla ya preparada
    pub grid: BrickGrid,
    /// Ladrillos estándar del interior
    pub interior: Vec<BrickPiece>,
    /// Informe del interior (trabado, estabilidad, cuenta de piezas)
    pub layout: LayoutReport,
    /// Reparto de la cáscara
    pub plan: ShellPlan,
    /// Color de cada celda de borde (índice de la paleta); vacío sin colores
    pub cell_colors: HashMap<CellPos, usize>,
    /// Color de cada pieza de la cáscara
    pub piece_colors: Vec<PieceColor>,
    /// Orden de armado de todo el modelo
    pub order: Vec<u32>,
    /// Piezas fijadas (del interior y de la cáscara) que esta vez no se usaron: la
    /// rejilla cambió y ya no caben donde estaban, así que se repartieron solas
    pub stale: Vec<u32>,
    /// Modo de bloques: celdas llenas, partes finas conservadas y migas quitadas
    pub blocks: BlocksReport,
    /// Modo de bloques: piezas unidas (cada una va también en `plan.pieces`, con sus celdas)
    pub lumps: Vec<Lump>,
}

/// Las fijadas del interior que siguen cabiendo en la rejilla (todas sus celdas
/// de dentro, sin pisarse) y los números de las que no
fn usable_locked(grid: &BrickGrid, locked: &[BrickPiece]) -> (Vec<BrickPiece>, Vec<u32>) {
    let mut taken: HashSet<CellPos> = HashSet::new();
    let (mut keep, mut stale) = (Vec::new(), Vec::new());
    for p in locked {
        let cells: Vec<CellPos> = p.cells().collect();
        if !cells.is_empty() && cells.iter().all(|&c| grid.get(c) == CellState::Inside && !taken.contains(&c)) {
            taken.extend(cells);
            keep.push(BrickPiece { locked: true, ..p.clone() });
        } else {
            stale.push(p.id);
        }
    }
    (keep, stale)
}

/// Reparte el modelo en piezas. `mesh` llega ya escalada y orientada (mm, Y
/// arriba); `surface` trae el color de la superficie, si el modelo tiene.
pub fn plan_bricks(mesh: &Mesh, surface: Option<&SurfaceColors>, job: &BrickJob) -> Result<BrickPlanned> {
    if job.mode == BrickMode::Blocks {
        return plan_blocks(mesh, surface, job);
    }
    let mut grid = voxelize(mesh, &job.grid)?;
    prepare_grid(mesh, &mut grid, &job.shell)?;
    // Las fijadas que ya no caben se ignoran esta vez (se avisan) en vez de cortar todo
    let (locked, mut stale) = usable_locked(&grid, &job.layout.locked);
    let mut layout_cfg = LayoutConfig { locked, ..job.layout.clone() };
    // Ningún número de una fijada (usada o no) pasa a otra pieza: su malla retocada le caería a esa
    layout_cfg.reserved.extend(job.shell_locked.iter().map(|l| l.id).chain(stale.iter().copied()));
    let (interior, layout) = layout_interior(&grid, &layout_cfg)?;
    let cell_colors = match surface {
        Some(s) if !job.palette.colors.is_empty() => cell_colors_with(&grid, s, &job.palette, &job.overrides),
        _ => HashMap::new(),
    };
    let first_id = interior
        .iter()
        .map(|p| p.id + 1)
        .chain(job.layout.locked.iter().map(|p| p.id + 1))
        .max()
        .unwrap_or(job.layout.first_id)
        .max(job.shell.first_id);
    let shell = ShellConfig { first_id, ..job.shell };
    let plan = plan_shell_locked(mesh, &grid, &interior, &shell, &cell_colors, &job.shell_locked)?;
    let piece_colors = if cell_colors.is_empty() { Vec::new() } else { color_shell_with(&plan, &cell_colors, &job.palette, &job.overrides) };
    let order = assembly_order(&interior, &plan);
    stale.extend(plan.stale.iter().copied());
    stale.sort_unstable();
    Ok(BrickPlanned { grid, interior, layout, plan, cell_colors, piece_colors, order, stale, blocks: BlocksReport::default(), lumps: Vec::new() })
}

/// El reparto del modo «de bloques»: todas las piezas son de catálogo y van en
/// `interior`; no hay cáscara. Una pieza a la vista lleva el color de la superficie
/// (nunca junta dos colores); las que no se ven, `interior_color`.
fn plan_blocks(mesh: &Mesh, surface: Option<&SurfaceColors>, job: &BrickJob) -> Result<BrickPlanned> {
    // rejilla con todo el borde, para medir llenado y color antes de decidir
    let (border, fills) = voxelize_fill(mesh, &GridConfig { border_min_fill: 0.0, ..job.grid })?;
    let (grid, mut blocks) = block_grid(&border, &fills, &job.blocks);
    let cell_colors = match surface {
        Some(s) if !job.palette.colors.is_empty() => block_colors(&grid, &cell_colors_with(&border, s, &job.palette, &job.overrides)),
        _ => HashMap::new(),
    };
    let (locked, stale) = usable_locked(&grid, &job.layout.locked);
    let mut layout_cfg = LayoutConfig { locked, ..job.layout.clone() };
    layout_cfg.reserved.extend(stale.iter().copied());
    layout_cfg.zones = spread_zones(&grid, &cell_colors);
    // Con `bricks_only` la rejilla ya viene en pisos de ladrillo: el reparto pone ladrillos y solo usa
    // placas donde hacen falta para trabar
    layout_cfg.tall_first = job.blocks.bricks_only;
    // Núcleos: piezas propias grandes en el centro. Quedan si el armado sigue trabado
    const FIRST_TEMP: u32 = u32::MAX - 2_000_000;
    if job.blocks.core {
        let taken: HashSet<CellPos> = layout_cfg.locked.iter().flat_map(|p| p.cells().collect::<Vec<_>>()).collect();
        let core = plan_core(&grid, &taken, CORE_MAX_STUDS, CORE_MAX_BRICKS);
        if !core.is_empty() {
            let mut cfg = layout_cfg.clone();
            cfg.locked.extend(core.iter().enumerate().map(|(k, p)| BrickPiece { id: FIRST_TEMP + k as u32, ..p.clone() }));
            if layout_interior(&grid, &cfg).is_ok_and(|(_, r)| r.loose_groups == 0) {
                blocks.cores = core.len();
                layout_cfg = cfg;
            }
        }
    }
    // Pendientes en los escalones: van como piezas ya puestas y el reparto llena el resto.
    // Si con ellas el armado queda peor trabado, se hace sin ellas
    let slopes = if job.blocks.slopes {
        let taken: HashSet<CellPos> = layout_cfg.locked.iter().flat_map(|p| p.cells().collect::<Vec<_>>()).collect();
        plan_slopes(&grid, &layout_cfg.zones, &taken)
    } else {
        Vec::new()
    };
    blocks.slope_spots = slopes.len();
    let (mut interior, mut layout): (Vec<BrickPiece>, _) = layout_interior(&grid, &layout_cfg)?;
    if !slopes.is_empty() {
        const TEMP: u32 = u32::MAX - 1_000_000;
        let base = (layout.loose_groups, layout.weak.len());
        let attempt = |set: &[BrickPiece]| {
            let mut cfg = layout_cfg.clone();
            cfg.locked.extend(set.iter().enumerate().map(|(k, p)| BrickPiece { id: TEMP + k as u32, ..p.clone() }));
            layout_interior(&grid, &cfg).ok().filter(|(_, r)| r.loose_groups <= base.0 && r.weak.len() <= base.1)
        };
        // todas juntas; si no, por tandas, quedándose con las que no debilitan el armado
        let mut kept: Vec<BrickPiece> = Vec::new();
        let mut best = attempt(&slopes);
        if best.is_some() {
            kept = slopes.clone();
        } else {
            for chunk in slopes.chunks(slopes.len().div_ceil(6).max(1)) {
                let mut trial = kept.clone();
                trial.extend_from_slice(chunk);
                if let Some(r) = attempt(&trial) {
                    best = Some(r);
                    kept = trial;
                }
            }
        }
        if let Some((pieces, report)) = best {
            blocks.slopes = kept.len();
            interior = pieces;
            layout = report;
        }
    }
    if job.blocks.symmetric {
        if let Some((pieces, report)) = symmetric_layout(&grid, &layout_cfg, &interior)? {
            interior = pieces;
            layout = report;
        }
    }
    // números definitivos para núcleos y pendientes
    let mut next = interior.iter().filter(|p| p.id < FIRST_TEMP).map(|p| p.id).max().unwrap_or(0);
    for p in interior.iter_mut().filter(|p| p.id >= FIRST_TEMP) {
        next += 1;
        while layout_cfg.reserved.contains(&next) {
            next += 1;
        }
        p.id = next;
    }
    if !job.palette.colors.is_empty() {
        let rgb = |i: usize| job.palette.colors.get(i).map(|c| c.rgb);
        // Las piezas escondidas van del color que más se ve: así no se suma un color más a la lista de compra
        let mut seen_count: HashMap<usize, usize> = HashMap::new();
        for &i in cell_colors.values() {
            *seen_count.entry(i).or_default() += 1;
        }
        let hidden = seen_count.into_iter().max_by_key(|&(i, n)| (n, std::cmp::Reverse(i))).and_then(|(i, _)| rgb(i)).unwrap_or(job.interior_color);
        for p in &mut interior {
            if let Some(c) = job.overrides.pieces.get(&p.id).and_then(|&i| rgb(i)) {
                p.color = Some(c);
            } else if !(p.locked && p.color.is_some()) {
                let seen = p.cells().find_map(|c| cell_colors.get(&c).copied());
                p.color = Some(seen.and_then(rgb).unwrap_or(hidden));
            }
        }
    }
    // Piezas unidas: ladrillos vecinos del mismo color que se imprimen como una sola
    let mut plan = ShellPlan::default();
    let mut lumps: Vec<Lump> = Vec::new();
    let mut piece_colors: Vec<PieceColor> = Vec::new();
    if job.blocks.fuse_studs >= 2 {
        let max_plates = (job.blocks.fuse_studs as Real * grid.system.pitch / grid.system.plate_height).floor() as i32;
        let groups = fuse_pieces(&interior, job.blocks.fuse_studs as i32, max_plates.max(3));
        let mut gone: HashSet<usize> = HashSet::new();
        for g in groups {
            next += 1;
            while layout_cfg.reserved.contains(&next) {
                next += 1;
            }
            let color = interior[g[0]].color;
            let lump = Lump { id: next, pieces: g.iter().map(|&i| interior[i].clone()).collect(), color, sides: Vec::new() };
            if let Some(i) = color.and_then(|c| job.palette.colors.iter().position(|p| p.rgb == c)) {
                piece_colors.push(PieceColor { id: lump.id, color: i, purity: 1.0 });
            }
            plan.pieces.push(ShellDraft { id: lump.id, cells: lump.cells(), slivers: Vec::new(), locked: false });
            blocks.fused_bricks += g.len();
            gone.extend(g);
            lumps.push(lump);
        }
        blocks.fused = lumps.len();
        let mut k = 0;
        interior.retain(|_| {
            k += 1;
            !gone.contains(&(k - 1))
        });
    }
    // Costados con botones de adorno: se deciden aquí porque fijan parte del orden de armado
    let order = if job.blocks.side_look && !lumps.is_empty() {
        let singles: Vec<(u32, Vec<CellPos>)> = interior.iter().map(|p| (p.id, p.cells().collect())).collect();
        plan_sides(&mut lumps, &singles)
    } else {
        assembly_order(&interior, &plan)
    };
    Ok(BrickPlanned { grid, interior, layout, plan, cell_colors, piece_colors, order, stale, blocks, lumps })
}

/// Reparto igual a los dos lados del plano del medio (a lo ancho). Se conserva la mitad derecha, se
/// copia reflejada a la izquierda y lo que cruza el medio sin ser simétrico se reparte de nuevo;
/// lo que al final no calce se llena con placas parejas. `None` si la rejilla no es simétrica
fn symmetric_layout(grid: &BrickGrid, cfg: &LayoutConfig, pieces: &[BrickPiece]) -> Result<Option<(Vec<BrickPiece>, LayoutReport)>> {
    use super::types::{BrickKind, BrickShape};
    // El medio: entre dos columnas o por el centro de una. `t` = suma de una columna y su reflejo + 1
    let inside: Vec<CellPos> = grid.cells_in(CellState::Inside).collect();
    let (Some(lo), Some(hi)) = (inside.iter().map(|c| c[0]).min(), inside.iter().map(|c| c[0]).max()) else { return Ok(None) };
    let t = lo + hi + 1;
    let set: HashSet<CellPos> = inside.iter().copied().collect();
    // Donde un lado no tiene su reflejo (el hueco de un enganche, una pata corrida) el reparto queda libre
    let paired = |p: &BrickPiece| p.cells().all(|c| set.contains(&[t - 1 - c[0], c[1], c[2]]));
    const MIRROR: u32 = u32::MAX - 500_000;
    let mirror = |p: &BrickPiece| -> Option<BrickPiece> {
        let turns = match p.shape.kind {
            BrickKind::Block | BrickKind::Tile | BrickKind::Round => p.turns,
            // La pendiente apunta a lo largo de X con giro par: reflejada apunta al otro lado
            BrickKind::Slope | BrickKind::SlopeInverted => if p.turns % 2 == 0 { (p.turns + 2) % 4 } else { p.turns },
            BrickKind::Corner => return None,
        };
        Some(BrickPiece { cell: [t - p.cell[0] - p.footprint()[0] as i32, p.cell[1], p.cell[2]], turns, ..p.clone() })
    };
    let same = |a: &BrickPiece, b: &BrickPiece| a.shape == b.shape && a.cell == b.cell && (a.turns == b.turns || matches!(a.shape.kind, BrickKind::Block | BrickKind::Tile | BrickKind::Round) && a.footprint() == b.footprint());
    let mut current = pieces.to_vec();
    let mut serial = 0u32;
    for round in 0..6 {
        let mut keep: Vec<BrickPiece> = Vec::new();
        for p in &current {
            let Some(m) = mirror(p) else { continue };
            if !paired(p) {
                // toca una zona sin reflejo: se conserva tal cual si está entera en ella
                if p.cells().all(|c| !set.contains(&[t - 1 - c[0], c[1], c[2]])) {
                    keep.push(BrickPiece { locked: true, ..p.clone() });
                }
                continue;
            }
            if same(p, &m) {
                keep.push(BrickPiece { locked: true, ..p.clone() });
            } else if p.cell[0] > m.cell[0] && p.cell[0] * 2 >= t {
                // entera a la derecha: va ella y su reflejo
                serial += 1;
                keep.push(BrickPiece { locked: true, ..p.clone() });
                keep.push(BrickPiece { id: MIRROR + serial, locked: true, ..m });
            }
        }
        let done = keep.len() == current.len() && current.iter().all(|p| mirror(p).is_some_and(|m| current.iter().any(|q| same(q, &m))));
        if !done && round == 5 {
            // Lo que sigue sin calzar y tiene reflejo: piezas parejas, las del medio cruzándolo
            let mut taken: HashSet<CellPos> = keep.iter().flat_map(|p| p.cells().collect::<Vec<_>>()).collect();
            let mut free: Vec<CellPos> = inside.iter().copied().filter(|c| !taken.contains(c) && c[0] * 2 >= t - 1 && set.contains(&[t - 1 - c[0], c[1], c[2]])).collect();
            free.sort_by_key(|c| (c[1], c[2], c[0]));
            for c in free {
                if taken.contains(&c) {
                    continue;
                }
                let across = (t % 2 == 0 && c[0] * 2 == t) || t - 1 - c[0] == c[0];
                let (x0, wide) = if t % 2 == 0 && c[0] * 2 == t { (c[0] - 1, 2) } else { (c[0], 1) };
                'fit: for h in [3u32, 1] {
                    for n in [8u32, 6, 4, 3, 2, 1] {
                        let piece = BrickPiece { id: 0, shape: BrickShape::block(wide, n, h), cell: [x0, c[1], c[2]], turns: 0, color: None, locked: true };
                        let Some(m) = mirror(&piece) else { continue };
                        let ok = |q: &BrickPiece| q.cells().all(|k| set.contains(&k) && !taken.contains(&k));
                        if !ok(&piece) || !paired(&piece) || (!across && !ok(&m)) {
                            continue;
                        }
                        serial += 1;
                        taken.extend(piece.cells());
                        keep.push(BrickPiece { id: MIRROR + serial, ..piece });
                        if !across {
                            serial += 1;
                            taken.extend(m.cells());
                            keep.push(BrickPiece { id: MIRROR + serial, ..m });
                        }
                        break 'fit;
                    }
                }
            }
        }
        let mut next = cfg.clone();
        next.locked = keep;
        let (pieces, report) = layout_interior(grid, &next)?;
        current = pieces;
        if done || round == 5 {
            for p in &mut current {
                p.locked = false;
            }
            return Ok(Some((current, report)));
        }
    }
    Ok(None)
}

/// Qué tan bueno quedó un armado de bloques: lo que se mira para decir «está para entregar»
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct BlocksQuality {
    /// Piezas en total
    pub pieces: usize,
    /// Grupos de piezas que no quedan trabados con el resto (debe ser 0)
    pub loose_groups: usize,
    /// Piezas que cuelgan de muy pocos botones (mejor 0)
    pub weak: usize,
    /// Costuras verticales largas
    pub seams: usize,
    /// Fracción de las piezas que son placas 1×1 (mucho = armado tedioso y frágil)
    pub tiny_share: Real,
    /// Volumen del armado sobre el del modelo (1 = igual; se aleja si el tamaño es chico para la forma)
    pub volume_ratio: Real,
    /// El centro de peso cae sobre la base
    pub stable: bool,
    /// Pasa todo: trabado, estable, sin agarres débiles y con menos de un tercio de 1×1
    pub ok: bool,
}

/// Mide un armado de bloques contra su modelo (`mesh` en mm, la misma del reparto)
pub fn blocks_quality(mesh: &Mesh, planned: &BrickPlanned) -> BlocksQuality {
    let pieces = planned.interior.len() + planned.lumps.len();
    let tiny = planned.interior.iter().filter(|p| p.shape.studs == [1, 1] && p.shape.plates == 1).count();
    let cell = planned.grid.system.cell_size();
    let built = planned.grid.count(CellState::Inside) as Real * cell[0] * cell[1] * cell[2];
    let model = mesh.volume().abs();
    let mut q = BlocksQuality {
        pieces,
        loose_groups: planned.layout.loose_groups,
        weak: planned.layout.weak.len(),
        seams: planned.layout.seams,
        tiny_share: if pieces > 0 { tiny as Real / pieces as Real } else { 0.0 },
        volume_ratio: if model > 1e-9 { built / model } else { 0.0 },
        stable: planned.layout.stable,
        ok: false,
    };
    q.ok = pieces > 0 && q.loose_groups == 0 && q.weak == 0 && q.stable && q.tiny_share < 1.0 / 3.0;
    q
}

/// Un tamaño posible para un armado de bloques, medido sin repartir las piezas (es rápido)
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SizeOption {
    /// Ancho pedido en botones (el mayor de X y Z)
    pub width_studs: u32,
    /// Escala sobre el modelo que da ese ancho
    pub scale: Real,
    /// Botones en X y Z, y placas de alto, de lo que queda armado
    pub studs: [usize; 2],
    pub plates: usize,
    /// Medidas del armado (mm): X, alto, Z
    pub size_mm: [Real; 3],
    /// Celdas con pieza
    pub cells: usize,
    /// Piezas, estimadas
    pub pieces: usize,
    /// Parecido al modelo, 0..1: 1 menos la parte del volumen que sobra o falta
    pub likeness: Real,
    /// Celdas de partes finas que hubo que engrosar (a más, más se deforma)
    pub thin_kept: usize,
    /// El más chico que ya se parece bien al modelo
    pub recommended: bool,
}

/// Parecido desde el que un tamaño ya «se parece bien»
const GOOD_LIKENESS: Real = 0.85;

/// Mide el modelo armado con bloques en varios anchos, de menor a mayor, y marca el
/// recomendado: el más chico que se parece bien y no engrosa partes finas (o, si ninguno
/// llega, el que más se parece). `mesh` en mm a escala 1
pub fn size_options(mesh: &Mesh, job: &BrickJob, widths: &[u32]) -> Result<Vec<SizeOption>> {
    let mut widths: Vec<u32> = widths.iter().copied().filter(|&w| w >= 2).collect();
    widths.sort_unstable();
    widths.dedup();
    let system = &job.grid.system;
    let cell = system.cell_size();
    let mut out = Vec::with_capacity(widths.len());
    for w in widths {
        let scale = fit_scale(mesh, system, GridTarget::WidthStuds(w));
        let mut scaled = mesh.clone();
        for v in &mut scaled.vertices {
            v.position *= scale;
        }
        let (border, fills) = voxelize_fill(&scaled, &GridConfig { border_min_fill: 0.0, ..job.grid })?;
        let (grid, report) = block_grid(&border, &fills, &job.blocks);
        // volumen que sobra (celda llena que el modelo no ocupa entera) o falta (celda vacía con modelo)
        let (mut wrong, mut lo, mut hi) = (0.0, [i32::MAX; 3], [i32::MIN; 3]);
        for (i, &state) in grid.cells.iter().enumerate() {
            let filled = state == CellState::Inside;
            // la rejilla de bloques puede ser un poco más alta que la del borde
            let fill = match border.index(grid.pos(i)) {
                Some(j) if border.cells[j] == CellState::Inside => 1.0,
                Some(j) if border.cells[j] == CellState::Border => fills[j] as Real,
                _ => 0.0,
            };
            wrong += if filled { 1.0 - fill } else { fill };
            if filled {
                let c = grid.pos(i);
                for a in 0..3 {
                    lo[a] = lo[a].min(c[a]);
                    hi[a] = hi[a].max(c[a]);
                }
            }
        }
        let cells = report.filled;
        if cells == 0 {
            continue;
        }
        let model_cells = (scaled.volume().abs() / (cell[0] * cell[1] * cell[2])).max(1e-9);
        let n: [usize; 3] = std::array::from_fn(|a| (hi[a] - lo[a] + 1) as usize);
        out.push(SizeOption {
            width_studs: w,
            scale,
            studs: [n[0], n[2]],
            plates: n[1],
            size_mm: [n[0] as Real * cell[0], n[1] as Real * cell[1], n[2] as Real * cell[2]],
            cells,
            pieces: (cells as Real / if job.blocks.fuse_studs >= 2 { CELLS_PER_PIECE_FUSED } else if job.blocks.bricks_only { CELLS_PER_PIECE_TALL } else { CELLS_PER_PIECE }).round().max(1.0) as usize,
            likeness: (1.0 - wrong / model_cells).clamp(0.0, 1.0),
            thin_kept: report.thin_kept,
            recommended: false,
        });
    }
    let pick = out.iter().position(|o| o.likeness >= GOOD_LIKENESS && o.thin_kept == 0).or_else(|| {
        out.iter().enumerate().max_by(|a, b| a.1.likeness.total_cmp(&b.1.likeness)).map(|(i, _)| i)
    });
    if let Some(i) = pick {
        out[i].recommended = true;
    }
    Ok(out)
}

/// Tope de un núcleo: botones de lado y ladrillos de alto (cabe en una cama chica)
const CORE_MAX_STUDS: i32 = 10;
const CORE_MAX_BRICKS: i32 = 6;

/// Celdas por pieza que suele dar el reparto (para estimar piezas sin repartir)
const CELLS_PER_PIECE: Real = 6.2;
/// Lo mismo con solo ladrillos de alto completo y núcleos
const CELLS_PER_PIECE_TALL: Real = 12.5;
/// Lo mismo con los ladrillos unidos en piezas grandes
const CELLS_PER_PIECE_FUSED: Real = 95.0;

/// Da forma a la cáscara de un modelo ya repartido y devuelve el modelo armado
pub fn build_bricks(mesh: &Mesh, planned: &BrickPlanned, job: &BrickJob) -> Result<(BrickModel, ShellReport)> {
    build_bricks_with(mesh, planned, job, &HashMap::new())
}

/// Igual que [`build_bricks`], con la malla de las piezas de la cáscara
/// retocadas a mano (número → malla en su lugar, mm): esas no se rehacen
pub fn build_bricks_with(mesh: &Mesh, planned: &BrickPlanned, job: &BrickJob, retouched: &HashMap<u32, Mesh>) -> Result<(BrickModel, ShellReport)> {
    if job.mode == BrickMode::Blocks {
        // todo es de catálogo y ya trae su color: no hay nada que tallar
        let shell = planned
            .lumps
            .iter()
            .map(|l| Ok(ShellPiece { id: l.id, cells: l.cells(), mesh: lump_mesh(&planned.grid.system, &job.fit, planned.grid.origin, &l.pieces, &l.sides)?, color: l.color, locked: false }))
            .collect::<Result<Vec<_>>>()?;
        let report = ShellReport { pieces: shell.len(), ..Default::default() };
        return Ok((BrickModel { grid: planned.grid.clone(), interior: planned.interior.clone(), shell }, report));
    }
    let (shell, report) = build_shell_with(mesh, &planned.grid, &planned.interior, &planned.plan, &job.fit, &job.shell, retouched, None)?;
    let mut model = BrickModel { grid: planned.grid.clone(), interior: planned.interior.clone(), shell };
    if !job.palette.colors.is_empty() {
        apply_colors_with(&mut model, &planned.piece_colors, &job.palette, job.interior_color, &job.overrides);
    }
    Ok((model, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::colors::SurfaceColorData;
    use crate::bricks::output::{PlateConfig, StepConfig, build_steps, parts_list, print_plates};
    use crate::bricks::types::CellState;
    use crate::geom::triangles;
    use manifold_rust::linalg::Vec3;
    use manifold_rust::manifold::Manifold;
    use pinocchio_math::Vector3;

    fn sphere(r: f64) -> Mesh {
        let gl = Manifold::sphere(r, 48).translate(Vec3::new(0.0, r, 0.0)).get_mesh_gl64(0);
        let v: Vec<Vector3> = gl.vert_properties.chunks(3).map(|c| Vector3::new(c[0], c[1], c[2])).collect();
        let t: Vec<[usize; 3]> = gl.tri_verts.chunks(3).map(|c| [c[0] as usize, c[1] as usize, c[2] as usize]).collect();
        Mesh::from_triangles(&v, &t)
    }

    #[test]
    fn size_options_grow_and_recommend_one() {
        let ball = sphere(20.0);
        let opts = size_options(&ball, &BrickJob::default(), &[24, 6, 12, 12]).unwrap();
        assert_eq!(opts.iter().map(|o| o.width_studs).collect::<Vec<_>>(), [6, 12, 24]);
        assert!(opts.windows(2).all(|w| w[0].cells < w[1].cells && w[0].pieces <= w[1].pieces));
        assert!(opts[2].likeness > opts[0].likeness && opts[2].likeness > 0.85, "{opts:?}");
        assert_eq!(opts.iter().filter(|o| o.recommended).count(), 1);
        assert!(opts.iter().all(|o| o.studs[0].max(o.studs[1]) as u32 <= o.width_studs + 1));
    }

    #[test]
    fn blocks_mode_on_a_sphere() {
        let mesh = sphere(28.0);
        let (pos, tri) = triangles(&mesh);
        let colors = pos.iter().map(|p| if p.y() > 28.0 { [220, 30, 30] } else { [30, 60, 200] }).collect();
        let surface = SurfaceColors::new(pos.iter().map(|p| [p.x(), p.y(), p.z()]).collect(), tri.iter().map(|t| t.map(|i| i as u32)).collect(), SurfaceColorData::PerVertex(colors)).unwrap();
        let mut job = BrickJob { palette: BrickPalette::basic(), ..Default::default() };
        job.blocks.fuse_studs = 0;
        assert_eq!(job.mode, BrickMode::Blocks);
        let planned = plan_bricks(&mesh, Some(&surface), &job).unwrap();
        // todo de catálogo: sin cáscara y sin celdas de borde
        assert!(planned.plan.pieces.is_empty());
        assert_eq!(planned.grid.count(CellState::Border), 0);
        assert_eq!(planned.order.len(), planned.interior.len());
        // ninguna pieza junta dos colores a la vista, y los dos colores aparecen
        let mut seen: HashSet<[u8; 3]> = HashSet::new();
        for p in &planned.interior {
            let cs: HashSet<usize> = p.cells().filter_map(|c| planned.cell_colors.get(&c).copied()).collect();
            assert!(cs.len() <= 1, "la pieza {} junta {} colores", p.id, cs.len());
            seen.insert(p.color.unwrap());
        }
        // las escondidas toman el color que más se ve: no se suma un tercero
        assert_eq!(seen.len(), 2, "solo los dos colores a la vista");
        let q = blocks_quality(&mesh, &planned);
        assert_eq!(q.loose_groups, 0);
        assert!((0.9..1.1).contains(&q.volume_ratio), "volumen {}", q.volume_ratio);
        // construir no talla nada
        let (model, report) = build_bricks(&mesh, &planned, &job).unwrap();
        assert!(model.shell.is_empty() && report.empty == 0);
        assert_eq!(model.interior.len(), planned.interior.len());
    }

    #[test]
    fn fused_blocks_on_a_sphere() {
        let mesh = sphere(28.0);
        let (pos, tri) = triangles(&mesh);
        let colors = pos.iter().map(|p| if p.y() > 28.0 { [220, 30, 30] } else { [30, 60, 200] }).collect();
        let surface = SurfaceColors::new(pos.iter().map(|p| [p.x(), p.y(), p.z()]).collect(), tri.iter().map(|t| t.map(|i| i as u32)).collect(), SurfaceColorData::PerVertex(colors)).unwrap();
        let mut job = BrickJob { palette: BrickPalette::basic(), ..Default::default() };
        job.blocks.fuse_studs = 0;
        let loose = plan_bricks(&mesh, Some(&surface), &job).unwrap();
        job.blocks.fuse_studs = 8;
        let planned = plan_bricks(&mesh, Some(&surface), &job).unwrap();
        // muchas menos piezas, y las mismas celdas
        let total = planned.interior.len() + planned.lumps.len();
        assert!(total * 2 < loose.interior.len(), "{total} piezas unidas de {} ladrillos", loose.interior.len());
        assert_eq!(planned.blocks.fused, planned.lumps.len());
        assert_eq!(planned.order.len(), total);
        let cells = |p: &BrickPlanned| p.interior.iter().map(|b| b.cells().count()).sum::<usize>() + p.lumps.iter().map(|l| l.cells().len()).sum::<usize>();
        assert_eq!(cells(&planned), cells(&loose));
        for l in &planned.lumps {
            // un color, cabe en el tope y tiene la base plana
            assert!(l.pieces.iter().all(|b| b.color == l.color));
            let size = l.size();
            assert!(size[0] <= 8 && size[2] <= 8, "{size:?}");
            let set: HashSet<CellPos> = l.cells().into_iter().collect();
            let floor = set.iter().map(|c| c[1]).min().unwrap();
            // base plana, salvo aleros de un botón pegados a una celda apoyada
            let solid = |c: CellPos| c[1] == floor || set.contains(&[c[0], c[1] - 1, c[2]]);
            assert!(set.iter().all(|&c| solid(c) || [[1, 0], [-1, 0], [0, 1], [0, -1]].iter().any(|d| { let nb = [c[0] + d[0], c[1], c[2] + d[1]]; set.contains(&nb) && solid(nb) })));
        }
        let (model, report) = build_bricks(&mesh, &planned, &job).unwrap();
        assert_eq!(model.shell.len(), planned.lumps.len());
        assert_eq!(report.pieces, model.shell.len());
        assert!(model.shell.iter().all(|p| p.mesh.is_closed() && p.color.is_some()));
        // pasos y placas salen con las piezas unidas
        let steps = build_steps(&model, &planned.order, &StepConfig::default());
        assert_eq!(steps.iter().map(|s| s.pieces.len()).sum::<usize>(), total);
    }

    #[test]
    fn whole_path_on_a_sphere() {
        let mesh = sphere(28.0);
        let (pos, tri) = triangles(&mesh);
        // mitad de arriba roja, mitad de abajo azul
        let colors = pos.iter().map(|p| if p.y() > 28.0 { [220, 30, 30] } else { [30, 60, 200] }).collect();
        let surface = SurfaceColors::new(pos.iter().map(|p| [p.x(), p.y(), p.z()]).collect(), tri.iter().map(|t| t.map(|i| i as u32)).collect(), SurfaceColorData::PerVertex(colors)).unwrap();
        let job = BrickJob { mode: BrickMode::Exact, palette: BrickPalette::basic(), ..Default::default() };
        let planned = plan_bricks(&mesh, Some(&surface), &job).unwrap();
        assert!(!planned.interior.is_empty() && !planned.plan.pieces.is_empty());
        assert_eq!(planned.layout.loose_groups, 0);
        assert!(planned.plan.blocked.is_empty());
        assert_eq!(planned.order.len(), planned.interior.len() + planned.plan.pieces.len());
        // ningún número repetido entre interior y cáscara
        let mut ids: Vec<u32> = planned.order.clone();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), planned.order.len());
        assert!(planned.piece_colors.iter().all(|c| c.purity > 0.99));

        let (model, report) = build_bricks(&mesh, &planned, &job).unwrap();
        assert_eq!(report.empty, 0);
        assert!(model.shell.iter().all(|p| p.color.is_some()));
        let used: std::collections::HashSet<_> = model.shell.iter().filter_map(|p| p.color).collect();
        assert!(used.len() >= 2, "la cáscara usa {} colores", used.len());
        // el interior llena justo las celdas de dentro
        let cells: usize = model.interior.iter().map(|p| p.cells().count()).sum();
        assert_eq!(cells, model.grid.count(CellState::Inside));

        let lines = parts_list(&model);
        assert_eq!(lines.iter().map(|l| l.count).sum::<usize>(), planned.order.len());
        let steps = build_steps(&model, &planned.order, &StepConfig::default());
        assert_eq!(steps.last().unwrap().so_far, planned.order.len());
        let (plates, plates_report) = print_plates(&model, &job.fit, &PlateConfig::default()).unwrap();
        assert!(!plates.is_empty());
        assert_eq!(plates_report.pieces + plates_report.unplaced.len(), planned.order.len());
    }

    #[test]
    fn locked_pieces_keep_their_numbers() {
        let mesh = sphere(24.0);
        let job = BrickJob { mode: BrickMode::Exact, ..Default::default() };
        let planned = plan_bricks(&mesh, None, &job).unwrap();
        assert!(planned.stale.is_empty());
        // Fija un ladrillo del interior y una pieza de la cáscara
        let brick = BrickPiece { locked: true, ..planned.interior[planned.interior.len() / 2].clone() };
        let shell_id = planned.plan.pieces.iter().filter(|p| !planned.plan.blocked.contains(&p.id)).max_by_key(|p| p.cells.len()).unwrap().id;
        let lk = LockedShell::from_plan(&planned.plan, shell_id).unwrap();
        let mut fixed = job.clone();
        fixed.layout.locked.push(brick.clone());
        fixed.shell_locked.push(lk.clone());
        fixed.retouched.push(Retouched { id: shell_id, source: 7 });
        // Otros ajustes de la cáscara: el resto se reparte de nuevo
        fixed.shell.max_studs = 3;
        let again = plan_bricks(&mesh, None, &fixed).unwrap();
        assert!(again.stale.is_empty(), "{:?}", again.stale);
        assert!(again.interior.contains(&brick));
        let kept = again.plan.pieces.iter().find(|p| p.id == shell_id).unwrap();
        assert!(kept.locked && kept.cells == lk.cells);
        let mut ids = again.order.clone();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), again.order.len(), "números repetidos");
        // La malla retocada se usa tal cual
        let (model, _) = build_bricks(&mesh, &again, &fixed).unwrap();
        let mine = model.shell.iter().find(|p| p.id == shell_id).unwrap().mesh.clone();
        let given: HashMap<u32, Mesh> = [(shell_id, mine.clone())].into();
        let (model, _) = build_bricks_with(&mesh, &again, &fixed, &given).unwrap();
        let back = model.shell.iter().find(|p| p.id == shell_id).unwrap();
        assert!(back.locked && back.mesh.num_faces() == mine.num_faces());

        // Con el tamaño doble la rejilla es otra: las fijadas no caben y se avisan, sin cortar
        let mut double = fixed.clone();
        double.grid.system = crate::bricks::system::BrickSystem::double();
        let other = plan_bricks(&mesh, None, &double).unwrap();
        assert!(other.stale.contains(&shell_id), "{:?}", other.stale);
        // ...y sus números no pasan a otra pieza
        for id in &other.stale {
            assert!(!other.order.contains(id), "el número {id} pasó a otra pieza");
        }
    }

    #[test]
    fn job_roundtrips_as_json() {
        let job = BrickJob { mode: BrickMode::Exact, palette: BrickPalette::basic(), ..Default::default() };
        let back: BrickJob = serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
        assert_eq!(back.shell, job.shell);
        assert_eq!(back.palette.colors.len(), 12);
        let empty: BrickJob = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.fit, BrickFit::default());
        assert!(empty.shell_locked.is_empty() && empty.retouched.is_empty());
    }
}
