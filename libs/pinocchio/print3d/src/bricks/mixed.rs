//! Modelo mezclado: cuerpo de ladrillos y piezas especiales con la forma real
//!
//! Una pieza especial (la cabeza, una pata) se saca del modelo con cajas alineadas a la rejilla de
//! ladrillos, y se le suelda un ladrillo normal que entra en el cuerpo: así se engancha con los
//! mismos botones que el resto, sin piezas inventadas. El cuerpo que queda se reparte en
//! ladrillos como cualquier modelo, con el hueco para ese ladrillo ya hecho.

use manifold_rust::linalg::Vec3;
use manifold_rust::manifold::Manifold;
use pinocchio_math::Real;
use pinocchio_mesh::Mesh;

use super::parts::{boxed, brick_mesh, cyl_y, from_manifold};
use super::shell::to_manifold;
use super::system::BrickSystem;
use super::types::{BrickFit, BrickShape};
use crate::error::{Print3dError, Result};

/// Una pieza especial: lo que cae dentro de sus cajas, y dónde va su ladrillo de enganche
#[derive(Debug, Clone)]
pub struct SpecialSpec {
    /// Cajas `[mínimo, máximo]` (mm, Y arriba); la pieza es lo del modelo dentro de ellas
    pub boxes: Vec<[[Real; 3]; 2]>,
    /// Punto sobre la cara plana que toca el cuerpo, donde va el ladrillo de enganche
    pub grip: [Real; 3],
    /// El ladrillo sale hacia arriba (una pata bajo el cuerpo) o hacia abajo (una cabeza que
    /// descansa sobre el cuerpo)
    pub up: bool,
    /// Tamaño del ladrillo de enganche, en botones
    pub studs: [u32; 2],
}

/// Resultado: el cuerpo para repartir en ladrillos y las piezas especiales
#[derive(Debug, Clone)]
pub struct MixedSplit {
    pub body: Mesh,
    /// Corrimiento de rejilla con que hay que repartir el cuerpo para que calce con los enganches
    pub offset: [Real; 2],
    pub specials: Vec<Mesh>,
}

fn largest(m: &Manifold) -> Option<Manifold> {
    m.decompose().into_iter().max_by(|a, b| a.volume().abs().total_cmp(&b.volume().abs()))
}

fn bad(m: impl Into<String>) -> Print3dError {
    Print3dError::InvalidConfig(m.into())
}

/// Separa las piezas especiales y deja el cuerpo listo para ladrillos. `offset`: corrimiento de
/// la rejilla sobre el modelo entero (fracción de botón en X y Z)
///
/// `symmetric`: el cuerpo queda igual a los dos lados del plano X = 0 (un animal caminando tiene
/// los hombros corridos; de ladrillos se arma mejor parejo), con la rejilla centrada en ese plano
pub fn mixed_split(mesh: &Mesh, system: &BrickSystem, fit: &BrickFit, offset: [Real; 2], specials: &[SpecialSpec], symmetric: bool) -> Result<MixedSplit> {
    let cs = system.cell_size();
    let bb = mesh.bounding_box();
    let solid = to_manifold(mesh)?;
    let mut g0 = [bb.min.x() - offset[0].rem_euclid(1.0) * cs[0], bb.min.y(), bb.min.z() - offset[1].rem_euclid(1.0) * cs[2]];
    if symmetric {
        // Una línea de la rejilla justo en el plano de simetría
        g0[0] = -((bb.max.x().abs().max(bb.min.x().abs()) / cs[0]).ceil() + 1.0) * cs[0];
    }
    // La rejilla del cuerpo nace de su punto más bajo: se corre la altura hasta que calce
    for _ in 0..4 {
        let (body, pieces) = split_at(&solid, g0, cs, specials, symmetric)?;
        let low = from_manifold(&body).bounding_box().min.y();
        let off = (low - g0[1]).rem_euclid(cs[1]);
        if off > 1e-4 && cs[1] - off > 1e-4 {
            g0[1] += off;
            continue;
        }
        return finish(body, pieces, g0, system, fit, specials);
    }
    Err(bad("las piezas especiales no calzan con la rejilla de ladrillos: mueve un poco los cortes"))
}

