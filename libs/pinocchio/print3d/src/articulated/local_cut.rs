//! Corte local: corta solo la parte del modelo que rodea el punto elegido
//!
//! Un plano cruza el modelo en varios anillos separados (uno por pata, otro
//! por la cola…). El corte por plano de siempre corta todos; este solo corta
//! el anillo más cercano al punto elegido (con sus huecos, si la parte es
//! hueca) y deja el resto del modelo igual.
//!
//! Pasos:
//! 1. Clasificar los vértices a cada lado del plano.
//! 2. Agrupar los triángulos que cruzan el plano en anillos: dos triángulos
//!    están en el mismo anillo si comparten un borde que cruza el plano.
//! 3. Elegir el anillo del punto (si el punto cae en un hueco, el anillo de
//!    afuera) y sumarle los anillos que quedan dentro de él.
//! 4. Partir solo los triángulos de esos anillos y separar la malla
//!    recorriendo vecinos sin pasar por el corte. Si los dos lados siguen
//!    unidos por otro camino, el anillo no aísla la parte y no se corta.
//! 5. Tapar el corte por los dos lados.

use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::capping::{build_loops, cap_triangles, point_in_polygon, signed_area, P2};
use crate::contact::plane_basis;
use crate::slicer::MeshBuilder;
use crate::Plane;

/// Tolerancia para decidir si un vértice está sobre el plano
const EPSILON: Real = 1e-6;

/// Por qué no se pudo hacer un corte local
#[derive(Error, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum LocalCutError {
    /// La malla no tiene triángulos
    #[error("la malla está vacía")]
    EmptyMesh,
    /// El plano no cruza el modelo
    #[error("el plano no cruza el modelo")]
    NoRing,
    /// El anillo del corte no cierra (la malla tiene un agujero ahí)
    #[error("el corte no cierra: la malla tiene un agujero en esa zona; repárala o mueve el corte")]
    OpenRing,
    /// El anillo elegido se cruza con otro (dos partes que se tocan, como la cola pegada a una pierna)
    #[error("ahí el corte toca otra parte del modelo; mueve o inclina el corte")]
    RingsTouch,
    /// Cortar el anillo no deja la parte suelta (sigue unida por otro lado, típico en hombros)
    #[error("ese corte no separa la parte: sigue unida por otro lado; mueve o inclina el corte")]
    NotSeparated,
    /// La franja se sale de la parte (un borde cae en el cuerpo): lo que se sacaría no es solo la franja
    #[error("la franja se mete en otra parte del modelo; hazla más angosta o muévela")]
    BandLeaks,
}

/// Anillo elegido para el corte, en el plano
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRing {
    /// Contorno de afuera
    pub outer: Vec<[Real; 3]>,
    /// Contornos que quedan dentro (huecos de una parte hueca, piezas internas)
    pub holes: Vec<Vec<[Real; 3]>>,
    /// Área de la tapa (sin los huecos)
    pub area: Real,
    /// Centro de la tapa
    pub centroid: [Real; 3],
}

/// Resultado de un corte local
#[derive(Debug, Clone)]
pub struct LocalCut {
    /// Lo que queda del lado de la normal del plano
    pub front: Mesh,
    /// Lo que queda del otro lado
    pub back: Mesh,
    /// El anillo que se cortó
    pub ring: LocalRing,
}

/// Anillo que se cortaría con ese plano y ese punto, sin cortar nada (vista previa)
pub fn local_ring(mesh: &Mesh, plane: &Plane, pick: Vector3) -> Result<LocalRing, LocalCutError> {
    let section = Section::new(mesh, plane)?;
    let group = section.select(pick)?;
    Ok(section.ring_info(&group))
}

/// Qué tan lejos queda `pick` del anillo más cercano que ese plano corta en la malla (0 si cae
/// adentro de uno); `None` si el plano no la cruza. Sirve para saber a cuál de varias piezas le
/// toca un corte
pub fn pick_distance(mesh: &Mesh, plane: &Plane, pick: Vector3) -> Option<Real> {
    let section = Section::new(mesh, plane).ok()?;
    let p = section.to2(pick);
    section
        .rings
        .iter()
        .map(|r| {
            if r.loop2.len() >= 3 && point_in_polygon(p, &r.loop2) {
                return 0.0;
            }
            let m = r.loop2.len();
            (0..m).map(|i| seg_dist(p, r.loop2[i], r.loop2[(i + 1) % m])).fold(Real::MAX, Real::min)
        })
        .min_by(Real::total_cmp)
}

