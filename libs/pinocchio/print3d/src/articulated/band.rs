//! Franja de una articulación: dos cortes locales paralelos en la misma parte
//!
//! Lo que queda entre los dos cortes se saca (ahí va el mecanismo). El ancho
//! decide cuánto puede doblar la articulación.

use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};

use super::local_cut::{local_cut, local_ring, pick_distance, LocalCutError, LocalRing};
use crate::capping::{point_in_polygon, P2};
use crate::contact::plane_basis;
use crate::{compute_volume, Plane};

/// Una franja: plano del medio, dirección y ancho (mm)
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Band {
    /// Centro de la franja (sobre el plano del medio)
    pub center: [Real; 3],
    /// Dirección de la franja (normal de los cortes)
    pub normal: [Real; 3],
    /// Distancia entre los dos cortes
    pub width: Real,
    /// Punto que marcó el usuario: elige la parte que se corta
    pub pick: [Real; 3],
}

impl Band {
    fn center_vec(&self) -> Vector3 {
        Vector3::new(self.center[0], self.center[1], self.center[2])
    }

    fn normal_vec(&self) -> Vector3 {
        Vector3::new(self.normal[0], self.normal[1], self.normal[2]).try_normalize().unwrap_or(Vector3::new(0.0, 0.0, 1.0))
    }

    fn pick_vec(&self) -> Vector3 {
        Vector3::new(self.pick[0], self.pick[1], self.pick[2])
    }

    /// Plano de cada borde: `-1` el de atrás, `1` el de adelante (0 el del medio)
    fn plane(&self, side: Real) -> Plane {
        let n = self.normal_vec();
        Plane::new(self.center_vec() + n * (side * self.width * 0.5), n)
    }
}

/// Lo que se ve de una franja antes de cortar
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BandPreview {
    /// Anillo del corte de atrás (contra la normal)
    pub back: LocalRing,
    /// Anillo del corte de adelante
    pub front: LocalRing,
    /// Radio del círculo más grande que cabe dentro de los dos anillos: el tamaño del mecanismo
    pub inner_radius: Real,
    /// Centro de ese círculo (sobre el plano del medio)
    pub inner_center: [Real; 3],
}

/// Resultado de cortar una franja
#[derive(Debug, Clone)]
pub struct BandCut {
    /// La parte más grande (el cuerpo)
    pub parent: Mesh,
    /// La parte que cuelga (la pata, la cola)
    pub child: Mesh,
    /// La rebanada que se saca
    pub removed: Mesh,
    /// La parte que cuelga queda del lado de la normal
    pub child_in_front: bool,
}

/// Qué tan lejos queda el punto marcado de lo que la franja cortaría en esa malla (0 = cae
/// adentro); `None` si la franja no la cruza
pub fn band_distance(mesh: &Mesh, band: &Band) -> Option<Real> {
    pick_distance(mesh, &band.plane(0.0), band.pick_vec())
}

/// Los dos anillos de la franja y el espacio que hay adentro, sin cortar
pub fn band_preview(mesh: &Mesh, band: &Band) -> Result<BandPreview, LocalCutError> {
    // Cortar de verdad es lo único que asegura que la rebanada no se salga de la franja
    band_cut(mesh, band)?;
    let pick = band.pick_vec();
    let back = local_ring(mesh, &band.plane(-1.0), pick)?;
    let front = local_ring(mesh, &band.plane(1.0), pick)?;
    let n = band.normal_vec();
    let (rb, cb) = inner_circle(&back, n);
    let (rf, cf) = inner_circle(&front, n);
    // El círculo del anillo más angosto, llevado al plano del medio
    let c = if rb <= rf { cb } else { cf };
    let c = c - n * (c - band.center_vec()).dot(&n);
    Ok(BandPreview { back, front, inner_radius: rb.min(rf), inner_center: [c.x(), c.y(), c.z()] })
}

/// Corta la franja: el cuerpo, la parte que cuelga y la rebanada del medio
pub fn band_cut(mesh: &Mesh, band: &Band) -> Result<BandCut, LocalCutError> {
    let pick = band.pick_vec();
    let first = local_cut(mesh, &band.plane(-1.0), pick)?;
    let second = local_cut(&first.front, &band.plane(1.0), pick)?;
    let (behind, ahead, removed) = (first.back, second.front, second.back);
    // La rebanada tiene que quedar entre los dos cortes: si no, un corte cayó en otra parte
    let (c, n) = (band.center_vec(), band.normal_vec());
    let tol = band.width * 1e-3 + 1e-6;
    if removed.vertices.iter().any(|v| ((v.position - c).dot(&n)).abs() > band.width * 0.5 + tol) {
        return Err(LocalCutError::BandLeaks);
    }
    let child_in_front = compute_volume(&ahead) < compute_volume(&behind);
    let (parent, child) = if child_in_front { (behind, ahead) } else { (ahead, behind) };
    Ok(BandCut { parent, child, removed, child_in_front })
}

