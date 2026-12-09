//! Pieza encajada: una parte del modelo que sale como pieza aparte y entra en un rebaje
//!
//! Sirve para lo que no cuelga de un «cuello» que una franja pueda cortar (una oreja pegada a la
//! cabeza, un ojo, un parche de otro color): se marca el contorno mirando de frente, la pieza es
//! lo que hay del piso hacia afuera dentro de ese contorno, y en el cuerpo queda el rebaje con
//! holgura y los agujeros de los pernos que la sujetan.

use manifold_rust::manifold::Manifold;
use manifold_rust::types::MeshGL64;
use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;

use super::mechanisms::{check, from_manifold, to_manifold, MechanismError};
use crate::contact::plane_basis;

/// Dónde va una pieza encajada
#[derive(Debug, Clone)]
pub struct Inlay {
    /// Contorno, mirando de frente (puntos cerca de la superficie; se usa su envolvente convexa)
    pub outline: Vec<[Real; 3]>,
    /// Hacia afuera del modelo: por ahí entra y sale la pieza
    pub outward: [Real; 3],
    /// Cuánto se mete el piso del rebaje, desde el punto más hundido del contorno (mm)
    pub depth: Real,
    /// Diámetro de los pernos (mm; 0 = sin pernos, entra solo por el rebaje)
    pub peg: Real,
}

/// Resultado: el cuerpo con el rebaje y la pieza
#[derive(Debug, Clone)]
pub struct InlayCut {
    pub body: Mesh,
    pub piece: Mesh,
    /// Volumen de la pieza (mm³)
    pub volume: Real,
}

type P2 = [Real; 2];

/// Envolvente convexa, antihoraria
fn hull(mut pts: Vec<P2>) -> Vec<P2> {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: P2, a: P2, b: P2| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut h: Vec<P2> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = h.len();
        let iter: Box<dyn Iterator<Item = &P2>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while h.len() >= start + 2 && cross(h[h.len() - 2], h[h.len() - 1], p) <= 1e-12 {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
    }
    h
}