/// Corta solo el anillo del modelo más cercano a `pick`
///
/// `pick` es el punto que marcó el usuario (sobre la superficie, cerca del
/// plano); se usa su proyección sobre el plano.
pub fn local_cut(mesh: &Mesh, plane: &Plane, pick: Vector3) -> Result<LocalCut, LocalCutError> {
    let section = Section::new(mesh, plane)?;
    let group = section.select(pick)?;
    let (front, back) = section.split(&group)?;
    Ok(LocalCut { front, back, ring: section.ring_info(&group) })
}

/// Un anillo: triángulos que cruzan el plano, unidos por bordes que cruzan
struct Ring {
    faces: Vec<usize>,
    segments: Vec<(Vector3, Vector3)>,
    /// Contorno más grande, en 3D y en el plano
    loop3: Vec<Vector3>,
    loop2: Vec<P2>,
    area: Real,
    min: P2,
    max: P2,
}

struct Section<'a> {
    mesh: &'a Mesh,
    origin: Vector3,
    normal: Vector3,
    u: Vector3,
    v: Vector3,
    tol: Real,
    /// Vértices de cada triángulo
    tris: Vec<[usize; 3]>,
    /// Triángulo dueño de cada media arista
    edge_face: Vec<usize>,
    /// Distancia con signo de cada vértice al plano
    dist: Vec<Real>,
    /// Lado de cada vértice (los que están sobre el plano cuentan adelante)
    front: Vec<bool>,
    /// Anillo de cada triángulo que cruza el plano
    ring_of: Vec<Option<usize>>,
    rings: Vec<Ring>,
}

impl<'a> Section<'a> {
    fn new(mesh: &'a Mesh, plane: &Plane) -> Result<Self, LocalCutError> {
        if mesh.faces.is_empty() {
            return Err(LocalCutError::EmptyMesh);
        }
        let (origin, normal) = (plane.origin_vec(), plane.normal_vec());
        let (u, v) = plane_basis(normal);
        let scale = mesh.vertices.iter().fold(0.0 as Real, |m, p| m.max(p.position.x().abs()).max(p.position.y().abs()).max(p.position.z().abs()));
        let tol = (scale * 1e-9).max(1e-9);

        let mut tris = Vec::with_capacity(mesh.faces.len());
        let mut edge_face = vec![usize::MAX; mesh.edges.len()];
        for (f, &e0) in mesh.faces.iter().enumerate() {
            let e1 = mesh.edges[e0].next;
            let e2 = mesh.edges[e1].next;
            tris.push([mesh.edges[e0].vertex, mesh.edges[e1].vertex, mesh.edges[e2].vertex]);
            for e in [e0, e1, e2] {
                edge_face[e] = f;
            }
        }
        let dist: Vec<Real> = mesh.vertices.iter().map(|p| plane.signed_distance(p.position)).collect();
        let front: Vec<bool> = dist.iter().map(|&d| d >= -EPSILON).collect();

        let mut s = Self { mesh, origin, normal, u, v, tol, tris, edge_face, dist, front, ring_of: Vec::new(), rings: Vec::new() };
        s.build_rings();
        if s.rings.is_empty() {
            return Err(LocalCutError::NoRing);
        }
        Ok(s)
    }

    fn crossing(&self, f: usize) -> bool {
        let [a, b, c] = self.tris[f];
        !(self.front[a] == self.front[b] && self.front[b] == self.front[c])
    }

    /// Las tres medias aristas de un triángulo con sus extremos (origen, destino)
    fn half_edges(&self, f: usize) -> [(usize, usize, usize); 3] {
        let e0 = self.mesh.faces[f];
        let e1 = self.mesh.edges[e0].next;
        let e2 = self.mesh.edges[e1].next;
        let [a, b, c] = self.tris[f];
        // La media arista lleva al vértice `vertex`: e1 va de a a b, e2 de b a c, e0 de c a a
        [(e1, a, b), (e2, b, c), (e0, c, a)]
    }

    /// Triángulo del otro lado de una media arista
    fn twin_face(&self, e: usize) -> Option<usize> {
        self.mesh.edges[e].twin.map(|t| self.edge_face[t]).filter(|&g| g != usize::MAX)
    }

    /// Punto donde el borde (i, j) cruza el plano; igual sin importar el orden
    fn edge_point(&self, i: usize, j: usize) -> Vector3 {
        let (p, q) = if i < j { (i, j) } else { (j, i) };
        let (dp, dq) = (self.dist[p], self.dist[q]);
        let t = if (dp - dq).abs() < 1e-300 { 0.5 } else { (dp / (dp - dq)).clamp(0.0, 1.0) };
        let (a, b) = (self.mesh.vertices[p].position, self.mesh.vertices[q].position);
        a + (b - a) * t
    }

