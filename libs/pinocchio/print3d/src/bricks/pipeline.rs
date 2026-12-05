//! El camino completo de un modelo de ladrillos, en dos tiempos
//!
//! - [`plan_bricks`]: rejilla, interior, reparto de la cáscara, colores y orden
//!   de armado. No hace booleanas: sirve para la vista previa mientras el
//!   usuario mueve ajustes.
//! - [`build_bricks`]: le da forma a las piezas de la cáscara. Es lo lento.

use std::collections::HashMap;

use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::colors::{BrickPalette, ColorOverrides, PieceColor, SurfaceColors, apply_colors_with, cell_colors_with, color_shell_with};
use super::layout::{LayoutConfig, LayoutReport, layout_interior};
use super::shell::{ShellConfig, ShellPlan, ShellReport, assembly_order, build_shell, plan_shell_colored, prepare_grid};
use super::types::{BrickColor, BrickFit, BrickGrid, BrickModel, BrickPiece, CellPos};
use super::voxel::{GridConfig, voxelize};
use crate::error::Result;

/// Todos los ajustes de un modelo de ladrillos: lo que se guarda en el proyecto
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BrickJob {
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
}

impl Default for BrickJob {
    fn default() -> Self {
        Self {
            grid: GridConfig::default(),
            layout: LayoutConfig::default(),
            shell: ShellConfig::default(),
            fit: BrickFit::default(),
            palette: BrickPalette { colors: Vec::new() },
            overrides: ColorOverrides::default(),
            interior_color: [160, 160, 160],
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
}

/// Reparte el modelo en piezas. `mesh` llega ya escalada y orientada (mm, Y
/// arriba); `surface` trae el color de la superficie, si el modelo tiene.
pub fn plan_bricks(mesh: &Mesh, surface: Option<&SurfaceColors>, job: &BrickJob) -> Result<BrickPlanned> {
    let mut grid = voxelize(mesh, &job.grid)?;
    prepare_grid(mesh, &mut grid, &job.shell)?;
    let (interior, layout) = layout_interior(&grid, &job.layout)?;
    let cell_colors = match surface {
        Some(s) if !job.palette.colors.is_empty() => cell_colors_with(&grid, s, &job.palette, &job.overrides),
        _ => HashMap::new(),
    };
    let first_id = interior.iter().map(|p| p.id + 1).max().unwrap_or(job.layout.first_id).max(job.shell.first_id);
    let shell = ShellConfig { first_id, ..job.shell };
    let plan = plan_shell_colored(mesh, &grid, &interior, &shell, &cell_colors)?;
    let piece_colors = if cell_colors.is_empty() { Vec::new() } else { color_shell_with(&plan, &cell_colors, &job.palette, &job.overrides) };
    let order = assembly_order(&interior, &plan);
    Ok(BrickPlanned { grid, interior, layout, plan, cell_colors, piece_colors, order })
}

/// Da forma a la cáscara de un modelo ya repartido y devuelve el modelo armado
pub fn build_bricks(mesh: &Mesh, planned: &BrickPlanned, job: &BrickJob) -> Result<(BrickModel, ShellReport)> {
    let (shell, report) = build_shell(mesh, &planned.grid, &planned.interior, &planned.plan, &job.fit, &job.shell)?;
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
    fn whole_path_on_a_sphere() {
        let mesh = sphere(28.0);
        let (pos, tri) = triangles(&mesh);
        // mitad de arriba roja, mitad de abajo azul
        let colors = pos.iter().map(|p| if p.y() > 28.0 { [220, 30, 30] } else { [30, 60, 200] }).collect();
        let surface = SurfaceColors::new(pos.iter().map(|p| [p.x(), p.y(), p.z()]).collect(), tri.iter().map(|t| t.map(|i| i as u32)).collect(), SurfaceColorData::PerVertex(colors)).unwrap();
        let job = BrickJob { palette: BrickPalette::basic(), ..Default::default() };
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
    fn job_roundtrips_as_json() {
        let job = BrickJob { palette: BrickPalette::basic(), ..Default::default() };
        let back: BrickJob = serde_json::from_str(&serde_json::to_string(&job).unwrap()).unwrap();
        assert_eq!(back.shell, job.shell);
        assert_eq!(back.palette.colors.len(), 12);
        let empty: BrickJob = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.fit, BrickFit::default());
    }
}
