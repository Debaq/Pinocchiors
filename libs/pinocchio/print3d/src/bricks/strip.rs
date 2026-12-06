//! Tira de prueba de encaje: botones y huecos a varias holguras, cada uno con su número
//!
//! Son dos piezas que se imprimen sin soportes y se prueban una contra otra:
//!
//! - **Tira de botones** (`tira_botones`): una placa con una fila de posiciones; en cada una,
//!   2×2 botones del diámetro nominal (menos `2 · base.contour_comp`, igual que en un ladrillo).
//!   Los botones no cambian de una posición a otra: son la referencia. Se miden con el calibre
//!   para saber cuánto engorda la impresora los contornos ([`solve_contour`]).
//! - **Tira de huecos** (`tira_huecos`): una placa con una fila de posiciones; en cada una un
//!   hueco cuadrado ciego, abierto hacia arriba, con un poste central. Es el negativo de lo que
//!   hay bajo un ladrillo de 2×2: las paredes tocan los botones por fuera y el poste (el tubo)
//!   los toca por dentro.
//!
//! Se prueba la tira de botones en la de huecos, posición por posición, y se anota cuál calza
//! justa ([`solve_fit`]).
//!
//! Una tercera tira opcional (`round`) mide los **huecos redondos ciegos** de las piezas a medida
//! de la cáscara, que ceden menos que las paredes finas de un ladrillo:
//!
//! - **Tira de huecos redondos** (`tira_redondos`): una placa con una fila de posiciones; en cada
//!   una, 2×2 huecos redondos ciegos abiertos hacia arriba, donde entran los 2×2 botones de la
//!   tira de botones. En la posición `i` el diámetro es `stud_diameter + clearances[i]`. Se
//!   anota cuál calzó con [`solve_fit_round`].
//!
//! # Convención de holgura
//!
//! La holgura `c` de la posición `i` es la misma de [`BrickFit::stud_clearance`]: **en diámetro**,
//! positiva = más suelto, negativa = más apretado. Con las medidas nominales del sistema
//! (`p` = paso, `g` = `side_gap`, `w` = `wall`):
//!
//! - lado interior del hueco = `2p - 2g - 2w + c` (con `c = 0` las paredes tocan justo los
//!   botones de afuera: el centro de cada botón está a `p/2` del centro y su radio es `d/2`);
//! - diámetro del poste = `tube_outer - c` (con `c = 0` toca justo los cuatro botones).
//!
//! Así un hueco más suelto agranda el lado interior en `c` (cada botón gana `c/2` por lado en las
//! dos direcciones) y achica el poste en `c`. La fase de ladrillos ([`BrickFit::socket_extra`])
//! suma `stud_clearance + hole_comp + grip` a esas mismas medidas.
//!
//! Las holguras **no** se escalan con el sistema: el error de la impresora no crece con la
//! pieza. Lo que sí escala (paso, botón, paredes, números, placa) es la tira entera.

use pinocchio_math::Real;
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::system::BrickSystem;
use super::types::BrickFit;
use crate::calibration::{circle, digit_boxes, extrude, rect};
use crate::error::{Print3dError, Result};

/// Parámetros de la tira de prueba de encaje
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FitStrip {
    /// Medidas del sistema (la tira escala con él)
    pub system: BrickSystem,
    /// Holgura de cada posición (mm, en diámetro; positiva = más suelto). No se escalan
    pub clearances: Vec<Real>,
    /// Ajuste del que parte [`solve_fit`]: de aquí se conserva todo menos la holgura elegida
    pub base: BrickFit,
    /// Agregar la tira de huecos redondos de la cáscara
    #[serde(default)]
    pub round: bool,
}

impl Default for FitStrip {
    /// Estándar: de −0,10 a +0,20 en pasos de 0,05 (7 posiciones)
    fn default() -> Self {
        Self::range(BrickSystem::standard(), -0.10, 0.05, 7)
    }
}

impl FitStrip {
    /// Holguras desde `start` con paso `step`, `count` posiciones
    pub fn range(system: BrickSystem, start: Real, step: Real, count: usize) -> Self {
        Self {
            system,
            clearances: (0..count).map(|i| ((start + step * i as Real) * 1000.0).round() / 1000.0).collect(),
            base: BrickFit::fdm(),
            round: true,
        }
    }