    fn to2(&self, p: Vector3) -> P2 {
        let r = p - self.origin;
        (r.dot(&self.u), r.dot(&self.v))
    }

    fn build_rings(&mut self) {
        let n = self.tris.len();
        let mut uf = UnionFind::new(n);
        for f in 0..n {
            if !self.crossing(f) {
                continue;
            }
            for (e, a, b) in self.half_edges(f) {
                if let Some(g) = self.twin_face(e).filter(|_| self.front[a] != self.front[b]) {
                    uf.union(f, g);
                }
            }
        }
        let mut ring_of = vec![None; n];
        let mut root_ring: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for f in (0..n).filter(|&f| self.crossing(f)) {
            let r = uf.find(f);
            let id = *root_ring.entry(r).or_insert_with(|| {
                groups.push(Vec::new());
                groups.len() - 1
            });
            groups[id].push(f);
            ring_of[f] = Some(id);
        }
        self.ring_of = ring_of;
        self.rings = groups
            .into_iter()
            .map(|faces| {
                let segments: Vec<(Vector3, Vector3)> = faces
                    .iter()
                    .map(|&f| {
                        let mut pts = self.half_edges(f).into_iter().filter(|&(_, a, b)| self.front[a] != self.front[b]).map(|(_, a, b)| self.edge_point(a, b));
                        let p = pts.next().unwrap_or_else(Vector3::zero);
                        (p, pts.next().unwrap_or(p))
                    })
                    .collect();
                let loops = build_loops(&segments, self.tol);
                let best = loops
                    .iter()
                    .map(|l| {
                        let l2: Vec<P2> = l.iter().map(|&p| self.to2(p)).collect();
                        let a = signed_area(&l2).abs();
                        (l.clone(), l2, a)
                    })
                    .max_by(|x, y| x.2.total_cmp(&y.2));
                let (loop3, loop2, area) = best.unwrap_or_else(|| {
                    // Sin contorno cerrado: se usan los puntos sueltos para elegir y avisar
                    let pts: Vec<Vector3> = segments.iter().flat_map(|s| [s.0, s.1]).collect();
                    let p2 = pts.iter().map(|&p| self.to2(p)).collect();
                    (pts, p2, 0.0)
                });
                let (mut min, mut max) = ((Real::MAX, Real::MAX), (Real::MIN, Real::MIN));
                for &(x, y) in &loop2 {
                    min = (min.0.min(x), min.1.min(y));
                    max = (max.0.max(x), max.1.max(y));
                }
                Ring { faces, segments, loop3, loop2, area, min, max }
            })
            .collect();
    }

    /// `a` está entero dentro de `b` (en el plano), sin cruzarlo
    fn inside(&self, a: usize, b: usize) -> bool {
        let (ra, rb) = (&self.rings[a], &self.rings[b]);
        a != b
            && rb.area > ra.area
            && !ra.loop2.is_empty()
            && rb.loop2.len() >= 3
            && rb.min.0 <= ra.min.0
            && rb.min.1 <= ra.min.1
            && rb.max.0 >= ra.max.0
            && rb.max.1 >= ra.max.1
            && point_in_polygon(ra.loop2[0], &rb.loop2)
            && !loops_cross(&ra.loop2, &rb.loop2)
    }