/// Polígono convexo antihorario agrandado `d` hacia afuera (cada lado se corre y se cruzan)
fn grow(poly: &[P2], d: Real) -> Vec<P2> {
    let n = poly.len();
    let line = |i: usize| -> (P2, P2) {
        let (a, b) = (poly[i], poly[(i + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let l = (dx * dx + dy * dy).sqrt().max(1e-12);
        // Afuera de un antihorario queda a la derecha del avance
        ([a[0] + dy / l * d, a[1] - dx / l * d], [dx / l, dy / l])
    };
    (0..n)
        .map(|i| {
            let (p, r) = line((i + n - 1) % n);
            let (q, s) = line(i);
            let den = r[0] * s[1] - r[1] * s[0];
            if den.abs() < 1e-9 {
                return q;
            }
            let t = ((q[0] - p[0]) * s[1] - (q[1] - p[1]) * s[0]) / den;
            [p[0] + r[0] * t, p[1] + r[1] * t]
        })
        .collect()
}

/// Prisma de un polígono convexo antihorario, de `t0` a `t1` a lo largo de `w`
fn prism(poly: &[P2], o: Vector3, u: Vector3, v: Vector3, w: Vector3, t0: Real, t1: Real) -> Manifold {
    let n = poly.len();
    let mut props = Vec::with_capacity(n * 6);
    for t in [t0, t1] {
        for a in poly {
            let p = o + u * a[0] + v * a[1] + w * t;
            props.extend([p.x(), p.y(), p.z()]);
        }
    }
    let mut tris: Vec<u64> = Vec::new();
    for i in 1..n - 1 {
        tris.extend([n, n + i, n + i + 1].map(|x| x as u64));
        tris.extend([0, i + 1, i].map(|x| x as u64));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        tris.extend([i, j, n + j].map(|x| x as u64));
        tris.extend([i, n + j, n + i].map(|x| x as u64));
    }
    Manifold::from_mesh_gl64(&MeshGL64 { num_prop: 3, vert_properties: props, tri_verts: tris, ..Default::default() })
}

/// Lo más grande de un sólido, sin astillas
fn largest(m: &Manifold) -> Option<Manifold> {
    m.decompose().into_iter().max_by(|a, b| a.volume().abs().total_cmp(&b.volume().abs()))
}

/// Separa la pieza encajada y deja el rebaje en el cuerpo. `clearance`: holgura a los lados
///
/// La pieza tiene que salir de una sola parte y maciza donde van los pernos. Una oreja es una
/// lámina separada de la cabeza: con poco rebaje quedaría la lámina suelta de su base, así que el
/// rebaje se va haciendo más hondo (hasta 12 mm más) hasta que la pieza sale entera.
pub fn inlay_cut(mesh: &Mesh, inlay: &Inlay, clearance: Real) -> Result<InlayCut, MechanismError> {
    let mut last = None;
    for extra in 0..=8 {
        let mut deeper = inlay.clone();
        deeper.depth = inlay.depth.max(0.0) + 1.5 * extra as Real;
        match inlay_cut_at(mesh, &deeper, clearance) {
            Ok(cut) => return Ok(cut),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or(MechanismError::Boolean { message: "la pieza encajada no se pudo armar".into() }))
}

fn inlay_cut_at(mesh: &Mesh, inlay: &Inlay, clearance: Real) -> Result<InlayCut, MechanismError> {
    let fail = |m: &str| MechanismError::Boolean { message: m.to_string() };
    let w = Vector3::new(inlay.outward[0], inlay.outward[1], inlay.outward[2]).try_normalize().ok_or_else(|| fail("la pieza encajada no tiene dirección"))?;
    let (u, v) = plane_basis(w);
    // Que (u, v, w) sea derecha: así el antihorario mira hacia afuera
    let v = if u.cross(&v).dot(&w) < 0.0 { v * -1.0 } else { v };
    let pts: Vec<Vector3> = inlay.outline.iter().map(|p| Vector3::new(p[0], p[1], p[2])).collect();
    if pts.len() < 3 {
        return Err(fail("el contorno de la pieza encajada necesita al menos 3 puntos"));
    }
    let o = pts[0];
    let low = pts.iter().map(|p| (*p - o).dot(&w)).fold(Real::MAX, Real::min);
    let floor = low - inlay.depth.max(0.0);
    let poly = hull(pts.iter().map(|p| [(*p - o).dot(&u), (*p - o).dot(&v)]).collect());
    if poly.len() < 3 {
        return Err(fail("el contorno de la pieza encajada no encierra área"));
    }
    // Hasta afuera del modelo
    let reach = mesh.vertices.iter().map(|x| (x.position - o).dot(&w)).fold(floor + 1.0, Real::max) + 1.0;

    let solid = to_manifold(mesh)?;
    let whole = check(solid.intersection(&prism(&poly, o, u, v, w, floor, reach)))?;
    if whole.volume().abs() < 1.0 {
        return Err(fail("ahí no hay nada del modelo para la pieza encajada"));
    }
    let mut piece = whole;
    let hole = prism(&grow(&poly, clearance.max(0.0)), o, u, v, w, floor, reach);
    let mut body = check(solid.difference(&hole))?;

    // Pernos: dos, lo más separados posible, donde hay material macizo a los dos lados del piso
    if inlay.peg > 0.0 {
        let r = inlay.peg * 0.5;
        let len = (inlay.peg * 1.2).max(3.0);
        let circle = |at: P2, rad: Real| -> Vec<P2> {
            (0..24)
                .map(|i| {
                    let a = i as Real / 24.0 * std::f64::consts::TAU as Real;
                    [at[0] + rad * a.cos(), at[1] + rad * a.sin()]
                })
                .collect()
        };
        // Lo macizo alrededor del piso, una sola vez: ahí se prueban los lugares
        let core = check(solid.intersection(&prism(&poly, o, u, v, w, floor - len, floor + 0.6)))?;
        let n = poly.len();
        let margin = |p: P2| -> Real {
            (0..n)
                .map(|i| {
                    let (a, b) = (poly[i], poly[(i + 1) % n]);
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    ((p[0] - a[0]) * -dy + (p[1] - a[1]) * dx) / dx.hypot(dy).max(1e-12)
                })
                .fold(Real::MAX, Real::min)
        };
        let (lo, hi) = poly.iter().fold(([Real::MAX; 2], [Real::MIN; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]));
        let step = (r * 0.8).max(1.0);
        let mut spots: Vec<P2> = Vec::new();
        let mut x = lo[0];
        while x <= hi[0] {
            let mut y = lo[1];
            while y <= hi[1] {
                let at = [x, y];
                if margin(at) >= r + 1.2 {
                    let pin = prism(&circle(at, r), o, u, v, w, floor - len, floor + 0.6);
                    if pin.intersection(&core).volume().abs() >= 0.97 * pin.volume().abs() {
                        spots.push(at);
                    }
                }
                y += step;
            }
            x += step;
        }
        if spots.is_empty() {
            return Err(fail("no hay dónde poner los pernos de la pieza encajada: hazla más honda o sin pernos"));
        }
        // El par más separado (uno solo si no caben dos sin tocarse)
        let mut pair = (spots[0], spots[0]);
        let mut best = 0.0;
        for (i, a) in spots.iter().enumerate() {
            for b in &spots[i + 1..] {
                let d = (a[0] - b[0]).hypot(a[1] - b[1]);
                if d > best {
                    best = d;
                    pair = (*a, *b);
                }
            }
        }
        let chosen = if best >= 2.0 * r + 2.0 { vec![pair.0, pair.1] } else { vec![pair.0] };
        for at in chosen {
            piece = check(piece.union(&prism(&circle(at, r), o, u, v, w, floor - len, floor + 0.3)))?;
            body = check(body.difference(&prism(&circle(at, r + clearance * 0.5), o, u, v, w, floor - len - 0.5, floor + 0.01)))?;
        }
    }
    let body = largest(&body).ok_or_else(|| fail("la pieza encajada se llevó todo el cuerpo"))?;
    // De una sola parte: las astillas se botan, pero si queda algo grande suelto no sirve
    let total = piece.volume().abs();
    let piece = largest(&piece).ok_or_else(|| fail("la pieza encajada quedó vacía"))?;
    let volume = piece.volume().abs();
    if volume < 0.97 * total {
        return Err(fail("la pieza encajada queda en partes sueltas: hazla más honda"));
    }
    Ok(InlayCut { body: from_manifold(&body), piece: from_manifold(&piece), volume })
}

/// Marco de una pieza encajada: origen, ejes, contorno convexo y altura del piso
fn frame(inlay: &Inlay) -> Result<(Vector3, Vector3, Vector3, Vector3, Vec<P2>, Real), MechanismError> {
    let fail = |m: &str| MechanismError::Boolean { message: m.to_string() };
    let w = Vector3::new(inlay.outward[0], inlay.outward[1], inlay.outward[2]).try_normalize().ok_or_else(|| fail("la pieza encajada no tiene dirección"))?;
    let (u, v) = plane_basis(w);
    let v = if u.cross(&v).dot(&w) < 0.0 { v * -1.0 } else { v };
    let pts: Vec<Vector3> = inlay.outline.iter().map(|p| Vector3::new(p[0], p[1], p[2])).collect();
    if pts.len() < 3 {
        return Err(fail("el contorno de la pieza encajada necesita al menos 3 puntos"));
    }
    let o = pts[0];
    let low = pts.iter().map(|p| (*p - o).dot(&w)).fold(Real::MAX, Real::min);
    let poly = hull(pts.iter().map(|p| [(*p - o).dot(&u), (*p - o).dot(&v)]).collect());
    if poly.len() < 3 {
        return Err(fail("el contorno de la pieza encajada no encierra área"));
    }
    Ok((o, u, v, w, poly, low - inlay.depth.max(0.0)))
}

/// Parte pegada que se mueve con otra pieza (una oreja que cae sobre el hombro y va con la
/// cabeza): se saca del modelo antes de cortar las articulaciones, para que no las estorbe.
/// Devuelve el modelo sin ella y la parte
pub fn flap_split(mesh: &Mesh, inlay: &Inlay) -> Result<(Mesh, Mesh), MechanismError> {
    let fail = |m: &str| MechanismError::Boolean { message: m.to_string() };
    let (o, u, v, w, poly, floor) = frame(inlay)?;
    let reach = mesh.vertices.iter().map(|x| (x.position - o).dot(&w)).fold(floor + 1.0, Real::max) + 1.0;
    let solid = to_manifold(mesh)?;
    // Un pelo más grande que el hueco: al volver a unirla se traslapa y queda soldada
    let flap = check(solid.intersection(&prism(&grow(&poly, 0.05), o, u, v, w, floor - 0.05, reach)))?;
    if flap.volume().abs() < 1.0 {
        return Err(fail("ahí no hay nada del modelo para la parte pegada"));
    }
    let rest = check(solid.difference(&prism(&poly, o, u, v, w, floor, reach)))?;
    let rest = largest(&rest).ok_or_else(|| fail("la parte pegada se llevó todo el modelo"))?;
    Ok((from_manifold(&rest), from_manifold(&flap)))
}

/// Suelda la parte pegada a la pieza con la que se mueve. Lo que no queda unido se bota; si es
/// casi todo, la parte no tocaba esa pieza
pub fn flap_join(part: &Mesh, flap: &Mesh) -> Result<Mesh, MechanismError> {
    let fail = |m: &str| MechanismError::Boolean { message: m.to_string() };
    let (a, b) = (to_manifold(part)?, to_manifold(flap)?);
    let all = check(a.union(&b))?;
    let one = largest(&all).ok_or_else(|| fail("la parte pegada quedó vacía"))?;
    if one.volume().abs() < a.volume().abs() + 0.5 * b.volume().abs() {
        return Err(fail("la parte pegada no toca la pieza con la que se mueve: hazla más honda"));
    }
    Ok(from_manifold(&one))
}

/// Deja en otra pieza el espacio (`gap` mm) para que la parte pegada pase por encima sin rozar
pub fn flap_clear(part: &Mesh, inlay: &Inlay, gap: Real) -> Result<Mesh, MechanismError> {
    let (o, u, v, w, poly, floor) = frame(inlay)?;
    let reach = part.vertices.iter().map(|x| (x.position - o).dot(&w)).fold(floor + 1.0, Real::max) + 1.0;
    let solid = to_manifold(part)?;
    let cut = check(solid.difference(&prism(&grow(&poly, gap.max(0.0)), o, u, v, w, floor - gap.max(0.0), reach)))?;
    Ok(largest(&cut).map(|m| from_manifold(&m)).unwrap_or_else(|| part.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(lo: [Real; 3], hi: [Real; 3]) -> Mesh {
        let p = |x: usize, y: usize, z: usize| Vector3::new([lo[0], hi[0]][x], [lo[1], hi[1]][y], [lo[2], hi[2]][z]);
        let v = vec![p(0, 0, 0), p(1, 0, 0), p(1, 1, 0), p(0, 1, 0), p(0, 0, 1), p(1, 0, 1), p(1, 1, 1), p(0, 1, 1)];
        let t = vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        Mesh::from_triangles(&v, &t)
    }

    #[test]
    fn inlay_takes_a_plug_and_leaves_a_pocket() {
        let block = cube([0.0; 3], [40.0, 40.0, 20.0]);
        let total = 40.0 * 40.0 * 20.0;
        // Un cuadrado de 10 mm en la cara de arriba, 4 mm de hondo
        let outline = vec![[15.0, 15.0, 20.0], [25.0, 15.0, 20.0], [25.0, 25.0, 20.0], [15.0, 25.0, 20.0]];
        let plain = inlay_cut(&block, &Inlay { outline: outline.clone(), outward: [0.0, 0.0, 1.0], depth: 4.0, peg: 0.0 }, 0.2).unwrap();
        assert!((plain.volume - 400.0).abs() < 1.0, "pieza {}", plain.volume);
        let body = crate::compute_volume(&plain.body).abs();
        assert!((body - (total - 10.4 * 10.4 * 4.0)).abs() < 2.0, "cuerpo {body}");

        // Con pernos: la pieza crece y el cuerpo pierde los agujeros
        let pegged = inlay_cut(&block, &Inlay { outline, outward: [0.0, 0.0, 1.0], depth: 4.0, peg: 3.0 }, 0.2).unwrap();
        assert!(pegged.volume > plain.volume + 20.0, "pernos {}", pegged.volume);
        assert!(crate::compute_volume(&pegged.body).abs() < body - 20.0);
    }

    #[test]
    fn a_flap_standing_off_the_body_gets_a_deeper_pocket() {
        // Un bloque y, encima, una lámina unida solo por un pie angosto (como una oreja)
        let block = to_manifold(&cube([0.0; 3], [40.0, 40.0, 20.0])).unwrap();
        let foot = to_manifold(&cube([18.0, 18.0, 19.0], [22.0, 22.0, 24.0])).unwrap();
        let flap = to_manifold(&cube([10.0, 10.0, 23.0], [30.0, 30.0, 26.0])).unwrap();
        let model = from_manifold(&block.union(&foot).union(&flap));
        let outline = vec![[8.0, 8.0, 20.0], [32.0, 8.0, 20.0], [32.0, 32.0, 20.0], [8.0, 32.0, 20.0]];
        // Con 0 mm de rebaje los pernos nacerían del aire bajo la lámina: tiene que ir más hondo
        let cut = inlay_cut(&model, &Inlay { outline, outward: [0.0, 0.0, 1.0], depth: 0.0, peg: 4.0 }, 0.2).unwrap();
        let m = to_manifold(&cut.piece).unwrap();
        assert_eq!(m.decompose().len(), 1, "la pieza sale entera");
        assert!(cut.volume > 20.0 * 20.0 * 3.0 + 24.0 * 24.0 * 1.0, "lleva base: {}", cut.volume);
    }

    #[test]
    fn a_flap_leaves_the_model_and_welds_back() {
        let block = to_manifold(&cube([0.0; 3], [40.0, 40.0, 20.0])).unwrap();
        let flap = to_manifold(&cube([10.0, 10.0, 19.0], [30.0, 30.0, 26.0])).unwrap();
        let model = from_manifold(&block.union(&flap));
        let whole = crate::compute_volume(&model).abs();
        let inlay = Inlay { outline: vec![[8.0, 8.0, 20.0], [32.0, 8.0, 20.0], [32.0, 32.0, 20.0], [8.0, 32.0, 20.0]], outward: [0.0, 0.0, 1.0], depth: 2.0, peg: 0.0 };
        let (rest, part) = flap_split(&model, &inlay).unwrap();
        assert!(crate::compute_volume(&rest).abs() < whole - 20.0 * 20.0 * 6.0);
        let back = flap_join(&rest, &part).unwrap();
        assert!((crate::compute_volume(&back).abs() - whole).abs() < 1.0, "vuelve entero");
        // A otra pieza le deja el paso libre
        let cleared = flap_clear(&rest, &inlay, 1.0).unwrap();
        assert!(crate::compute_volume(&cleared).abs() < crate::compute_volume(&rest).abs() - 100.0);
    }

    #[test]
    fn inlay_outside_the_model_fails() {
        let block = cube([0.0; 3], [40.0, 40.0, 20.0]);
        let outline = vec![[115.0, 15.0, 20.0], [125.0, 15.0, 20.0], [125.0, 25.0, 20.0], [115.0, 25.0, 20.0]];
        assert!(inlay_cut(&block, &Inlay { outline, outward: [0.0, 0.0, 1.0], depth: 4.0, peg: 0.0 }, 0.2).is_err());
    }
}
