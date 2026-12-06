//! Articulados: modelos que se arman y se mueven
//!
//! Plan en `PLAN_ARTICULADOS.md`. El usuario marca una franja donde va cada
//! articulación; lo de adentro se saca y se reemplaza por un mecanismo.
//!
//! - [`local_cut`]: corte por un plano que solo toca la parte elegida (una
//!   pata, la cola), no todo lo que cruza el plano.
//! - [`band`]: la franja (dos cortes locales) donde va el mecanismo.
//! - [`mechanisms`]: rótula, bisagra, giro y eslabón dentro de la franja.

mod band;
mod inlay;
mod local_cut;
mod mechanisms;

pub use band::*;
pub use inlay::*;
pub use local_cut::*;
pub use mechanisms::*;