    /// Anillos que se cortan: el del punto (o el de afuera si el punto cae en
    /// un hueco) y los que quedan dentro de él
    fn select(&self, pick: Vector3) -> Result<Vec<usize>, LocalCutError> {
        let p = self.to2(pick);
        let dist_to = |r: &Ring| -> Real {
            if r.loop2.len() >= 3 && point_in_polygon(p, &r.loop2) {
                return 0.0;
            }
            let m = r.loop2.len();
            (0..m).map(|i| seg_dist(p, r.loop2[i], r.loop2[(i + 1) % m])).fold(Real::MAX, Real::min)
        };
        // El más cercano; si hay empate (el punto adentro de varios), el más chico
        let mut chosen = (0..self.rings.len())
            .min_by(|&a, &b| dist_to(&self.rings[a]).total_cmp(&dist_to(&self.rings[b])).then(self.rings[a].area.total_cmp(&self.rings[b].area)))
            .ok_or(LocalCutError::NoRing)?;
        // Si es un hueco (está dentro de un número impar de anillos), subir al de afuera
        let containers = |r: usize| -> Vec<usize> { (0..self.rings.len()).filter(|&o| self.inside(r, o)).collect() };
        let around = containers(chosen);
        if around.len() % 2 == 1 {
            chosen = *around.iter().min_by(|&&a, &&b| self.rings[a].area.total_cmp(&self.rings[b].area)).unwrap_or(&chosen);
        }
        if self.rings[chosen].area == 0.0 {
            return Err(LocalCutError::OpenRing);
        }
        let mut group = vec![chosen];
        group.extend((0..self.rings.len()).filter(|&r| self.inside(r, chosen)));

        // Un anillo de afuera que se cruza con el elegido: dos partes que se tocan
        let outer_of_chosen = containers(chosen);
        let c = &self.rings[chosen];
        for (r, other) in self.rings.iter().enumerate() {
            if group.contains(&r) || outer_of_chosen.contains(&r) {
                continue;
            }
            if other.max.0 < c.min.0 || other.min.0 > c.max.0 || other.max.1 < c.min.1 || other.min.1 > c.max.1 {
                continue;
            }
            if loops_cross(&c.loop2, &other.loop2) {
                return Err(LocalCutError::RingsTouch);
            }
        }
        // Todo borde que cruza debe tener vecino: si no, el anillo no cierra
        for &r in &group {
            for &f in &self.rings[r].faces {
                for (e, a, b) in self.half_edges(f) {
                    if self.front[a] != self.front[b] && self.twin_face(e).is_none() {
                        return Err(LocalCutError::OpenRing);
                    }
                }
            }
        }
        Ok(group)
    }

    /// Triángulos de la tapa (normal exterior = normal del plano)
    fn caps(&self, group: &[usize]) -> Vec<[Vector3; 3]> {
        let segments: Vec<(Vector3, Vector3)> = group.iter().flat_map(|&r| self.rings[r].segments.iter().copied()).collect();
        cap_triangles(&segments, self.normal, self.origin, self.tol)
    }

    fn ring_info(&self, group: &[usize]) -> LocalRing {
        let caps = self.caps(group);
        let (mut area, mut c) = (0.0, Vector3::zero());
        for t in &caps {
            let a = (t[1] - t[0]).cross(&(t[2] - t[0])).length() * 0.5;
            area += a;
            c += (t[0] + t[1] + t[2]) * (a / 3.0);
        }
        if area > 0.0 {
            c *= 1.0 / area;
        }
        let arr = |p: &Vector3| [p.x(), p.y(), p.z()];
        LocalRing {
            outer: self.rings[group[0]].loop3.iter().map(arr).collect(),
            holes: group[1..].iter().map(|&r| self.rings[r].loop3.iter().map(arr).collect()).collect(),
            area,
            centroid: arr(&c),
        }
    }

    /// Parte la malla por los anillos del grupo y la separa en dos
    fn split(&self, group: &[usize]) -> Result<(Mesh, Mesh), LocalCutError> {
        let n = self.tris.len();
        let in_group = |f: usize| self.ring_of[f].is_some_and(|r| group.contains(&r));
        // Nodos: cada triángulo; los que se parten tienen dos (adelante f, atrás n + f)
        let node = |f: usize, front: bool| if in_group(f) && !front { n + f } else { f };
        let mut uf = UnionFind::new(2 * n);
        for f in 0..n {
            for (e, a, b) in self.half_edges(f) {
                let Some(g) = self.twin_face(e) else { continue };
                if g < f {
                    continue;
                }
                if self.front[a] == self.front[b] {
                    let side = self.front[a];
                    uf.union(node(f, side), node(g, side));
                } else if in_group(f) && in_group(g) {
                    uf.union(node(f, true), node(g, true));
                    uf.union(node(f, false), node(g, false));
                } else {
                    // Borde que cruza en un anillo que no se corta: el triángulo va entero
                    uf.union(f, g);
                }
            }
        }

        // Componentes de cada lado
        #[derive(Clone, Copy, PartialEq)]
        enum Side {
            None,
            Front,
            Back,
        }
        let mut side = vec![Side::None; 2 * n];
        for f in (0..n).filter(|&f| in_group(f)) {
            for (is_front, want) in [(true, Side::Front), (false, Side::Back)] {
                let r = uf.find(node(f, is_front));
                match side[r] {
                    Side::None => side[r] = want,
                    s if s != want => return Err(LocalCutError::NotSeparated),
                    _ => {}
                }
            }
        }

        // Piezas sueltas que el corte no toca (ojos, cavidades): van con el lado más cercano
        let pos = |i: usize| self.mesh.vertices[i].position;
        let mut loose: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        let (mut front_pts, mut back_pts) = (Vec::new(), Vec::new());
        for f in (0..n).filter(|&f| !in_group(f)) {
            let r = uf.find(f);
            match side[r] {
                Side::Front => front_pts.push(pos(self.tris[f][0])),
                Side::Back => back_pts.push(pos(self.tris[f][0])),
                Side::None => loose.entry(r).or_default().push(f),
            }
        }
        for (r, faces) in &loose {
            let mut c = Vector3::zero();
            for &f in faces {
                c += pos(self.tris[f][0]);
            }
            c *= 1.0 / faces.len() as Real;
            let near = |pts: &[Vector3]| pts.iter().map(|&p| (p - c).length()).fold(Real::MAX, Real::min);
            side[*r] = if near(&front_pts) <= near(&back_pts) { Side::Front } else { Side::Back };
        }

        let (mut fb, mut bb) = (MeshBuilder::new(), MeshBuilder::new());
        for f in 0..n {
            let [a, b, c] = self.tris[f];
            if in_group(f) {
                self.split_triangle([a, b, c], &mut fb, &mut bb);
            } else if side[uf.find(f)] == Side::Back {
                bb.add_triangle(pos(a), pos(b), pos(c));
            } else {
                fb.add_triangle(pos(a), pos(b), pos(c));
            }
        }
        for t in self.caps(group) {
            bb.add_triangle(t[0], t[1], t[2]);
            fb.add_triangle(t[0], t[2], t[1]);
        }
        if fb.is_empty() || bb.is_empty() {
            return Err(LocalCutError::NoRing);
        }
        Ok((fb.build(), bb.build()))
    }