    /// Resina: rango más fino, de −0,05 a +0,10 en pasos de 0,025 (7 posiciones)
    pub fn resin(system: BrickSystem) -> Self {
        Self { base: BrickFit::resin(), ..Self::range(system, -0.05, 0.025, 7) }
    }
}

/// Número de cada posición (desde 1) y su holgura, para mostrar la tabla
pub fn fit_strip_labels(cfg: &FitStrip) -> Vec<(usize, Real)> {
    cfg.clearances.iter().enumerate().map(|(i, &c)| (i + 1, c)).collect()
}

/// El ajuste que sale de la posición `chosen` (de 1 a n) que calzó justa
///
/// Conserva todo de `cfg.base` y pone `stud_clearance` = la holgura de esa posición.
/// `hole_comp` queda en 0 si no se pasa: la holgura elegida en la tira ya incluye lo que la
/// impresora achica los agujeros (se probó con la misma impresora y material), y sumarla otra vez
/// aflojaría de más. Si se pasa `hole_comp` (medido con el bloque de calibración) se guarda tal cual.
pub fn solve_fit(cfg: &FitStrip, chosen: usize, hole_comp: Option<Real>) -> Result<BrickFit> {
    let n = cfg.clearances.len();
    if chosen < 1 || chosen > n {
        return Err(Print3dError::InvalidConfig(format!("la posición elegida va de 1 a {n}, no {chosen}")));
    }
    Ok(BrickFit { stud_clearance: cfg.clearances[chosen - 1], hole_comp: hole_comp.unwrap_or(0.0), ..cfg.base })
}

/// El ajuste que sale de la posición `chosen` (de 1 a n) de la tira de huecos redondos que calzó
///
/// Conserva todo de `fit` y fija `round_extra`. En la posición elegida el diámetro del hueco es
/// `stud_diameter + c` (con `c = clearances[chosen - 1]`), y la cáscara usa
/// `stud_diameter + fit.round_socket_extra()` con `round_socket_extra = socket_extra + round_extra`.
/// Para que ambos coincidan: `round_extra = c - fit.socket_extra()`.
pub fn solve_fit_round(cfg: &FitStrip, fit: &BrickFit, chosen: usize) -> Result<BrickFit> {
    let n = cfg.clearances.len();
    if chosen < 1 || chosen > n {
        return Err(Print3dError::InvalidConfig(format!("la posición elegida va de 1 a {n}, no {chosen}")));
    }
    Ok(BrickFit { round_extra: cfg.clearances[chosen - 1] - fit.socket_extra(), ..*fit })
}

/// Cuánto engorda la impresora los contornos, por lado, a partir del diámetro de un botón de la
/// tira medido con el calibre (`printed_with` = el `contour_comp` con que se imprimió esa tira)
///
/// El botón se modeló de `nominal − 2 · printed_with`; si mide `measured`, la impresora suma
/// `(measured − modelado) / 2` por lado, y eso es lo que hay que descontar para que salga del
/// diámetro nominal (el de los ladrillos comprados). Se redondea a 5 micras y se limita a un
/// rango razonable (de −0,08 a +0,30 mm); una medida a más de 0,6 mm del nominal es un error.
pub fn solve_contour(system: &BrickSystem, measured: Real, printed_with: Real) -> Result<Real> {
    if !measured.is_finite() || (measured - system.stud_diameter).abs() > 0.6 * system.factor().max(1.0) {
        return Err(Print3dError::InvalidConfig(format!("un botón mide cerca de {:.2} mm: revisa la medida", system.stud_diameter)));
    }
    let modeled = system.stud_diameter - 2.0 * printed_with;
    let comp = (measured - modeled) * 0.5;
    Ok(((comp * 200.0).round() / 200.0).clamp(-0.08, 0.30))
}