/// Franja propuesta al hacer clic en `pick` (sobre la superficie, con su normal):
/// la dirección donde el corte es más chico (atraviesa la parte de lado a lado),
/// centrada en el anillo y con un ancho de un tercio de su grosor
pub fn suggest_band(mesh: &Mesh, pick: Vector3, surface_normal: Vector3) -> Result<Band, LocalCutError> {
    let ns = surface_normal.try_normalize().unwrap_or(Vector3::new(0.0, 0.0, 1.0));
    let (a, b) = plane_basis(ns);
    // Direcciones: girando alrededor de la normal de la superficie y algo inclinadas hacia ella.
    // Los planos contienen (casi) la normal: atraviesan la parte, no rozan la piel
    let dir = |theta: Real, phi: Real| (a * theta.cos() + b * theta.sin()) * phi.cos() + ns * phi.sin();
    let area = |d: Vector3| local_ring(mesh, &Plane::new(pick, d), pick).ok().map(|r| r.area).filter(|&a| a > 0.0);

    let mut best: Option<(Real, Real, Real)> = None;
    let deg = std::f64::consts::PI / 180.0;
    for i in 0..12 {
        for phi in [-30.0, 0.0, 30.0] {
            let (t, p) = (i as Real * 15.0 * deg, phi * deg);
            if let Some(s) = area(dir(t, p)).filter(|&s| best.is_none_or(|b| s < b.0)) {
                best = Some((s, t, p));
            }
        }
    }
    let (mut s, mut t, mut p) = best.ok_or(LocalCutError::NoRing)?;
    // Afinar alrededor de la mejor
    let (mut dt, mut dp) = (7.5 * deg, 15.0 * deg);
    for _ in 0..3 {
        let (t0, p0) = (t, p);
        for i in -1..=1 {
            for j in -1..=1 {
                let (tt, pp) = (t0 + i as Real * dt, (p0 + j as Real * dp).clamp(-45.0 * deg, 45.0 * deg));
                if let Some(v) = area(dir(tt, pp)).filter(|&v| v < s) {
                    (s, t, p) = (v, tt, pp);
                }
            }
        }
        dt *= 0.5;
        dp *= 0.5;
    }
    let normal = dir(t, p).normalize();
    let ring = local_ring(mesh, &Plane::new(pick, normal), pick)?;
    let thickness = 2.0 * (ring.area / std::f64::consts::PI).sqrt();
    Ok(Band { center: ring.centroid, normal: [normal.x(), normal.y(), normal.z()], width: (thickness / 3.0).max(1e-3), pick: [pick.x(), pick.y(), pick.z()] })
}

/// Franja en un punto con una dirección dada (por ejemplo, la de un hueso): el anillo que pasa por
/// el punto, centrada en él y con un ancho de un tercio de su grosor
pub fn band_at(mesh: &Mesh, point: Vector3, normal: Vector3) -> Result<Band, LocalCutError> {
    let n = normal.try_normalize().ok_or(LocalCutError::NoRing)?;
    let ring = local_ring(mesh, &Plane::new(point, n), point)?;
    let thickness = 2.0 * (ring.area / std::f64::consts::PI).sqrt();
    Ok(Band { center: ring.centroid, normal: [n.x(), n.y(), n.z()], width: (thickness / 3.0).max(1e-3), pick: [point.x(), point.y(), point.z()] })
}