fn snap(g0: [Real; 3], cs: [Real; 3], a: usize, v: Real) -> Real {
    g0[a] + ((v - g0[a]) / cs[a]).round() * cs[a]
}

fn split_at(solid: &Manifold, g0: [Real; 3], cs: [Real; 3], specials: &[SpecialSpec], symmetric: bool) -> Result<(Manifold, Vec<Manifold>)> {
    let mut rest = solid.clone();
    let mut regions: Vec<Manifold> = Vec::new();
    let mut pieces = Vec::new();
    for (i, s) in specials.iter().enumerate() {
        let mut region: Option<Manifold> = None;
        for b in &s.boxes {
            let lo: [Real; 3] = std::array::from_fn(|a| snap(g0, cs, a, b[0][a]));
            let hi: [Real; 3] = std::array::from_fn(|a| snap(g0, cs, a, b[1][a]));
            if (0..3).any(|a| hi[a] - lo[a] < cs[a] * 0.5) {
                return Err(bad(format!("pieza especial {}: una caja no tiene tamaño", i + 1)));
            }
            let m = boxed(lo, hi);
            region = Some(match region {
                Some(r) => r.union(&m),
                None => m,
            });
        }
        let region = region.ok_or_else(|| bad(format!("pieza especial {}: faltan las cajas", i + 1)))?;
        let piece = largest(&rest.intersection(&region)).filter(|p| p.volume().abs() > 1.0).ok_or_else(|| bad(format!("pieza especial {}: ahí no hay nada del modelo", i + 1)))?;
        rest = rest.difference(&region);
        regions.push(region);
        pieces.push(piece);
    }
    if symmetric {
        // Lo de cada lado se copia al otro; el lugar de las piezas especiales queda libre
        let body = largest(&rest).ok_or_else(|| bad("las piezas especiales se llevaron todo el modelo"))?;
        rest = body.union(&body.mirror(Vec3::new(1.0, 0.0, 0.0)));
        for r in &regions {
            rest = rest.difference(r);
        }
    }
    let body = largest(&rest).ok_or_else(|| bad("las piezas especiales se llevaron todo el modelo"))?;
    Ok((body, pieces))
}