/// Las piezas de la tira, en coordenadas de impresión (Z hacia arriba): `tira_huecos` con sus
/// números (`numero_huecos_*`) y, delante en −Y, `tira_botones` con los suyos (`numero_botones_*`).
/// Con `round`, detrás en +Y, `tira_redondos` con `bloque_redondos_i` y `numero_redondos_i_k`
pub fn fit_strip(cfg: &FitStrip) -> Result<Vec<(String, Mesh)>> {
    let n = cfg.clearances.len();
    if !(1..=9).contains(&n) {
        return Err(Print3dError::InvalidConfig("la tira lleva entre 1 y 9 posiciones".into()));
    }
    if !cfg.clearances.iter().all(|c| c.is_finite() && (-0.5..=1.0).contains(c)) {
        return Err(Print3dError::InvalidConfig("las holguras de la tira van de −0,5 a +1 mm".into()));
    }
    let s = &cfg.system;
    let f = s.factor();
    let inner0 = 2.0 * s.pitch - 2.0 * s.side_gap - 2.0 * s.wall;
    if !(inner0 > 0.0 && s.tube_outer > 1.0 && s.stud_diameter > 0.0) {
        return Err(Print3dError::InvalidConfig("las medidas del sistema no sirven para la tira".into()));
    }

    let slot = 2.0 * s.pitch + 2.0 * s.wall; // ancho de cada posición
    let floor = 1.6 * f; // grosor de la placa
    let depth = s.stud_height; // alto del hueco: entra el botón entero
    let (dw, dh, dt, relief) = (4.0 * f, 7.0 * f, 1.0 * f, 0.8 * f);
    let band = dh + 4.0 * f; // franja de los números
    let width = slot + band;
    let length = slot * n as Real;
    let overlap = 0.2 * f; // lo que se hunden las partes en la placa para quedar unidas
    let y_gap = 6.0 * f;
    // La tira de botones queda delante (−Y) de la de huecos
    let y_holes = 0.0;
    let y_studs = -(width + y_gap);

    let mut holes_parts: Vec<(String, Mesh)> = Vec::new();
    let mut studs_parts: Vec<(String, Mesh)> = Vec::new();
    holes_parts.push(("tira_huecos".into(), extrude(&rect(0.0, y_holes, length, y_holes + width), &[], 0.0, floor)?));
    studs_parts.push(("tira_botones".into(), extrude(&rect(0.0, y_studs, length, y_studs + width), &[], 0.0, floor)?));

    for (i, &c) in cfg.clearances.iter().enumerate() {
        let cx = slot * (i as Real + 0.5);
        // Posición de huecos: el cuadrado queda en la parte de atrás de la placa
        let cy = y_holes + band + slot * 0.5;
        let inner = inner0 + c;
        let half = inner * 0.5;
        let wall = rect(cx - half - s.wall, cy - half - s.wall, cx + half + s.wall, cy + half + s.wall);
        let hole = rect(cx - half, cy - half, cx + half, cy + half);
        holes_parts.push((format!("pared_{}", i + 1), extrude(&wall, &[hole], floor - overlap, floor + depth)?));
        // Igual que el tubo de un ladrillo: se achica lo que engordan los contornos
        let post_d = s.tube_outer - c - 2.0 * cfg.base.contour_comp;
        holes_parts.push((format!("poste_{}", i + 1), extrude(&circle([cx, cy], post_d, 64), &[], floor - overlap, floor + depth)?));

        // Posición de botones: 2×2 en el mismo lugar relativo
        let cys = y_studs + band + slot * 0.5;
        for (k, (dx, dy)) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].into_iter().enumerate() {
            let center = [cx + dx * s.pitch * 0.5, cys + dy * s.pitch * 0.5];
            studs_parts.push((format!("boton_{}_{}", i + 1, k + 1), extrude(&circle(center, cfg.base.stud_diameter(s), 64), &[], floor - overlap, floor + s.stud_height)?));
        }

        // Números en relieve en la franja delantera de cada placa
        let digit = ((i + 1) % 10) as u8;
        for (name, y0, parts) in [("huecos", y_holes, &mut holes_parts), ("botones", y_studs, &mut studs_parts)] {
            let x = cx - dw * 0.5;
            for (k, b) in digit_boxes(digit, x, y0 + 2.0 * f, dw, dh, dt).into_iter().enumerate() {
                parts.push((format!("numero_{name}_{}_{k}", i + 1), extrude(&rect(b[0], b[1], b[2], b[3]), &[], floor - overlap, floor + relief)?));
            }
        }
    }
    // Tira de huecos redondos, detrás (+Y) de la de huecos
    let mut round_parts: Vec<(String, Mesh)> = Vec::new();
    if cfg.round {
        let y_round = y_holes + width + y_gap;
        round_parts.push(("tira_redondos".into(), extrude(&rect(0.0, y_round, length, y_round + width), &[], 0.0, floor)?));
        let hole_depth = depth + 0.2 * f;
        let half = slot * 0.5 - 0.1 * f;
        for (i, &c) in cfg.clearances.iter().enumerate() {
            let cx = slot * (i as Real + 0.5);
            let cy = y_round + band + slot * 0.5;
            let holes: Vec<Vec<[Real; 2]>> = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
                .into_iter()
                .map(|(dx, dy)| circle([cx + dx * s.pitch * 0.5, cy + dy * s.pitch * 0.5], s.stud_diameter + c, 64))
                .collect();
            let block = rect(cx - half, cy - half, cx + half, cy + half);
            round_parts.push((format!("bloque_redondos_{}", i + 1), extrude(&block, &holes, floor - overlap, floor + hole_depth)?));
            let x = cx - dw * 0.5;
            for (k, b) in digit_boxes(((i + 1) % 10) as u8, x, y_round + 2.0 * f, dw, dh, dt).into_iter().enumerate() {
                round_parts.push((format!("numero_redondos_{}_{k}", i + 1), extrude(&rect(b[0], b[1], b[2], b[3]), &[], floor - overlap, floor + relief)?));
            }
        }
    }
    studs_parts.extend(holes_parts);
    // Orden: huecos primero, botones después
    let (mut out, rest): (Vec<_>, Vec<_>) = {
        let all = studs_parts;
        let (a, b): (Vec<_>, Vec<_>) = all.into_iter().partition(|(name, _)| name.contains("huecos") || name.starts_with("pared_") || name.starts_with("poste_"));
        (a, b)
    };
    out.extend(rest);
    out.extend(round_parts);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part<'a>(parts: &'a [(String, Mesh)], name: &str) -> &'a Mesh {
        &parts.iter().find(|(n, _)| n == name).unwrap_or_else(|| panic!("falta {name}")).1
    }

    #[test]
    fn default_strip_has_expected_pieces() {
        let cfg = FitStrip::default();
        assert_eq!(cfg.clearances, vec![-0.10, -0.05, 0.0, 0.05, 0.10, 0.15, 0.20]);
        let parts = fit_strip(&cfg).unwrap();
        part(&parts, "tira_huecos");
        part(&parts, "tira_botones");
        assert!(parts.iter().any(|(n, _)| n.starts_with("numero_huecos_7")));
        assert!(parts.iter().any(|(n, _)| n.starts_with("numero_botones_1")));
        assert_eq!(parts.iter().filter(|(n, _)| n.starts_with("boton_")).count(), 28);
        for (n, m) in &parts {
            assert!(m.volume() > 0.0, "{n} sin volumen");
        }
        let labels = fit_strip_labels(&cfg);
        assert_eq!(labels.len(), 7);
        assert_eq!(labels[3], (4, 0.05));
    }

    fn holes_volume(c: Real) -> Real {
        let cfg = FitStrip::range(BrickSystem::standard(), c, 0.05, 1);
        let parts = fit_strip(&cfg).unwrap();
        parts.iter().filter(|(n, _)| n.starts_with("pared_") || n.starts_with("poste_")).map(|(_, m)| m.volume()).sum()
    }

    #[test]
    fn looser_hole_is_bigger() {
        // hueco más grande y poste más fino: menos material en pared y poste
        assert!(holes_volume(0.20) < holes_volume(-0.10));
        let wall = |c: Real| {
            let parts = fit_strip(&FitStrip::range(BrickSystem::standard(), c, 0.05, 1)).unwrap();
            let b = part(&parts, "pared_1").bounding_box();
            b.max.x() - b.min.x()
        };
        assert!(wall(0.20) > wall(-0.10) + 0.29);
    }

    #[test]
    fn contour_from_a_measured_stud() {
        let s = BrickSystem::standard();
        // sale 0,12 más gordo: 0,06 por lado
        assert!((solve_contour(&s, 4.92, 0.0).unwrap() - 0.06).abs() < 1e-9);
        // tira ya compensada 0,06 y sale justo: se queda en 0,06
        assert!((solve_contour(&s, 4.80, 0.06).unwrap() - 0.06).abs() < 1e-9);
        assert!(solve_contour(&s, 6.0, 0.0).is_err());
        // la tira compensada lleva botones y poste más finos
        let vol = |cc: Real| {
            let mut cfg = FitStrip::range(s, 0.0, 0.05, 1);
            cfg.base.contour_comp = cc;
            let parts = fit_strip(&cfg).unwrap();
            (part(&parts, "boton_1_1").volume(), part(&parts, "poste_1").volume())
        };
        assert!(vol(0.06).0 < vol(0.0).0 && vol(0.06).1 < vol(0.0).1);
    }

    #[test]
    fn solve_fit_picks_and_validates() {
        let cfg = FitStrip::default();
        let fit = solve_fit(&cfg, 4, None).unwrap();
        assert_eq!(fit.stud_clearance, 0.05);
        assert_eq!(fit.hole_comp, 0.0);
        assert_eq!(fit.base_chamfer, cfg.base.base_chamfer);
        assert_eq!(solve_fit(&cfg, 1, Some(0.12)).unwrap().hole_comp, 0.12);
        assert!(solve_fit(&cfg, 0, None).is_err());
        assert!(solve_fit(&cfg, 8, None).is_err());
    }

    #[test]
    fn round_strip_pieces_and_solve() {
        let cfg = FitStrip::default();
        assert!(cfg.round);
        let parts = fit_strip(&cfg).unwrap();
        let tira = part(&parts, "tira_redondos").bounding_box();
        let huecos = part(&parts, "tira_huecos").bounding_box();
        let botones = part(&parts, "tira_botones").bounding_box();
        assert!(tira.min.y() >= huecos.max.y() && botones.max.y() <= huecos.min.y());
        for i in 1..=7 {
            let m = part(&parts, &format!("bloque_redondos_{i}"));
            assert!(m.volume() > 0.0);
        }
        assert!(parts.iter().any(|(n, _)| n.starts_with("numero_redondos_7_")));
        // hueco más grande: menos material
        let v = |c: Real| {
            let p = fit_strip(&FitStrip::range(BrickSystem::standard(), c, 0.05, 1)).unwrap();
            part(&p, "bloque_redondos_1").volume()
        };
        assert!(v(0.2) < v(-0.1));
        // apagada: no hay piezas redondas
        let off = fit_strip(&FitStrip { round: false, ..cfg.clone() }).unwrap();
        assert!(!off.iter().any(|(n, _)| n.contains("redondos")));
        // la cuenta de solve_fit_round
        let fit = BrickFit::fdm();
        let solved = solve_fit_round(&cfg, &fit, 5).unwrap();
        assert!((solved.round_socket_extra() - 0.10).abs() < 1e-12);
        assert_eq!(solved.stud_clearance, fit.stud_clearance);
        assert!(solve_fit_round(&cfg, &fit, 0).is_err());
        assert!(solve_fit_round(&cfg, &fit, 8).is_err());
    }

    #[test]
    fn limits_and_double_system() {
        assert!(fit_strip(&FitStrip::range(BrickSystem::standard(), 0.0, 0.05, 10)).is_err());
        assert!(fit_strip(&FitStrip::range(BrickSystem::standard(), 0.0, 0.05, 0)).is_err());
        let size = |sys: BrickSystem| {
            let parts = fit_strip(&FitStrip::range(sys, 0.0, 0.05, 3)).unwrap();
            let b = part(&parts, "tira_huecos").bounding_box();
            (b.max.x() - b.min.x(), b.max.y() - b.min.y())
        };
        let (s, d) = (size(BrickSystem::standard()), size(BrickSystem::double()));
        assert!((d.0 / s.0 - 2.0).abs() < 1e-9 && (d.1 / s.1 - 2.0).abs() < 1e-9);
        // las holguras no escalan
        assert_eq!(FitStrip::range(BrickSystem::double(), -0.1, 0.05, 7).clearances, FitStrip::default().clearances);
        let r = FitStrip::resin(BrickSystem::standard());
        assert_eq!(r.clearances, vec![-0.05, -0.025, 0.0, 0.025, 0.05, 0.075, 0.1]);
    }
}