/// Endereza una franja en su lugar: busca cerca de su dirección actual (hasta 40°)
/// la que deja el corte más chico y la vuelve a centrar en el anillo; el ancho no cambia
pub fn straighten_band(mesh: &Mesh, band: &Band) -> Result<Band, LocalCutError> {
    let (center, pick) = (band.center_vec(), band.pick_vec());
    let n0 = band.normal_vec();
    let (a, b) = plane_basis(n0);
    let area = |d: Vector3| local_ring(mesh, &Plane::new(center, d), pick).ok().map(|r| r.area).filter(|&a| a > 0.0);
    let deg = std::f64::consts::PI / 180.0;
    // Dirección por inclinación (cuánto se aparta de la actual) y rumbo (hacia dónde)
    let dir = |tilt: Real, heading: Real| n0 * tilt.cos() + (a * heading.cos() + b * heading.sin()) * tilt.sin();
    let (mut best, mut s) = (n0, area(n0).ok_or(LocalCutError::NoRing)?);
    for tilt in [10.0, 20.0, 30.0, 40.0] {
        for i in 0..12 {
            let d = dir(tilt * deg, i as Real * 30.0 * deg);
            if let Some(v) = area(d).filter(|&v| v < s) {
                (best, s) = (d, v);
            }
        }
    }
    // Afinar alrededor de la mejor
    let mut step = 5.0 * deg;
    for _ in 0..4 {
        let (u, v) = plane_basis(best);
        let base = best;
        for i in -1..=1 {
            for j in -1..=1 {
                let d = (base + u * (i as Real * step) + v * (j as Real * step)).normalize();
                if let Some(x) = area(d).filter(|&x| x < s) {
                    (best, s) = (d, x);
                }
            }
        }
        step *= 0.5;
    }
    // Misma orientación que antes (que no se den vuelta los lados)
    if best.dot(&n0) < 0.0 {
        best *= -1.0;
    }
    let ring = local_ring(mesh, &Plane::new(center, best), pick)?;
    Ok(Band { center: ring.centroid, normal: [best.x(), best.y(), best.z()], width: band.width, pick: band.pick })
}

/// Círculo más grande dentro de un anillo (con sus huecos): radio y centro
pub fn inner_circle(ring: &LocalRing, normal: Vector3) -> (Real, Vector3) {
    let origin = Vector3::new(ring.centroid[0], ring.centroid[1], ring.centroid[2]);
    let (u, v) = plane_basis(normal);
    let to2 = |p: &[Real; 3]| -> P2 {
        let r = Vector3::new(p[0], p[1], p[2]) - origin;
        (r.dot(&u), r.dot(&v))
    };
    let outer: Vec<P2> = ring.outer.iter().map(to2).collect();
    let holes: Vec<Vec<P2>> = ring.holes.iter().map(|h| h.iter().map(to2).collect()).collect();
    if outer.len() < 3 {
        return (0.0, origin);
    }
    let inside = |p: P2| point_in_polygon(p, &outer) && !holes.iter().any(|h| h.len() >= 3 && point_in_polygon(p, h));
    let edges = |poly: &[P2]| -> Vec<(P2, P2)> { (0..poly.len()).map(|i| (poly[i], poly[(i + 1) % poly.len()])).collect() };
    let mut all: Vec<(P2, P2)> = edges(&outer);
    for h in &holes {
        all.extend(edges(h));
    }
    let clearance = |p: P2| -> Real { if inside(p) { all.iter().map(|&(a, b)| seg_dist(p, a, b)).fold(Real::MAX, Real::min) } else { -1.0 } };

    let (mut lo, mut hi) = ((Real::MAX, Real::MAX), (Real::MIN, Real::MIN));
    for &(x, y) in &outer {
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let n = 40;
    let (sx, sy) = ((hi.0 - lo.0) / n as Real, (hi.1 - lo.1) / n as Real);
    let mut best = ((0.0, 0.0), -1.0);
    for i in 0..=n {
        for j in 0..=n {
            let p = (lo.0 + i as Real * sx, lo.1 + j as Real * sy);
            let c = clearance(p);
            if c > best.1 {
                best = (p, c);
            }
        }
    }
    // Afinar alrededor del mejor punto
    let (mut hx, mut hy) = (sx, sy);
    for _ in 0..12 {
        let c0 = best.0;
        for i in -2..=2 {
            for j in -2..=2 {
                let p = (c0.0 + i as Real * hx * 0.5, c0.1 + j as Real * hy * 0.5);
                let c = clearance(p);
                if c > best.1 {
                    best = (p, c);
                }
            }
        }
        hx *= 0.5;
        hy *= 0.5;
    }
    let ((x, y), r) = best;
    (r.max(0.0), origin + u * x + v * y)
}

fn seg_dist(p: P2, a: P2, b: P2) -> Real {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qy) = (a.0 + t * dx - p.0, a.1 + t * dy - p.1);
    (qx * qx + qy * qy).sqrt()
}