fn finish(mut body: Manifold, pieces: Vec<Manifold>, g0: [Real; 3], system: &BrickSystem, fit: &BrickFit, specials: &[SpecialSpec]) -> Result<MixedSplit> {
    let cs = system.cell_size();
    let p = system.pitch;
    let tall = system.brick_height();
    let mut out = Vec::new();
    for (i, (s, piece)) in specials.iter().zip(pieces).enumerate() {
        let [a, b] = [s.studs[0].max(1), s.studs[1].max(1)];
        let level = snap(g0, cs, 1, s.grip[1]);
        let (y0, y1) = if s.up { (level, level + tall) } else { (level - tall, level) };
        // El lugar macizo más cercano al punto pedido: cuerpo lleno donde entra el ladrillo y
        // pieza llena del otro lado de la cara, para que quede soldado
        let (gx, gz) = (snap(g0, cs, 0, s.grip[0] - a as Real * p * 0.5), snap(g0, cs, 2, s.grip[2] - b as Real * p * 0.5));
        let mut spots: Vec<(i32, i32)> = (-5..=5).flat_map(|i| (-5..=5).map(move |j| (i, j))).collect();
        spots.sort_by_key(|(i, j)| i * i + j * j);
        let mut found = None;
        for (i, j) in spots {
            let (x0, z0) = (gx + i as Real * p, gz + j as Real * p);
            let (x1, z1) = (x0 + a as Real * p, z0 + b as Real * p);
            let cell = boxed([x0, y0, z0], [x1, y1, z1]);
            let back = if s.up { boxed([x0, level - 2.0, z0], [x1, level, z1]) } else { boxed([x0, level, z0], [x1, level + 2.0, z1]) };
            if body.intersection(&cell).volume().abs() >= 0.9 * cell.volume().abs() && piece.intersection(&back).volume().abs() >= 0.9 * back.volume().abs() {
                found = Some((x0, z0, x1, z1, cell));
                break;
            }
        }
        let (x0, z0, x1, z1, cell) = found.ok_or_else(|| bad(format!("pieza especial {}: cerca de ese punto el cuerpo no es macizo para el ladrillo de enganche", i + 1)))?;
        let brick = to_manifold(&brick_mesh(system, &BrickShape::block(a, b, 3), fit)?)?.translate(Vec3::new(x0, y0, z0));
        let g = system.side_gap;
        let mut piece = piece;
        let weld = if s.up {
            // Macizo: nada se engancha por debajo, va soldado a la pieza
            boxed([x0 + g, level - 1.0, z0 + g], [x1 - g, y1 - 0.01, z1 - g])
        } else {
            // La pieza descansa sobre los botones del cuerpo: les deja su lugar donde hay cuerpo debajo
            let skin = body.intersection(&boxed([-1e6, level - 0.5, -1e6], [1e6, level, 1e6]));
            let m = from_manifold(&piece).bounding_box();
            let r = fit.stud_diameter(system) * 0.5 + 0.2;
            let mut holes: Option<Manifold> = None;
            let mut x = snap(g0, cs, 0, m.min.x()) + p * 0.5;
            while x < m.max.x() {
                let mut z = snap(g0, cs, 2, m.min.z()) + p * 0.5;
                while z < m.max.z() {
                    let probe = cyl_y(x, z, r, r, level - 0.4, level - 0.1);
                    if skin.intersection(&probe).volume().abs() > 0.5 * probe.volume().abs() {
                        let hole = cyl_y(x, z, r, r, level - 0.01, level + system.stud_height + 0.3);
                        holes = Some(match holes {
                            Some(h) => h.union(&hole),
                            None => hole,
                        });
                    }
                    z += p;
                }
                x += p;
            }
            if let Some(h) = holes {
                piece = piece.difference(&h);
            }
            boxed([x0 + g, level - system.wall, z0 + g], [x1 - g, level + 1.0, z1 - g])
        };
        body = body.difference(&cell);
        let whole = piece.union(&brick).union(&weld);
        let total = whole.volume().abs();
        let one = largest(&whole).ok_or_else(|| bad("pieza especial vacía"))?;
        if one.volume().abs() < 0.97 * total {
            return Err(bad(format!("pieza especial {}: el ladrillo de enganche no quedó unido a la pieza", i + 1)));
        }
        out.push(from_manifold(&one));
    }
    let body = from_manifold(&largest(&body).ok_or_else(|| bad("no quedó cuerpo"))?);
    let lo = body.bounding_box().min;
    let frac = |a: usize, v: Real| {
        let f = ((v - g0[a]) / cs[a]).rem_euclid(1.0);
        if f > 1.0 - 1e-6 { 0.0 } else { f }
    };
    Ok(MixedSplit { offset: [frac(0, lo.x()), frac(2, lo.z())], body, specials: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leg_comes_off_with_its_brick_and_the_body_keeps_the_hole() {
        let sys = BrickSystem::standard();
        let fit = BrickFit::fdm();
        // Cuerpo 6×6 botones y 2 ladrillos de alto, sobre una pata de 3×3 botones
        let body = boxed([0.0, 19.2, 0.0], [48.0, 38.4, 48.0]);
        let leg = boxed([8.0, 0.0, 8.0], [32.0, 19.3, 32.0]);
        let model = from_manifold(&body.union(&leg));
        let spec = SpecialSpec { boxes: vec![[[-100.0, -100.0, -100.0], [100.0, 19.0, 100.0]]], grip: [20.0, 19.0, 20.0], up: true, studs: [2, 2] };
        let r = mixed_split(&model, &sys, &fit, [0.0, 0.0], &[spec], false).unwrap();
        let v = |m: &Mesh| crate::compute_volume(m).abs();
        // El cuerpo pierde el hueco del ladrillo de enganche (2×2 botones, un ladrillo de alto)
        assert!((v(&r.body) - (48.0 * 48.0 * 19.2 - 16.0 * 16.0 * 9.6)).abs() < 5.0, "cuerpo {}", v(&r.body));
        // La pata sale con su ladrillo: más que la pata sola
        assert!(v(&r.specials[0]) > 24.0 * 24.0 * 19.2 + 1500.0, "pata {}", v(&r.specials[0]));
        assert_eq!(to_manifold(&r.specials[0]).unwrap().decompose().len(), 1);
        assert!(r.offset[0].abs() < 1e-6 && r.offset[1].abs() < 1e-6);
    }
}
