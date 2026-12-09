//! Ladrillos: modelos armables con ladrillos de encaje
//!
//! Plan en `apps/PLAN_LADRILLOS.md`. Cualquier forma cerrada se convierte en un
//! modelo que se arma: por dentro ladrillos estándar, por fuera piezas a medida
//! que conservan la forma real.
//!
//! - [`system`]: las medidas del sistema (paso, altos, botón, tubo) y sus tamaños.
//! - [`types`]: lo que se pasan las fases entre sí (rejilla, piezas, encaje, modelo).
//! - [`parts`]: los ladrillos estándar como mallas listas para imprimir.
//! - [`strip`]: la tira de prueba de encaje.
//! - [`voxel`]: el modelo repartido en la rejilla.
//! - [`layout`]: el interior armado con ladrillos estándar, trabado.
//! - [`shell`]: la cáscara de piezas a medida.
//! - [`colors`]: el color de cada pieza.
//! - [`output`]: lista de piezas, pasos de armado y placas de impresión.
//! - [`pipeline`]: el camino completo, de la malla al modelo armado.
//!
//! Ejes: los del resto de la librería, **Y hacia arriba**. Una celda de la rejilla
//! mide un botón en X, una placa en Y y un botón en Z.

mod blocks;
mod booklet;
mod colors;
mod engrave;
mod fuse;
mod layout;
mod mixed;
mod output;
mod parts;
mod pipeline;
mod shell;
mod strip;
mod system;
mod types;
mod voxel;

#[allow(unused_imports)]
pub use blocks::*;
pub use booklet::*;
pub use colors::*;
#[allow(unused_imports)]
pub use engrave::*;
#[allow(unused_imports)]
pub use fuse::*;
#[allow(unused_imports)]
pub use layout::*;
pub use mixed::*;
#[allow(unused_imports)]
pub use output::*;
#[allow(unused_imports)]
pub use parts::*;
pub use pipeline::*;
#[allow(unused_imports)]
pub use shell::*;
#[allow(unused_imports)]
pub use strip::*;
pub use system::*;
pub use types::*;
#[allow(unused_imports)]
pub use voxel::*;
