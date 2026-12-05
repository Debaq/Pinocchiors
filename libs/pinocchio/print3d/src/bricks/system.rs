//! Medidas del sistema de ladrillos

use pinocchio_math::Real;
use serde::{Deserialize, Serialize};

use crate::error::{Print3dError, Result};

/// Paso del sistema estándar (mm): con este paso las piezas calzan con ladrillos comprados
pub const STANDARD_PITCH: Real = 8.0;

/// Placas que mide de alto un ladrillo
pub const PLATES_PER_BRICK: u32 = 3;

/// Tamaño del sistema
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrickScale {
    /// Paso de 8 mm: compatible con ladrillos comprados
    Standard,
    /// Todo al doble (paso de 16 mm): más fácil de imprimir con filamento
    Double,
    /// Paso elegido por el usuario (mm); pierde la compatibilidad
    Custom(Real),
}

/// Todas las medidas nominales de un sistema de ladrillos (mm), sin tolerancias:
/// las tolerancias van aparte en [`crate::BrickFit`]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrickSystem {
    /// Tamaño del que salieron las medidas
    pub scale: BrickScale,
    /// Distancia entre centros de botones
    pub pitch: Real,
    /// Alto de una placa (un tercio de ladrillo)
    pub plate_height: Real,
    /// Diámetro del botón
    pub stud_diameter: Real,
    /// Alto del botón
    pub stud_height: Real,
    /// Grosor de las paredes y del techo
    pub wall: Real,
    /// Lo que cada pieza se achica por lado para no rozar con la vecina
    pub side_gap: Real,
    /// Diámetro exterior del tubo de abajo (piezas de 2 o más de ancho)
    pub tube_outer: Real,
    /// Diámetro interior del tubo de abajo
    pub tube_inner: Real,
    /// Diámetro de la barra de abajo (piezas de 1 de ancho)
    pub bar_diameter: Real,
}

impl Default for BrickSystem {
    fn default() -> Self {
        Self::standard()
    }
}

impl BrickSystem {
    /// Sistema estándar de 8 mm
    pub fn standard() -> Self {
        Self::scaled(BrickScale::Standard, 1.0)
    }

    /// Sistema doble de 16 mm
    pub fn double() -> Self {
        Self::scaled(BrickScale::Double, 2.0)
    }

    /// Sistema con el paso que elija el usuario (entre 4 y 80 mm)
    pub fn custom(pitch: Real) -> Result<Self> {
        if !(4.0..=80.0).contains(&pitch) {
            return Err(Print3dError::InvalidConfig("el paso entre botones va de 4 a 80 mm".into()));
        }
        Ok(Self::scaled(BrickScale::Custom(pitch), pitch / STANDARD_PITCH))
    }

    /// El sistema que corresponde a un tamaño
    pub fn from_scale(scale: BrickScale) -> Result<Self> {
        match scale {
            BrickScale::Standard => Ok(Self::standard()),
            BrickScale::Double => Ok(Self::double()),
            BrickScale::Custom(p) => Self::custom(p),
        }
    }

    fn scaled(scale: BrickScale, f: Real) -> Self {
        Self {
            scale,
            pitch: STANDARD_PITCH * f,
            plate_height: 3.2 * f,
            stud_diameter: 4.8 * f,
            stud_height: 1.7 * f,
            wall: 1.5 * f,
            side_gap: 0.1 * f,
            tube_outer: 6.5 * f,
            tube_inner: 4.8 * f,
            bar_diameter: 3.2 * f,
        }
    }

    /// Cuántas veces más grande que el estándar
    pub fn factor(&self) -> Real {
        self.pitch / STANDARD_PITCH
    }

    /// Alto de un ladrillo (tres placas)
    pub fn brick_height(&self) -> Real {
        self.plate_height * PLATES_PER_BRICK as Real
    }

    /// Si calza con ladrillos comprados (estándar, o doble que calza encima)
    pub fn is_compatible(&self) -> bool {
        matches!(self.scale, BrickScale::Standard | BrickScale::Double)
    }

    /// Tamaño de una celda de la rejilla: un botón × una placa × un botón (X, Y, Z)
    pub fn cell_size(&self) -> [Real; 3] {
        [self.pitch, self.plate_height, self.pitch]
    }

    /// Largo real de una pieza de `studs` botones (ya descontado el juego lateral)
    pub fn length(&self, studs: u32) -> Real {
        self.pitch * studs as Real - 2.0 * self.side_gap
    }

    /// Alto real de una pieza de `plates` placas (sin contar los botones)
    pub fn height(&self, plates: u32) -> Real {
        self.plate_height * plates as Real
    }

    /// Botones que caben en `mm` (hacia abajo)
    pub fn studs_in(&self, mm: Real) -> u32 {
        (mm / self.pitch + 1e-9).floor().max(0.0) as u32
    }

    /// Placas que caben en `mm` (hacia abajo)
    pub fn plates_in(&self, mm: Real) -> u32 {
        (mm / self.plate_height + 1e-9).floor().max(0.0) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_measures() {
        let s = BrickSystem::standard();
        assert_eq!(s.pitch, 8.0);
        assert!((s.brick_height() - 9.6).abs() < 1e-12);
        assert!((s.length(2) - 15.8).abs() < 1e-12);
        assert_eq!(s.cell_size(), [8.0, 3.2, 8.0]);
        assert!(s.is_compatible());
        // el tubo de abajo toca los cuatro botones que lo rodean
        let diagonal = s.pitch * std::f64::consts::SQRT_2;
        assert!((diagonal - s.stud_diameter - s.tube_outer).abs() < 0.05);
    }

    #[test]
    fn double_is_twice_standard() {
        let (s, d) = (BrickSystem::standard(), BrickSystem::double());
        assert_eq!(d.pitch, 2.0 * s.pitch);
        assert_eq!(d.plate_height, 2.0 * s.plate_height);
        assert_eq!(d.factor(), 2.0);
        assert!(d.is_compatible());
    }

    #[test]
    fn custom_limits_and_counts() {
        assert!(BrickSystem::custom(2.0).is_err());
        let c = BrickSystem::custom(12.0).unwrap();
        assert!(!c.is_compatible());
        assert_eq!(c.factor(), 1.5);
        let s = BrickSystem::standard();
        assert_eq!(s.studs_in(24.0), 3);
        assert_eq!(s.studs_in(23.9), 2);
        assert_eq!(s.plates_in(9.6), 3);
    }
}