    /// Parte un triángulo que cruza el plano en sus pedazos de cada lado
    fn split_triangle(&self, t: [usize; 3], fb: &mut MeshBuilder, bb: &mut MeshBuilder) {
        let fronts = t.iter().filter(|&&i| self.front[i]).count();
        // El vértice que está solo de su lado
        let solo = (0..3).find(|&k| self.front[t[k]] == (fronts == 1)).unwrap_or(0);
        let (i0, i1, i2) = (t[solo], t[(solo + 1) % 3], t[(solo + 2) % 3]);
        let pos = |i: usize| self.mesh.vertices[i].position;
        let (p1, p2) = (self.edge_point(i0, i1), self.edge_point(i0, i2));
        let (alone, pair) = if self.front[i0] { (fb, bb) } else { (bb, fb) };
        alone.add_triangle(pos(i0), p1, p2);
        pair.add_triangle(p1, pos(i1), pos(i2));
        pair.add_triangle(p1, pos(i2), p2);
    }
}

fn seg_dist(p: P2, a: P2, b: P2) -> Real {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (qx, qy) = (a.0 + t * dx - p.0, a.1 + t * dy - p.1);
    (qx * qx + qy * qy).sqrt()
}

fn loops_cross(a: &[P2], b: &[P2]) -> bool {
    let (m, k) = (a.len(), b.len());
    if m < 2 || k < 2 {
        return false;
    }
    (0..m).any(|i| (0..k).any(|j| segments_touch(a[i], a[(i + 1) % m], b[j], b[(j + 1) % k])))
}

/// Los segmentos se cruzan o se tocan (también en un extremo o superpuestos)
fn segments_touch(a: P2, b: P2, c: P2, d: P2) -> bool {
    if a.0.max(b.0) < c.0.min(d.0) || c.0.max(d.0) < a.0.min(b.0) || a.1.max(b.1) < c.1.min(d.1) || c.1.max(d.1) < a.1.min(b.1) {
        return false;
    }
    let orient = |o: P2, p: P2, q: P2| {
        let v = (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
        let scale = ((p.0 - o.0).abs() + (p.1 - o.1).abs()) * ((q.0 - o.0).abs() + (q.1 - o.1).abs());
        if v.abs() <= scale * 1e-12 { 0.0 } else { v.signum() }
    };
    let (d1, d2, d3, d4) = (orient(a, b, c), orient(a, b, d), orient(c, d, a), orient(c, d, b));
    // Con la caja ya superpuesta, alcanza con que cada segmento no deje al otro entero de un lado
    d1 * d2 <= 0.0 && d3 * d4 <= 0.0
}

struct UnionFind {
    parent: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.parent[x] != x {
            self.parent[x] = self.parent[self.parent[x]];
            x = self.parent[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            self.parent[ra.max(rb)] = ra.min(rb);
        }
    }
}
