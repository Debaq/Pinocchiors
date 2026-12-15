//! Núcleo B-Rep de Pinocchiors sobre OpenCASCADE.
//!
//! [`Shape`] envuelve un `TopoDS_Shape` (copia barata: comparte la geometría).
//! Todas las operaciones devuelven una forma nueva; las de entrada no cambian.
//! Unidades: milímetros. Ángulos: radianes.
//!
//! Los índices de caras y aristas valen para *esa* forma: tras recalcular
//! cambian. Para referencias que sobrevivan (sketch sobre una cara, redondeo de
//! una arista) usar la geometría de [`FaceInfo`] / [`EdgeInfo`].
//!
//! Sin OpenCASCADE instalado el crate compila igual y todo devuelve
//! [`Error`] con "OpenCASCADE no disponible" ([`available`] dice cuál es el caso).

mod ffi;

use std::ffi::CStr;
use std::ptr::NonNull;

pub type P3 = [f64; 3];

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct Error(pub String);

pub type Result<T> = std::result::Result<T, Error>;

fn last_error() -> Error {
    // SAFETY: el puente siempre devuelve un C string válido (thread-local).
    let msg = unsafe { CStr::from_ptr(ffi::cad_last_error()) }.to_string_lossy().into_owned();
    Error(if msg.is_empty() { "OpenCASCADE falló sin mensaje".into() } else { msg })
}

/// `true` si esta compilación incluye OpenCASCADE.
pub fn available() -> bool {
    unsafe { ffi::cad_available() != 0 }
}

/// Versión de OpenCASCADE enlazada ("" sin OCCT).
pub fn occt_version() -> String {
    unsafe { CStr::from_ptr(ffi::cad_occt_version()) }.to_string_lossy().into_owned()
}

/// Qué caras del resultado salieron de cada cara de las entradas de una
/// operación (ver [`with_history`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    /// Entrada i: caras de las entradas en orden (todas las de la primera
    /// forma, después las de la segunda…) y, en redondeo y chaflán, después
    /// una por arista elegida con las caras que generó.
    pub images: Vec<Vec<usize>>,
}

fn take_history() -> History {
    let mut h = std::mem::MaybeUninit::<ffi::CadHistory>::zeroed();
    unsafe { ffi::cad_take_history(h.as_mut_ptr()) };
    let mut h = unsafe { h.assume_init() };
    let n = h.n.max(0) as usize;
    let images = if n == 0 {
        Vec::new()
    } else {
        // SAFETY: el puente reservó n + 1 offsets y offsets[n] caras
        let off = unsafe { std::slice::from_raw_parts(h.offsets, n + 1) };
        let faces = unsafe { std::slice::from_raw_parts(h.faces, off[n] as usize) };
        off.windows(2).map(|w| faces[w[0] as usize..w[1] as usize].iter().map(|&f| f as usize).collect()).collect()
    };
    unsafe { ffi::cad_history_free(&mut h) };
    History { images }
}

/// Corre una operación y devuelve también su historia (qué caras del
/// resultado vienen de qué caras de las entradas). Solo para operaciones que la
/// registran: booleanas, unión múltiple, redondeo, chaflán, cáscara, desmolde,
/// transformar, espejar y cortar.
pub fn with_history(op: impl FnOnce() -> Result<Shape>) -> Result<(Shape, History)> {
    let _ = take_history();
    let shape = op()?;
    Ok((shape, take_history()))
}

/// Curva de un perfil. Todas en 3D: los sketches las ubican en su plano.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    Line(P3, P3),
    /// Arco que pasa por inicio, punto medio y fin.
    Arc(P3, P3, P3),
    Circle { center: P3, normal: P3, radius: f64 },
    /// Spline interpolada por los puntos (cerrada si el primero = el último).
    Spline(Vec<P3>),
    /// Spline abierta con la dirección de salida y de llegada impuestas.
    SplineEnds { points: Vec<P3>, start: P3, end: P3 },
    /// Elipse completa: `major` es la dirección del semieje `a`; `b` va a 90°.
    Ellipse { center: P3, normal: P3, major: P3, a: f64, b: f64 },
    /// B-spline por polos (racional si los pesos no son todos 1). Abierta:
    /// `knots` es el vector completo (con repetidos). Periódica: los polos sin
    /// repetir y nudos uniformes (`knots` se ignora).
    BSpline { poles: Vec<P3>, weights: Vec<f64>, knots: Vec<f64>, degree: u32, periodic: bool },
    /// Arco de elipse de `start` a `end` (los dos sobre la elipse),
    /// antihorario alrededor de `normal`; con `forward` falso se recorre del
    /// fin al inicio.
    EllipseArc { center: P3, normal: P3, major: P3, a: f64, b: f64, start: P3, end: P3, forward: bool },
    /// Spline interpolada con la dirección impuesta en algunos puntos.
    SplineTangents { points: Vec<P3>, tangents: Vec<Option<P3>>, periodic: bool },
}

impl Curve {
    fn encode(&self, kinds: &mut Vec<i32>, counts: &mut Vec<i32>, data: &mut Vec<f64>) {
        let before = data.len();
        let kind = match self {
            Curve::Line(a, b) => {
                data.extend_from_slice(a);
                data.extend_from_slice(b);
                0
            }
            Curve::Arc(a, m, b) => {
                data.extend_from_slice(a);
                data.extend_from_slice(m);
                data.extend_from_slice(b);
                1
            }
            Curve::Circle { center, normal, radius } => {
                data.extend_from_slice(center);
                data.extend_from_slice(normal);
                data.push(*radius);
                2
            }
            Curve::Spline(pts) => {
                for p in pts {
                    data.extend_from_slice(p);
                }
                3
            }
            Curve::SplineEnds { points, start, end } => {
                for p in points {
                    data.extend_from_slice(p);
                }
                data.extend_from_slice(start);
                data.extend_from_slice(end);
                5
            }
            Curve::Ellipse { center, normal, major, a, b } => {
                data.extend_from_slice(center);
                data.extend_from_slice(normal);
                data.extend_from_slice(major);
                data.push(*a);
                data.push(*b);
                4
            }
            Curve::BSpline { poles, weights, knots, degree, periodic } => {
                // Nudos distintos y multiplicidades (OCCT); periódica: uniforme, una vez cada uno
                let (uniq, mults): (Vec<f64>, Vec<f64>) = if *periodic {
                    ((0..=poles.len()).map(|i| i as f64).collect(), vec![1.0; poles.len() + 1])
                } else {
                    let mut u: Vec<f64> = Vec::new();
                    let mut m: Vec<f64> = Vec::new();
                    for &k in knots {
                        if u.last().is_some_and(|&l| (k - l).abs() < 1e-12) {
                            *m.last_mut().unwrap() += 1.0;
                        } else {
                            u.push(k);
                            m.push(1.0);
                        }
                    }
                    (u, m)
                };
                data.extend_from_slice(&[*degree as f64, if *periodic { 1.0 } else { 0.0 }, poles.len() as f64, uniq.len() as f64]);
                for p in poles {
                    data.extend_from_slice(p);
                }
                if weights.len() == poles.len() {
                    data.extend_from_slice(weights);
                } else {
                    data.extend(std::iter::repeat_n(1.0, poles.len()));
                }
                data.extend_from_slice(&uniq);
                data.extend_from_slice(&mults);
                6
            }
            Curve::EllipseArc { center, normal, major, a, b, start, end, forward } => {
                data.extend_from_slice(center);
                data.extend_from_slice(normal);
                data.extend_from_slice(major);
                data.push(*a);
                data.push(*b);
                data.extend_from_slice(start);
                data.extend_from_slice(end);
                data.push(if *forward { 1.0 } else { 0.0 });
                7
            }
            Curve::SplineTangents { points, tangents, periodic } => {
                data.push(if *periodic { 1.0 } else { 0.0 });
                data.push(points.len() as f64);
                for p in points {
                    data.extend_from_slice(p);
                }
                for i in 0..points.len() {
                    data.extend_from_slice(&tangents.get(i).copied().flatten().unwrap_or([0.0; 3]));
                }
                8
            }
        };
        kinds.push(kind);
        counts.push((data.len() - before) as i32);
    }
}

/// Un punto de una superficie con sus derivadas y su normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfacePoint {
    pub point: P3,
    pub du: P3,
    pub dv: P3,
    pub normal: P3,
}

/// Sistema de coordenadas para primitivas: origen, eje Z y eje X.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub origin: P3,
    pub z: P3,
    pub x: P3,
}

impl Frame {
    pub const WORLD: Frame = Frame { origin: [0.0; 3], z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0] };

    pub fn at(origin: P3) -> Self {
        Frame { origin, ..Self::WORLD }
    }

    fn raw(&self) -> [f64; 9] {
        let [o, z, x] = [self.origin, self.z, self.x];
        [o[0], o[1], o[2], z[0], z[1], z[2], x[0], x[1], x[2]]
    }
}

/// Eje de revolución (o de rotación).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Axis {
    pub origin: P3,
    pub dir: P3,
}

impl Axis {
    fn raw(&self) -> [f64; 6] {
        let [o, d] = [self.origin, self.dir];
        [o[0], o[1], o[2], d[0], d[1], d[2]]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BooleanOp {
    Union,
    Cut,
    Intersect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Null,
    Compound,
    CompSolid,
    Solid,
    Shell,
    Face,
    Wire,
    Edge,
    Vertex,
}

/// Clase de una cara, sin áreas: superficie, si es un hueco (cara invertida) y su geometría básica
/// (planos: un punto y la normal saliente; cilindros, conos y toros: un punto del eje, su dirección y el radio).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceClass {
    pub surface: SurfaceKind,
    pub reversed: bool,
    pub origin: P3,
    pub dir: P3,
    pub radius: f64,
    /// Conos: semiángulo; el radio crece como tan(ángulo) a lo largo de `dir`
    pub angle: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    BSpline,
    Revolution,
    Extrusion,
    Offset,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurveKind {
    Line,
    Circle,
    Ellipse,
    BSpline,
    Other,
}

/// Lo que trajo un IGES ([`Shape::from_iges`]).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IgesInfo {
    /// Sólidos (los que venían armados y los que cerraron al coser).
    pub solids: usize,
    /// Superficies que no cerraron un volumen (con sólidos quedan fuera de la forma).
    pub open_surfaces: usize,
    /// Bordes que quedaron sin coser.
    pub free_edges: usize,
    /// Curvas sueltas (dibujo sin caras).
    pub curves: usize,
    /// Resolución que declara el archivo, en mm (0 si no dice).
    pub resolution: f64,
}

/// Curva plana vista desde arriba (ver [`Shape::curves_2d`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Curve2d {
    Line { a: [f64; 2], b: [f64; 2] },
    Circle { c: [f64; 2], r: f64 },
    /// Antihorario de `a` a `b`.
    Arc { c: [f64; 2], a: [f64; 2], b: [f64; 2] },
    /// `major`/`minor`: puntos de los semiejes; con `arc`, de dónde a dónde (antihorario).
    Ellipse { c: [f64; 2], major: [f64; 2], minor: [f64; 2], arc: Option<([f64; 2], [f64; 2])> },
    /// Nudos sueltos (polos + grado + 1), pesos por polo.
    BSpline { degree: usize, poles: Vec<[f64; 2]>, weights: Vec<f64>, knots: Vec<f64> },
}

/// Carpeta para los archivos temporales (OCCT lee IGES solo desde un archivo).
static TEMP_DIR: std::sync::RwLock<Option<std::path::PathBuf>> = std::sync::RwLock::new(None);

/// Dónde escribir los temporales (en Android la de la app: `/data/local/tmp` no se puede usar).
pub fn set_temp_dir(dir: impl Into<std::path::PathBuf>) {
    *TEMP_DIR.write().unwrap() = Some(dir.into());
}

fn temp_dir() -> std::path::PathBuf {
    TEMP_DIR.read().unwrap().clone().unwrap_or_else(std::env::temp_dir)
}

fn parts_ffi(parts: &[(&Shape, &str, Option<[f64; 3]>)]) -> (Vec<std::ffi::CString>, Vec<*const ffi::CadShape>, Vec<f64>) {
    let names = parts.iter().map(|(_, n, _)| std::ffi::CString::new(n.replace('\0', "")).unwrap_or_default()).collect();
    let shapes = parts.iter().map(|(s, _, _)| s.ptr()).collect();
    let colors = parts.iter().flat_map(|(_, _, c)| c.unwrap_or([-1.0; 3])).collect();
    (names, shapes, colors)
}

/// Qué va en un componente de un STEP de ensamble: una pieza o un subensamble (su número).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepComponent {
    Part(usize),
    Assembly(usize),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceInfo {
    pub surface: SurfaceKind,
    pub area: f64,
    /// Centro de masa de la cara (puede caer fuera de ella).
    pub center: P3,
    /// Punto sobre la cara cercano al centro, y la normal saliente ahí.
    pub point: P3,
    pub normal: P3,
    /// Eje de cilindros/conos/toros; centro de esferas en `origin`.
    pub axis: Option<Axis>,
    pub radius: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeInfo {
    pub curve: CurveKind,
    pub length: f64,
    pub start: P3,
    pub end: P3,
    pub mid: P3,
    pub tangent: P3,
    /// Círculos: centro, eje y radio.
    pub circle: Option<(P3, P3, f64)>,
    pub closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MassInfo {
    pub volume: f64,
    pub area: f64,
    pub center: P3,
    pub bbox_min: P3,
    pub bbox_max: P3,
    /// Momentos principales de inercia respecto al centro de masa con densidad
    /// 1 (mm⁵ con medidas en mm; × densidad = masa·largo²) y sus ejes.
    pub inertia: P3,
    pub axes: [P3; 3],
}

/// Qué es una línea de una vista proyectada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlrKind {
    Visible,
    /// Contorno (silueta) de una superficie curva, visible.
    VisibleOutline,
    Hidden,
    HiddenOutline,
    /// Arista entre caras tangentes (se suele dibujar fina o no dibujar).
    Smooth,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HlrLine {
    pub kind: HlrKind,
    pub points: Vec<[f64; 2]>,
}

/// Malla de visualización de una forma.
#[derive(Debug, Clone, Default)]
pub struct Tessellation {
    pub positions: Vec<P3>,
    pub normals: Vec<P3>,
    pub triangles: Vec<[u32; 3]>,
    /// Cara de origen de cada triángulo (para elegir caras con el mouse).
    pub triangle_face: Vec<u32>,
    /// Polilínea de cada arista, en el orden de los índices de arista.
    pub edges: Vec<Vec<P3>>,
}

pub struct Shape(NonNull<ffi::CadShape>);

// SAFETY: TopoDS_Shape usa conteo de referencias atómico; una forma no se
// muta después de creada (salvo la triangulación cacheada al teselar, que
// OCCT protege). No es Sync: no teselar la misma forma desde dos hilos.
unsafe impl Send for Shape {}

impl Drop for Shape {
    fn drop(&mut self) {
        unsafe { ffi::cad_shape_free(self.0.as_ptr()) }
    }
}

impl Clone for Shape {
    fn clone(&self) -> Self {
        let p = unsafe { ffi::cad_shape_clone(self.ptr()) };
        Shape(NonNull::new(p).expect("clonar forma"))
    }
}

impl std::fmt::Debug for Shape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Shape({:?}, {} caras)", self.kind(), self.face_count())
    }
}

fn wrap(p: *mut ffi::CadShape) -> Result<Shape> {
    NonNull::new(p).map(Shape).ok_or_else(last_error)
}

fn idx(v: &[usize]) -> Vec<i32> {
    v.iter().map(|&i| i as i32).collect()
}

fn ptrs(shapes: &[Shape]) -> Vec<*const ffi::CadShape> {
    shapes.iter().map(|s| s.ptr()).collect()
}

impl Shape {
    fn ptr(&self) -> *const ffi::CadShape {
        self.0.as_ptr()
    }

    // --- Perfiles ---

    /// Cara plana: el primer lazo es el borde, los demás son agujeros.
    pub fn face(loops: &[Vec<Curve>]) -> Result<Shape> {
        let (mut kinds, mut counts, mut data) = (Vec::new(), Vec::new(), Vec::new());
        let mut sizes = Vec::new();
        for l in loops {
            sizes.push(l.len() as i32);
            for c in l {
                c.encode(&mut kinds, &mut counts, &mut data);
            }
        }
        wrap(unsafe {
            ffi::cad_make_face(kinds.as_ptr(), counts.as_ptr(), data.as_ptr(), sizes.as_ptr(), sizes.len() as i32)
        })
    }

    /// Alambre abierto o cerrado (trayectorias, perfiles de loft).
    pub fn wire(curves: &[Curve]) -> Result<Shape> {
        let (mut kinds, mut counts, mut data) = (Vec::new(), Vec::new(), Vec::new());
        for c in curves {
            c.encode(&mut kinds, &mut counts, &mut data);
        }
        wrap(unsafe { ffi::cad_make_wire(kinds.as_ptr(), counts.as_ptr(), data.as_ptr(), curves.len() as i32) })
    }

    /// Polígono cerrado como cara.
    pub fn polygon(points: &[P3]) -> Result<Shape> {
        let n = points.len();
        let curves: Vec<Curve> = (0..n).map(|i| Curve::Line(points[i], points[(i + 1) % n])).collect();
        Shape::face(&[curves])
    }

    // --- Primitivas ---

    pub fn make_box(frame: Frame, dx: f64, dy: f64, dz: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_box(frame.raw().as_ptr(), dx, dy, dz) })
    }

    pub fn cylinder(frame: Frame, radius: f64, height: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_cylinder(frame.raw().as_ptr(), radius, height) })
    }

    pub fn cone(frame: Frame, r1: f64, r2: f64, height: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_cone(frame.raw().as_ptr(), r1, r2, height) })
    }

    pub fn sphere(center: P3, radius: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_sphere(center.as_ptr(), radius) })
    }

    pub fn torus(frame: Frame, major: f64, minor: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_torus(frame.raw().as_ptr(), major, minor) })
    }

    // --- Operaciones ---

    /// Extruye un perfil (cara → sólido, alambre → superficie).
    pub fn prism(&self, v: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_prism(self.ptr(), v[0], v[1], v[2]) })
    }

    /// Revoluciona un perfil; `angle` ≥ 2π da la vuelta completa.
    pub fn revolve(&self, axis: Axis, angle: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_revol(self.ptr(), axis.raw().as_ptr(), angle) })
    }

    /// Barre este perfil a lo largo de `spine` (alambre).
    pub fn sweep(&self, spine: &Shape) -> Result<Shape> {
        wrap(unsafe { ffi::cad_pipe(self.ptr(), spine.ptr()) })
    }

    /// Barrido con la orientación del perfil: 0 sigue el camino, 1 Frenet, 2
    /// fija (se traslada sin girar). Sin `solid`, los alambres del perfil dan
    /// superficies.
    pub fn sweep_with(&self, spine: &Shape, mode: i32, solid: bool) -> Result<Shape> {
        wrap(unsafe { ffi::cad_pipe_ex(self.ptr(), spine.ptr(), mode, solid as i32) })
    }

    /// Barrido con torsión: el perfil gira `twist` radianes alrededor del camino,
    /// parejo con el largo recorrido (sin torsión propia: marco de rotación mínima).
    pub fn sweep_twisted(&self, spine: &Shape, twist: f64, solid: bool) -> Result<Shape> {
        wrap(unsafe { ffi::cad_pipe_twist(self.ptr(), spine.ptr(), twist, solid as i32) })
    }

    /// Loft que puede empezar o terminar en un punto y cerrarse sobre la primera sección.
    pub fn loft_ex(sections: &[Shape], solid: bool, ruled: bool, start: Option<P3>, end: Option<P3>, closed: bool) -> Result<Shape> {
        let p = ptrs(sections);
        let ptr = |o: &Option<P3>| o.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        wrap(unsafe { ffi::cad_loft_ex(p.as_ptr(), p.len() as i32, solid as i32, ruled as i32, ptr(&start), ptr(&end), closed as i32) })
    }

    /// Loft por las secciones a lo largo de `spine` (línea central), con una curva guía opcional.
    pub fn loft_along(sections: &[Shape], spine: &Shape, guide: Option<&Shape>, solid: bool) -> Result<Shape> {
        let p = ptrs(sections);
        let g = guide.map_or(std::ptr::null(), |g| g.ptr());
        wrap(unsafe { ffi::cad_loft_pipe(p.as_ptr(), p.len() as i32, spine.ptr(), g, solid as i32) })
    }

    /// Loft que sale perpendicular a la primera sección y/o llega perpendicular a
    /// la última; el peso (> 0) es el largo de la tangente en veces la distancia a
    /// la sección vecina, y 0 deja la punta libre. Las secciones tienen que tener
    /// la misma cantidad de lados.
    pub fn loft_tangent(sections: &[Shape], start_weight: f64, end_weight: f64, solid: bool) -> Result<Shape> {
        let p = ptrs(sections);
        wrap(unsafe { ffi::cad_loft_tangent(p.as_ptr(), p.len() as i32, start_weight, end_weight, solid as i32) })
    }

    /// Como [`Shape::loft_tangent`], pero en una punta con caras vecinas (un compuesto de
    /// caras) la superficie sigue esas caras sin quiebre en vez de salir perpendicular a la
    /// sección: en cada punto, dentro del plano tangente de la cara que lo toca (en una esquina
    /// entre dos caras, por la recta donde se cortan).
    pub fn loft_tangent_faces(sections: &[Shape], start_weight: f64, end_weight: f64, start_faces: Option<&Shape>, end_faces: Option<&Shape>, solid: bool) -> Result<Shape> {
        let p = ptrs(sections);
        let f = |s: Option<&Shape>| s.map_or(std::ptr::null(), |s| s.ptr());
        wrap(unsafe { ffi::cad_loft_tangent_faces(p.as_ptr(), p.len() as i32, start_weight, end_weight, f(start_faces), f(end_faces), solid as i32) })
    }

    /// Loft entre perfiles (alambres o caras).
    pub fn loft(sections: &[Shape], solid: bool, ruled: bool) -> Result<Shape> {
        let p = ptrs(sections);
        wrap(unsafe { ffi::cad_loft(p.as_ptr(), p.len() as i32, solid as i32, ruled as i32) })
    }

    pub fn boolean(&self, other: &Shape, op: BooleanOp) -> Result<Shape> {
        let op = match op {
            BooleanOp::Union => 0,
            BooleanOp::Cut => 1,
            BooleanOp::Intersect => 2,
        };
        wrap(unsafe { ffi::cad_boolean(self.ptr(), other.ptr(), op) })
    }

    pub fn union(&self, other: &Shape) -> Result<Shape> {
        self.boolean(other, BooleanOp::Union)
    }

    pub fn cut(&self, other: &Shape) -> Result<Shape> {
        self.boolean(other, BooleanOp::Cut)
    }

    pub fn intersect(&self, other: &Shape) -> Result<Shape> {
        self.boolean(other, BooleanOp::Intersect)
    }

    /// Une muchas formas en una sola operación (patrones).
    pub fn fuse_all(shapes: &[Shape]) -> Result<Shape> {
        let p = ptrs(shapes);
        wrap(unsafe { ffi::cad_fuse_many(p.as_ptr(), p.len() as i32) })
    }

    /// Agrupa formas sin fusionarlas (cuerpos separados).
    pub fn compound(shapes: &[Shape]) -> Result<Shape> {
        let p = ptrs(shapes);
        wrap(unsafe { ffi::cad_compound(p.as_ptr(), p.len() as i32) })
    }

    pub fn fillet(&self, edges: &[usize], radius: f64) -> Result<Shape> {
        self.fillet_variable(edges, radius, radius)
    }

    /// Redondeo de radio variable: `start` al comienzo de cada arista, `end` al final.
    pub fn fillet_variable(&self, edges: &[usize], start: f64, end: f64) -> Result<Shape> {
        let e = idx(edges);
        wrap(unsafe { ffi::cad_fillet(self.ptr(), e.as_ptr(), e.len() as i32, start, end) })
    }

    pub fn chamfer(&self, edges: &[usize], distance: f64) -> Result<Shape> {
        let e = idx(edges);
        wrap(unsafe { ffi::cad_chamfer(self.ptr(), e.as_ptr(), e.len() as i32, distance, distance, 0, 0) })
    }

    /// Chaflán asimétrico: `distance` sobre una cara (la otra con `flip`) y
    /// `distance2` sobre la otra.
    pub fn chamfer_two(&self, edges: &[usize], distance: f64, distance2: f64, flip: bool) -> Result<Shape> {
        let e = idx(edges);
        wrap(unsafe { ffi::cad_chamfer(self.ptr(), e.as_ptr(), e.len() as i32, distance, distance2, 1, flip as i32) })
    }

    /// Chaflán por distancia (sobre una cara; la otra con `flip`) y ángulo en grados.
    pub fn chamfer_angle(&self, edges: &[usize], distance: f64, degrees: f64, flip: bool) -> Result<Shape> {
        let e = idx(edges);
        wrap(unsafe { ffi::cad_chamfer(self.ptr(), e.as_ptr(), e.len() as i32, distance, degrees, 2, flip as i32) })
    }

    /// Ahueca quitando `open_faces`; grosor negativo crece hacia adentro.
    pub fn shell(&self, open_faces: &[usize], thickness: f64) -> Result<Shape> {
        let f = idx(open_faces);
        wrap(unsafe { ffi::cad_shell(self.ptr(), f.as_ptr(), f.len() as i32, thickness) })
    }

    /// Como [`Shape::shell`] pero con otro grosor en algunas caras (mismo signo).
    pub fn shell_faces(&self, open_faces: &[usize], thickness: f64, overrides: &[(usize, f64)]) -> Result<Shape> {
        let f = idx(open_faces);
        let ov: Vec<i32> = overrides.iter().map(|o| o.0 as i32).collect();
        let ot: Vec<f64> = overrides.iter().map(|o| o.1).collect();
        wrap(unsafe { ffi::cad_shell_faces(self.ptr(), f.as_ptr(), f.len() as i32, thickness, ov.as_ptr(), ot.as_ptr(), ov.len() as i32) })
    }

    /// Las aristas de las formas encadenadas en alambres (uno, o un compuesto
    /// de los que queden sueltos).
    pub fn chain(shapes: &[Shape]) -> Result<Shape> {
        let p = ptrs(shapes);
        wrap(unsafe { ffi::cad_chain(p.as_ptr(), p.len() as i32) })
    }

    /// Estas curvas proyectadas sobre `target` a lo largo de `direction`.
    pub fn project_onto(&self, target: &Shape, direction: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_project_curves(self.ptr(), target.ptr(), direction.as_ptr()) })
    }

    /// Curvas donde se cruzan esta forma y `other`.
    pub fn intersection_curves(&self, other: &Shape) -> Result<Shape> {
        wrap(unsafe { ffi::cad_intersect_curves(self.ptr(), other.ptr()) })
    }

    /// Parche sobre la superficie de esta cara: lazos en (u, v), el primero el
    /// de afuera y los demás agujeros; queda con la normal de la cara.
    pub fn face_patch(&self, loops: &[Vec<[f64; 2]>]) -> Result<Shape> {
        let uv: Vec<f64> = loops.iter().flatten().flat_map(|p| [p[0], p[1]]).collect();
        let sizes: Vec<i32> = loops.iter().map(|l| l.len() as i32).collect();
        wrap(unsafe { ffi::cad_face_patch(self.ptr(), uv.as_ptr(), sizes.as_ptr(), sizes.len() as i32) })
    }

    /// Redondeo de cara: la bola de radio `radius` que rueda apoyada en las caras
    /// `a` y en las caras `b` (vecinas o no) y redondea el canto o rellena el
    /// rincón entre ellas. `side`: 0 elige solo, 1 canto convexo (saca
    /// material), 2 rincón cóncavo (agrega).
    pub fn face_blend(&self, a: &[usize], b: &[usize], radius: f64, side: i32) -> Result<Shape> {
        let (fa, fb) = (idx(a), idx(b));
        wrap(unsafe { ffi::cad_face_blend(self.ptr(), fa.as_ptr(), fa.len() as i32, fb.as_ptr(), fb.len() as i32, radius, side) })
    }

    /// Parte las caras `faces` donde las cruza `tool` (un plano grande o
    /// curvas sobre ellas), sin separar el sólido (con historia).
    pub fn split_faces(&self, faces: &[usize], tool: &Shape) -> Result<Shape> {
        let f = idx(faces);
        wrap(unsafe { ffi::cad_split_faces(self.ptr(), f.as_ptr(), f.len() as i32, tool.ptr()) })
    }

    /// Parte las caras `faces` por su silueta vista a lo largo de `dir` (donde la
    /// normal es perpendicular a la mirada), sin separar el sólido (con historia).
    pub fn split_silhouette(&self, faces: &[usize], dir: P3) -> Result<Shape> {
        let f = idx(faces);
        wrap(unsafe { ffi::cad_split_silhouette(self.ptr(), f.as_ptr(), f.len() as i32, dir.as_ptr()) })
    }

    /// Esta cara extendida `distance` por todos sus lados, siguiendo su superficie.
    pub fn extend_face(&self, distance: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_extend_face(self.ptr(), distance) })
    }

    /// Extiende las superficies `distance` más allá de los bordes libres `edges`.
    pub fn extend_surface(&self, edges: &[usize], distance: f64) -> Result<Shape> {
        let e = idx(edges);
        wrap(unsafe { ffi::cad_extend_surface(self.ptr(), e.as_ptr(), e.len() as i32, distance) })
    }

    /// Saca las caras y cierra el hueco extendiendo las vecinas (agujeros, redondeos, resaltes).
    pub fn remove_faces(&self, faces: &[usize]) -> Result<Shape> {
        let f = idx(faces);
        wrap(unsafe { ffi::cad_remove_faces(self.ptr(), f.as_ptr(), f.len() as i32) })
    }

    /// Redondeo con el radio dado en puntos de cada arista: pares (fracción
    /// del largo de 0 a 1, radio), en orden, del comienzo al final.
    pub fn fillet_points(&self, edges: &[usize], law: &[(f64, f64)]) -> Result<Shape> {
        let e = idx(edges);
        let l: Vec<f64> = law.iter().flat_map(|p| [p.0, p.1]).collect();
        wrap(unsafe { ffi::cad_fillet_points(self.ptr(), e.as_ptr(), e.len() as i32, l.as_ptr(), law.len() as i32) })
    }

    /// Ángulo de desmolde para las caras indicadas.
    pub fn draft(&self, faces: &[usize], pull: P3, angle: f64, neutral_origin: P3, neutral_normal: P3) -> Result<Shape> {
        let f = idx(faces);
        wrap(unsafe {
            ffi::cad_draft(
                self.ptr(),
                f.as_ptr(),
                f.len() as i32,
                pull.as_ptr(),
                angle,
                neutral_origin.as_ptr(),
                neutral_normal.as_ptr(),
            )
        })
    }

    /// Transformación afín: matriz 3×4 por filas.
    pub fn transform(&self, m: [[f64; 4]; 3]) -> Result<Shape> {
        let flat: Vec<f64> = m.iter().flatten().copied().collect();
        wrap(unsafe { ffi::cad_transform(self.ptr(), flat.as_ptr()) })
    }

    pub fn translate(&self, v: P3) -> Result<Shape> {
        self.transform([[1.0, 0.0, 0.0, v[0]], [0.0, 1.0, 0.0, v[1]], [0.0, 0.0, 1.0, v[2]]])
    }

    /// Rotación de `angle` rad alrededor de `axis` (Rodrigues).
    pub fn rotate(&self, axis: Axis, angle: f64) -> Result<Shape> {
        self.transform(rotation_matrix(axis, angle))
    }

    pub fn mirror(&self, origin: P3, normal: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_mirror(self.ptr(), origin.as_ptr(), normal.as_ptr()) })
    }

    /// Corta por un plano y conserva el lado hacia donde apunta `normal`.
    pub fn split_keep(&self, origin: P3, normal: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_split_keep(self.ptr(), origin.as_ptr(), normal.as_ptr()) })
    }

    /// Sólido a partir de triángulos, una cara B-Rep por triángulo. Si la malla
    /// es cerrada, manifold y orientada se arma directo (rápido); si no, se cose
    /// (lento con mallas grandes). Pensado para mallas simplificadas.
    pub fn from_mesh(vertices: &[P3], triangles: &[[u32; 3]], tolerance: f64) -> Result<Shape> {
        let v: Vec<f64> = vertices.iter().flatten().copied().collect();
        let t: Vec<i32> = triangles.iter().flatten().map(|&i| i as i32).collect();
        wrap(unsafe {
            ffi::cad_from_mesh(v.as_ptr(), vertices.len() as i32, t.as_ptr(), triangles.len() as i32, tolerance)
        })
    }

    // --- Consultas ---

    pub fn kind(&self) -> ShapeKind {
        match unsafe { ffi::cad_shape_kind(self.ptr()) } {
            1 => ShapeKind::Compound,
            2 => ShapeKind::CompSolid,
            3 => ShapeKind::Solid,
            4 => ShapeKind::Shell,
            5 => ShapeKind::Face,
            6 => ShapeKind::Wire,
            7 => ShapeKind::Edge,
            8 => ShapeKind::Vertex,
            _ => ShapeKind::Null,
        }
    }

    /// Chequeo topológico y geométrico completo (`BRepCheck_Analyzer`).
    pub fn is_valid(&self) -> bool {
        unsafe { ffi::cad_shape_is_valid(self.ptr()) != 0 }
    }

    pub fn face_count(&self) -> usize {
        unsafe { ffi::cad_count_faces(self.ptr()) }.max(0) as usize
    }

    pub fn edge_count(&self) -> usize {
        unsafe { ffi::cad_count_edges(self.ptr()) }.max(0) as usize
    }

    pub fn face_info(&self, index: usize) -> Result<FaceInfo> {
        let mut r = ffi::CadFaceInfo::default();
        if unsafe { ffi::cad_face_info(self.ptr(), index as i32, &mut r) } == 0 {
            return Err(last_error());
        }
        let surface = match r.surface {
            0 => SurfaceKind::Plane,
            1 => SurfaceKind::Cylinder,
            2 => SurfaceKind::Cone,
            3 => SurfaceKind::Sphere,
            4 => SurfaceKind::Torus,
            5 => SurfaceKind::BSpline,
            6 => SurfaceKind::Revolution,
            7 => SurfaceKind::Extrusion,
            8 => SurfaceKind::Offset,
            _ => SurfaceKind::Other,
        };
        let analytic = matches!(
            surface,
            SurfaceKind::Cylinder | SurfaceKind::Cone | SurfaceKind::Sphere | SurfaceKind::Torus
        );
        Ok(FaceInfo {
            surface,
            area: r.area,
            center: r.center,
            point: r.point,
            normal: r.normal,
            axis: analytic.then_some(Axis { origin: r.axis_origin, dir: r.axis_dir }),
            radius: analytic.then_some(r.radius),
        })
    }

    /// Clase de cada cara sin medir áreas (ver [`FaceClass`]); rápido con muchas caras de forma libre.
    pub fn face_classes(&self) -> Result<Vec<FaceClass>> {
        let n = self.face_count();
        let mut raw = vec![ffi::CadFaceClass::default(); n];
        if n > 0 && unsafe { ffi::cad_face_classes(self.ptr(), raw.as_mut_ptr(), n as i32) } == 0 {
            return Err(last_error());
        }
        Ok(raw
            .iter()
            .map(|r| FaceClass {
                surface: match r.surface {
                    0 => SurfaceKind::Plane,
                    1 => SurfaceKind::Cylinder,
                    2 => SurfaceKind::Cone,
                    3 => SurfaceKind::Sphere,
                    4 => SurfaceKind::Torus,
                    5 => SurfaceKind::BSpline,
                    6 => SurfaceKind::Revolution,
                    7 => SurfaceKind::Extrusion,
                    8 => SurfaceKind::Offset,
                    _ => SurfaceKind::Other,
                },
                reversed: r.reversed != 0,
                origin: r.origin,
                dir: r.dir,
                radius: r.radius,
                angle: r.angle,
            })
            .collect())
    }

    pub fn faces(&self) -> Result<Vec<FaceInfo>> {
        (0..self.face_count()).map(|i| self.face_info(i)).collect()
    }

    pub fn edge_info(&self, index: usize) -> Result<EdgeInfo> {
        let mut r = ffi::CadEdgeInfo::default();
        if unsafe { ffi::cad_edge_info(self.ptr(), index as i32, &mut r) } == 0 {
            return Err(last_error());
        }
        let curve = match r.curve {
            0 => CurveKind::Line,
            1 => CurveKind::Circle,
            2 => CurveKind::Ellipse,
            3 => CurveKind::BSpline,
            _ => CurveKind::Other,
        };
        Ok(EdgeInfo {
            curve,
            length: r.length,
            start: r.start,
            end: r.end,
            mid: r.mid,
            tangent: r.tangent,
            circle: (curve == CurveKind::Circle).then_some((r.center, r.axis, r.radius)),
            closed: r.closed != 0,
        })
    }

    pub fn edges(&self) -> Result<Vec<EdgeInfo>> {
        (0..self.edge_count()).map(|i| self.edge_info(i)).collect()
    }

    /// Caras que comparten la arista (1 o 2).
    pub fn edge_faces(&self, edge: usize) -> Result<Vec<usize>> {
        let mut out = [-1i32; 2];
        let n = unsafe { ffi::cad_edge_faces(self.ptr(), edge as i32, out.as_mut_ptr()) };
        if n == 0 && edge >= self.edge_count() {
            return Err(last_error());
        }
        Ok(out[..n as usize].iter().filter(|&&f| f >= 0).map(|&f| f as usize).collect())
    }

    /// Distancia exacta de `point` a la cara `index`.
    pub fn face_distance(&self, index: usize, point: P3) -> Option<f64> {
        let d = unsafe { ffi::cad_face_distance(self.ptr(), index as i32, point.as_ptr()) };
        (d >= 0.0).then_some(d)
    }

    /// La misma forma que `other` (misma topología y lugar; sin copiarla ni recorrerla).
    pub fn is_same(&self, other: &Shape) -> bool {
        unsafe { ffi::cad_is_same(self.ptr(), other.ptr()) != 0 }
    }

    /// [`face_distance`](Self::face_distance) de varias caras (el mapa de caras se arma una vez).
    pub fn face_distances(&self, indices: &[usize], point: P3) -> Vec<Option<f64>> {
        self.sub_distances(0, indices, point)
    }

    /// [`edge_distance`](Self::edge_distance) de varias aristas.
    pub fn edge_distances(&self, indices: &[usize], point: P3) -> Vec<Option<f64>> {
        self.sub_distances(1, indices, point)
    }

    fn sub_distances(&self, kind: i32, indices: &[usize], point: P3) -> Vec<Option<f64>> {
        if indices.is_empty() {
            return Vec::new();
        }
        let idx: Vec<i32> = indices.iter().map(|&i| i as i32).collect();
        let mut out = vec![-1.0f64; idx.len()];
        if unsafe { ffi::cad_sub_distances(self.ptr(), kind, idx.as_ptr(), idx.len() as i32, point.as_ptr(), out.as_mut_ptr()) } == 0 {
            return vec![None; indices.len()];
        }
        out.into_iter().map(|d| (d >= 0.0).then_some(d)).collect()
    }

    /// Distancia exacta de `point` a la arista `index`.
    pub fn edge_distance(&self, index: usize, point: P3) -> Option<f64> {
        let d = unsafe { ffi::cad_edge_distance(self.ptr(), index as i32, point.as_ptr()) };
        (d >= 0.0).then_some(d)
    }

    /// La cara `index` como forma propia (para medir).
    pub fn face_shape(&self, index: usize) -> Result<Shape> {
        wrap(unsafe { ffi::cad_sub_shape(self.ptr(), 0, index as i32) })
    }

    /// La arista `index` como forma propia.
    pub fn edge_shape(&self, index: usize) -> Result<Shape> {
        wrap(unsafe { ffi::cad_sub_shape(self.ptr(), 1, index as i32) })
    }

    /// `n` puntos a distancias iguales a lo largo de este alambre, con su tangente.
    pub fn sample_curve(&self, n: usize) -> Result<Vec<(P3, P3)>> {
        let (mut p, mut t) = (vec![0.0; 3 * n], vec![0.0; 3 * n]);
        if unsafe { ffi::cad_wire_sample(self.ptr(), n as i32, p.as_mut_ptr(), t.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        Ok((0..n).map(|i| ([p[3 * i], p[3 * i + 1], p[3 * i + 2]], [t[3 * i], t[3 * i + 1], t[3 * i + 2]])).collect())
    }

    /// Hélice (alambre) alrededor de `axis`.
    pub fn helix(axis: Axis, radius: f64, pitch: f64, turns: f64, left: bool) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_helix(axis.origin.as_ptr(), axis.dir.as_ptr(), radius, pitch, turns, left as i32) })
    }

    /// Hélice por tramos (OCCT 8, TKHelix): el tramo `i` tiene `turns[i]`
    /// vueltas de paso `pitches[i]` y su diámetro pasa de `diams[i]` a
    /// `diams[i + 1]`: resortes cónicos, de paso variable o con extremos
    /// cerrados. Arranca en `origin + r·x`. Error con OCCT anterior a la 8.
    pub fn helix_parts(axis: Axis, x: P3, diams: &[f64], pitches: &[f64], turns: &[f64], left: bool) -> Result<Shape> {
        if pitches.len() != turns.len() || diams.len() != turns.len() + 1 {
            return Err(Error("hélice por tramos: hacen falta n pasos, n vueltas y n + 1 diámetros".into()));
        }
        wrap(unsafe {
            ffi::cad_make_helix_parts(axis.origin.as_ptr(), axis.dir.as_ptr(), x.as_ptr(), diams.as_ptr(), pitches.as_ptr(), turns.as_ptr(), turns.len() as i32, left as i32)
        })
    }

    /// Macho roscado: núcleo de `r_minor` más el filete ISO de 60° hasta
    /// `r_major`, de `length` desde el origen del marco a lo largo de su Z
    /// (puntas planas). La cresta pasa por `origin + r·x`: la X del marco es
    /// la fase de la hélice.
    pub fn thread(frame: Frame, r_minor: f64, r_major: f64, pitch: f64, length: f64, left: bool) -> Result<Shape> {
        wrap(unsafe {
            ffi::cad_make_thread(frame.origin.as_ptr(), frame.z.as_ptr(), frame.x.as_ptr(), r_minor, r_major, pitch, length, left as i32, 0)
        })
    }

    /// Como [`Shape::thread`] pero con la punta del comienzo achaflanada a 45°
    /// desde el diámetro menor (la punta de un tornillo).
    pub fn thread_pointed(frame: Frame, r_minor: f64, r_major: f64, pitch: f64, length: f64, left: bool) -> Result<Shape> {
        wrap(unsafe {
            ffi::cad_make_thread(frame.origin.as_ptr(), frame.z.as_ptr(), frame.x.as_ptr(), r_minor, r_major, pitch, length, left as i32, 1)
        })
    }

    /// Husillo de filete trapecial (tornillo sin fin): núcleo de `r_minor`, filete hasta
    /// `r_major` con semiancho `hw_in` en el núcleo y `hw_out` en la cresta (a lo largo del
    /// eje), de `starts` entradas y `lead` de avance por vuelta; largo `length` desde el
    /// origen del marco. La X del marco es la fase de la hélice.
    #[allow(clippy::too_many_arguments)]
    pub fn thread_trapezoid(frame: Frame, r_minor: f64, r_major: f64, lead: f64, starts: u32, hw_in: f64, hw_out: f64, length: f64, left: bool) -> Result<Shape> {
        wrap(unsafe {
            ffi::cad_make_thread_trapezoid(frame.origin.as_ptr(), frame.z.as_ptr(), frame.x.as_ptr(), r_minor, r_major, lead, starts as i32, hw_in, hw_out, length, left as i32)
        })
    }

    /// Sólido de espesor `thickness` a partir de esta cara (o caras), hacia su normal.
    pub fn thicken(&self, thickness: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_thicken(self.ptr(), thickness) })
    }

    /// Copia desfasada `distance` sobre la normal de las caras (de un sólido,
    /// su piel como superficie).
    pub fn offset_shape(&self, distance: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_offset_shape(self.ptr(), distance) })
    }

    /// Copia con su propia topología y geometría (sin la triangulación): la
    /// forma no es `Sync` (teselar escribe en ella), así que para trabajar en
    /// paralelo cada hilo lleva su copia.
    pub fn deep_copy(&self) -> Result<Shape> {
        wrap(unsafe { ffi::cad_shape_deep_copy(self.ptr()) })
    }

    /// Superficie que llena un borde cerrado: cada arista con su cara vecina
    /// (tangente a ella) o sola (solo pasa por el borde); y por los puntos.
    pub fn fill(boundary: &[(Shape, Option<Shape>)], points: &[P3]) -> Result<Shape> {
        let edges: Vec<*const ffi::CadShape> = boundary.iter().map(|(e, _)| e.ptr()).collect();
        let faces: Vec<*const ffi::CadShape> = boundary.iter().map(|(_, f)| f.as_ref().map_or(std::ptr::null(), |f| f.ptr())).collect();
        let pts: Vec<f64> = points.iter().flatten().copied().collect();
        wrap(unsafe { ffi::cad_fill(edges.as_ptr(), faces.as_ptr(), edges.len() as i32, pts.as_ptr(), points.len() as i32) })
    }

    /// Superficie por una grilla de puntos `rows × cols` (fila a fila)
    /// recortada por el borde cerrado: B-spline que pasa por los puntos
    /// (`tol <= 0`) o a menos de `tol` de ellos.
    pub fn grid_face(grid: &[P3], rows: usize, cols: usize, tol: f64, boundary: &[P3]) -> Result<Shape> {
        if grid.len() != rows * cols {
            return Err(Error("superficie por grilla: no tiene rows × cols puntos".into()));
        }
        let g: Vec<f64> = grid.iter().flatten().copied().collect();
        let b: Vec<f64> = boundary.iter().flatten().copied().collect();
        wrap(unsafe { ffi::cad_grid_face(g.as_ptr(), rows as i32, cols as i32, tol, b.as_ptr(), boundary.len() as i32) })
    }

    /// Parte la forma con las herramientas (caras, superficies o sólidos); el
    /// resultado tiene todos los pedazos (con historia, ver `with_history`).
    pub fn split_by(&self, tools: &[Shape]) -> Result<Shape> {
        let p = ptrs(tools);
        wrap(unsafe { ffi::cad_split_by(self.ptr(), p.as_ptr(), p.len() as i32) })
    }

    /// Une superficies por sus bordes (a `tolerance`); con `solid`, lo cerrado
    /// se vuelve sólido (y si algo queda abierto, error).
    pub fn sew(shapes: &[Shape], tolerance: f64, solid: bool) -> Result<Shape> {
        let p = ptrs(shapes);
        wrap(unsafe { ffi::cad_sew(p.as_ptr(), p.len() as i32, tolerance, solid as i32) })
    }

    /// Distancia hasta la primera cara que cruza la semirrecta desde `origin` hacia `dir`.
    pub fn ray_hit(&self, origin: P3, dir: P3) -> Option<f64> {
        let t = unsafe { ffi::cad_ray_hit(self.ptr(), origin.as_ptr(), dir.as_ptr()) };
        (t > 0.0).then_some(t)
    }

    /// Para cada recta (por `origins`, con dirección `dir`, entera) si cruza alguna cara.
    pub fn lines_hit(&self, origins: &[P3], dir: P3) -> Result<Vec<bool>> {
        let flat: Vec<f64> = origins.iter().flatten().copied().collect();
        let mut out = vec![0u8; origins.len()];
        if unsafe { ffi::cad_lines_hit(self.ptr(), flat.as_ptr(), origins.len() as i32, dir.as_ptr(), out.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        Ok(out.into_iter().map(|b| b != 0).collect())
    }

    /// Puntos de la arista `index` en fracciones de su parámetro (0 inicio, 1 fin).
    pub fn edge_points(&self, index: usize, fractions: &[f64]) -> Result<Vec<P3>> {
        let mut out = vec![0.0; 3 * fractions.len()];
        if unsafe { ffi::cad_edge_points(self.ptr(), index as i32, fractions.as_ptr(), fractions.len() as i32, out.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        Ok(out.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect())
    }

    /// Superficie de la cara `index` en cada (u, v): límites de parámetros
    /// (umin, umax, vmin, vmax) y por punto la posición, las derivadas en u y
    /// en v y la normal hacia afuera.
    pub fn face_eval(&self, index: usize, uv: &[[f64; 2]]) -> Result<([f64; 4], Vec<SurfacePoint>)> {
        let flat: Vec<f64> = uv.iter().flatten().copied().collect();
        let mut bounds = [0.0; 4];
        let mut out = vec![0.0; 12 * uv.len()];
        if unsafe { ffi::cad_face_eval(self.ptr(), index as i32, flat.as_ptr(), uv.len() as i32, bounds.as_mut_ptr(), out.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        let v = |c: &[f64], i: usize| [c[i], c[i + 1], c[i + 2]];
        Ok((bounds, out.chunks_exact(12).map(|c| SurfacePoint { point: v(c, 0), du: v(c, 3), dv: v(c, 6), normal: v(c, 9) }).collect()))
    }

    /// Puntos donde las aristas de la forma cruzan el plano.
    pub fn plane_hits(&self, origin: P3, normal: P3) -> Result<Vec<P3>> {
        let max = 256;
        let mut out = vec![0.0; 3 * max];
        let n = unsafe { ffi::cad_plane_hits(self.ptr(), origin.as_ptr(), normal.as_ptr(), out.as_mut_ptr(), max as i32) };
        if n < 0 {
            return Err(last_error());
        }
        Ok(out.chunks_exact(3).take(n as usize).map(|c| [c[0], c[1], c[2]]).collect())
    }

    /// Curvas donde el plano corta la forma (compuesto de aristas).
    pub fn section(&self, origin: P3, normal: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_section(self.ptr(), origin.as_ptr(), normal.as_ptr()) })
    }

    /// Líneas visibles vistas desde la normal del plano, proyectadas sobre él
    /// (compuesto de aristas en 3D, sobre el plano).
    pub fn outline(&self, origin: P3, normal: P3, xdir: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_outline(self.ptr(), origin.as_ptr(), normal.as_ptr(), xdir.as_ptr()) })
    }

    /// Prisma de esta cara (plana) hacia su normal con las paredes inclinadas
    /// `angle` radianes (positivo: se angosta al subir).
    pub fn draft_prism(&self, height: f64, angle: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_draft_prism(self.ptr(), height, angle) })
    }

    /// Esta cara plana desplazada hacia afuera (o hacia adentro si es negativo).
    pub fn offset_face(&self, distance: f64) -> Result<Shape> {
        wrap(unsafe { ffi::cad_offset_face(self.ptr(), distance) })
    }

    /// Los sólidos de la forma, cada uno como forma propia.
    pub fn solids(&self) -> Result<Vec<Shape>> {
        let n = unsafe { ffi::cad_count_solids(self.ptr()) }.max(0) as usize;
        (0..n).map(|i| wrap(unsafe { ffi::cad_sub_shape(self.ptr(), 3, i as i32) })).collect()
    }

    /// Para cada cara de `part` (que salió de esta forma), su índice acá.
    pub fn face_indices_of(&self, part: &Shape) -> Result<Vec<Option<usize>>> {
        let mut out = vec![-1i32; part.face_count()];
        if !out.is_empty() && unsafe { ffi::cad_face_indices_in(self.ptr(), part.ptr(), out.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        Ok(out.into_iter().map(|i| (i >= 0).then_some(i as usize)).collect())
    }

    pub fn vertex_count(&self) -> usize {
        unsafe { ffi::cad_count_vertices(self.ptr()) }.max(0) as usize
    }

    /// Coordenadas de los vértices (en el orden de sus índices).
    pub fn vertices(&self) -> Result<Vec<P3>> {
        (0..self.vertex_count())
            .map(|i| {
                let mut p = [0.0; 3];
                if unsafe { ffi::cad_vertex_point(self.ptr(), i as i32, p.as_mut_ptr()) } == 0 {
                    return Err(last_error());
                }
                Ok(p)
            })
            .collect()
    }

    /// Vértice suelto en un punto.
    pub fn vertex(p: P3) -> Result<Shape> {
        wrap(unsafe { ffi::cad_make_vertex(p.as_ptr()) })
    }

    /// Distancia mínima a otra forma y los puntos más cercanos (en `self` y en `other`).
    pub fn min_distance(&self, other: &Shape) -> Option<(f64, P3, P3)> {
        let (mut a, mut b) = ([0.0; 3], [0.0; 3]);
        let d = unsafe { ffi::cad_min_distance(self.ptr(), other.ptr(), a.as_mut_ptr(), b.as_mut_ptr()) };
        (d >= 0.0).then_some((d, a, b))
    }

    /// Las caras a cada lado de cada arista (`None` si la arista es borde libre).
    pub fn edge_face_pairs(&self) -> Result<Vec<[Option<usize>; 2]>> {
        let n = self.edge_count();
        let mut out = vec![-1i32; 2 * n];
        if n > 0 && unsafe { ffi::cad_edge_face_pairs(self.ptr(), out.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        let f = |v: i32| (v >= 0).then_some(v as usize);
        Ok(out.as_chunks::<2>().0.iter().map(|c| [f(c[0]), f(c[1])]).collect())
    }

    /// Cara más cercana a `point` (índice, distancia). Con `normal`, solo caras
    /// cuya normal ahí forme un coseno ≥ `min_cos` con ella.
    pub fn closest_face(&self, point: P3, normal: Option<P3>, min_cos: f64) -> Option<(usize, f64)> {
        let mut d = 0.0;
        let n = normal.as_ref().map_or(std::ptr::null(), |n| n.as_ptr());
        let i = unsafe { ffi::cad_closest_face(self.ptr(), point.as_ptr(), n, min_cos, &mut d) };
        (i >= 0).then_some((i as usize, d))
    }

    /// Arista más cercana a `point`. Con `dir`, solo aristas paralelas
    /// (|cos| ≥ `min_cos`) en el punto más cercano.
    pub fn closest_edge(&self, point: P3, dir: Option<P3>, min_cos: f64) -> Option<(usize, f64)> {
        let mut d = 0.0;
        let t = dir.as_ref().map_or(std::ptr::null(), |t| t.as_ptr());
        let i = unsafe { ffi::cad_closest_edge(self.ptr(), point.as_ptr(), t, min_cos, &mut d) };
        (i >= 0).then_some((i as usize, d))
    }

    /// Caja que contiene la forma (mín, máx), sin calcular volumen ni inercia
    pub fn bounds(&self) -> Result<(P3, P3)> {
        let mut b = [0.0f64; 6];
        if unsafe { ffi::cad_bounds(self.ptr(), b.as_mut_ptr()) } == 0 {
            return Err(last_error());
        }
        Ok(([b[0], b[1], b[2]], [b[3], b[4], b[5]]))
    }

    pub fn mass(&self) -> Result<MassInfo> {
        let mut r = ffi::CadMassInfo::default();
        if unsafe { ffi::cad_mass_info(self.ptr(), &mut r) } == 0 {
            return Err(last_error());
        }
        let a = r.axes;
        Ok(MassInfo {
            volume: r.volume,
            area: r.area,
            center: r.center,
            bbox_min: r.bbox_min,
            bbox_max: r.bbox_max,
            inertia: r.inertia,
            axes: [[a[0], a[1], a[2]], [a[3], a[4], a[5]], [a[6], a[7], a[8]]],
        })
    }

    /// Malla para mostrar. `linear` en mm (error máximo a la superficie),
    /// `angular` en radianes.
    pub fn tessellate(&self, linear: f64, angular: f64) -> Result<Tessellation> {
        let mut m = std::mem::MaybeUninit::<ffi::CadMesh>::zeroed();
        let ok = unsafe { ffi::cad_tessellate(self.ptr(), linear, angular, m.as_mut_ptr()) };
        let mut m = unsafe { m.assume_init() };
        if ok == 0 {
            return Err(last_error());
        }
        // SAFETY: el puente reservó exactamente estos tamaños.
        let t = unsafe {
            let pos = std::slice::from_raw_parts(m.positions, m.n_vertices * 3);
            let nor = std::slice::from_raw_parts(m.normals, m.n_vertices * 3);
            let tri = std::slice::from_raw_parts(m.triangles, m.n_triangles * 3);
            let tf = std::slice::from_raw_parts(m.triangle_face, m.n_triangles);
            let off = std::slice::from_raw_parts(m.edge_offsets, m.n_edges + 1);
            let ep = std::slice::from_raw_parts(m.edge_points, off[m.n_edges] * 3);
            let p3 = |s: &[f64]| s.as_chunks::<3>().0.iter().map(|c| [c[0], c[1], c[2]]).collect::<Vec<P3>>();
            Tessellation {
                positions: p3(pos),
                normals: p3(nor),
                triangles: tri.as_chunks::<3>().0.iter().map(|c| [c[0], c[1], c[2]]).collect(),
                triangle_face: tf.iter().map(|&f| f as u32).collect(),
                edges: off.windows(2).map(|w| p3(&ep[w[0] * 3..w[1] * 3])).collect(),
            }
        };
        unsafe { ffi::cad_mesh_free(&mut m) };
        Ok(t)
    }

    // --- Archivos ---

    pub fn to_step(&self) -> Result<Vec<u8>> {
        take_bytes(|out, len| unsafe { ffi::cad_write_step(self.ptr(), out, len) })
    }

    /// STEP con varias piezas, cada una con nombre y color opcional (r, g, b en 0..1).
    pub fn parts_to_step(parts: &[(&Shape, &str, Option<[f64; 3]>)]) -> Result<Vec<u8>> {
        let (names, shapes, colors) = parts_ffi(parts);
        let name_ptrs: Vec<*const std::ffi::c_char> = names.iter().map(|n| n.as_ptr()).collect();
        take_bytes(|out, len| unsafe {
            ffi::cad_write_step_parts(shapes.as_ptr(), name_ptrs.as_ptr(), colors.as_ptr(), parts.len() as i32, out, len)
        })
    }

    /// STEP de ensamble con árbol (otros programas lo abren como ensamble): cada pieza una vez
    /// (forma en sus coordenadas, nombre y color), los ensambles por nombre (el primero es la
    /// raíz) y sus componentes: (ensamble, `Component`, matriz 3×4 rígida, nombre).
    pub fn assembly_to_step(parts: &[(&Shape, &str, Option<[f64; 3]>)], assemblies: &[&str], components: &[(usize, StepComponent, [[f64; 4]; 3], &str)]) -> Result<Vec<u8>> {
        let cstr = |n: &str| std::ffi::CString::new(n.replace('\0', "")).unwrap_or_default();
        let names: Vec<std::ffi::CString> = parts.iter().map(|(_, n, _)| cstr(n)).collect();
        let name_ptrs: Vec<*const std::ffi::c_char> = names.iter().map(|n| n.as_ptr()).collect();
        let shapes: Vec<*const ffi::CadShape> = parts.iter().map(|(s, _, _)| s.ptr()).collect();
        let colors: Vec<f64> = parts.iter().flat_map(|(_, _, c)| c.unwrap_or([-1.0; 3])).collect();
        let asm_names: Vec<std::ffi::CString> = assemblies.iter().map(|n| cstr(n)).collect();
        let asm_ptrs: Vec<*const std::ffi::c_char> = asm_names.iter().map(|n| n.as_ptr()).collect();
        let comp_names: Vec<std::ffi::CString> = components.iter().map(|c| cstr(c.3)).collect();
        let comp_ptrs: Vec<*const std::ffi::c_char> = comp_names.iter().map(|n| n.as_ptr()).collect();
        let parent: Vec<i32> = components.iter().map(|c| c.0 as i32).collect();
        let kind: Vec<i32> = components.iter().map(|c| matches!(c.1, StepComponent::Assembly(_)) as i32).collect();
        let reference: Vec<i32> = components.iter().map(|c| match c.1 { StepComponent::Part(i) | StepComponent::Assembly(i) => i as i32 }).collect();
        let matrix: Vec<f64> = components.iter().flat_map(|c| c.2.iter().flat_map(|r| r.iter().copied()).collect::<Vec<_>>()).collect();
        take_bytes(|out, len| unsafe {
            ffi::cad_write_step_assembly(
                shapes.as_ptr(),
                name_ptrs.as_ptr(),
                colors.as_ptr(),
                parts.len() as i32,
                asm_ptrs.as_ptr(),
                assemblies.len() as i32,
                parent.as_ptr(),
                kind.as_ptr(),
                reference.as_ptr(),
                matrix.as_ptr(),
                comp_ptrs.as_ptr(),
                components.len() as i32,
                out,
                len,
            )
        })
    }

    /// Líneas de la vista desde `eye` (hacia quien mira) con `xdir` a la derecha:
    /// aristas y contornos visibles y ocultos, como polilíneas en el plano de la vista.
    pub fn hlr(&self, eye: P3, xdir: P3, deflection: f64) -> Result<Vec<HlrLine>> {
        let bytes = take_bytes(|out, len| unsafe { ffi::cad_hlr(self.ptr(), eye.as_ptr(), xdir.as_ptr(), deflection, out, len) })?;
        let v: Vec<f64> = bytes.chunks_exact(8).map(|c| f64::from_ne_bytes(c.try_into().unwrap())).collect();
        let mut out = Vec::new();
        let mut k = 1;
        for _ in 0..v.first().copied().unwrap_or(0.0) as usize {
            let kind = match v[k] as u8 {
                0 => HlrKind::Visible,
                1 => HlrKind::VisibleOutline,
                2 => HlrKind::Hidden,
                3 => HlrKind::HiddenOutline,
                _ => HlrKind::Smooth,
            };
            let n = v[k + 1] as usize;
            let points = (0..n).map(|i| [v[k + 2 + 2 * i], v[k + 3 + 2 * i]]).collect();
            out.push(HlrLine { kind, points });
            k += 2 + 2 * n;
        }
        // Una oculta que cae entera sobre una visible no se dibuja (las aristas de
        // atrás de una caja vista de frente coinciden con las de adelante)
        let visible: Vec<[[f64; 2]; 2]> = out
            .iter()
            .filter(|l| matches!(l.kind, HlrKind::Visible | HlrKind::VisibleOutline | HlrKind::Smooth))
            .flat_map(|l| l.points.windows(2).map(|w| [w[0], w[1]]).collect::<Vec<_>>())
            .collect();
        let tol = deflection.max(1e-9) * 2.0;
        let on_visible = |p: &[f64; 2]| visible.iter().any(|seg| point_segment_distance(*p, seg[0], seg[1]) <= tol);
        out.retain(|l| {
            !matches!(l.kind, HlrKind::Hidden | HlrKind::HiddenOutline)
                || !(l.points.iter().all(on_visible) && l.points.windows(2).all(|w| on_visible(&[(w[0][0] + w[1][0]) / 2.0, (w[0][1] + w[1][1]) / 2.0])))
        });
        Ok(out)
    }

    pub fn from_step(data: &[u8]) -> Result<Shape> {
        wrap(unsafe { ffi::cad_read_step(data.as_ptr(), data.len()) })
    }

    /// Nombre de cada sólido de un STEP (el de su pieza; vacío si no tiene), en el
    /// orden de [`solids`](Self::solids) sobre lo que da [`from_step`](Self::from_step).
    pub fn step_solid_names(data: &[u8]) -> Result<Vec<String>> {
        let bytes = take_bytes(|out, len| unsafe { ffi::cad_step_solid_names(data.as_ptr(), data.len(), out, len) })?;
        Ok(String::from_utf8_lossy(&bytes).lines().map(|l| l.trim().to_string()).collect())
    }

    /// IGES: las caras sueltas se cosen y lo que cierra queda sólido. Con sólidos, la
    /// forma tiene solo los sólidos; sin ellos, las superficies abiertas; sin caras, las
    /// curvas (un dibujo 2D, ver [`curves_2d`](Self::curves_2d)).
    pub fn from_iges(data: &[u8]) -> Result<(Shape, IgesInfo)> {
        Self::from_iges_named(data).map(|(shape, info, _)| (shape, info))
    }

    /// Como [`from_iges`](Self::from_iges), con el nombre de cada sólido (el de las
    /// entidades de sus caras; vacío si no tiene), en el orden de [`solids`](Self::solids).
    /// Sin sólidos, la lista va vacía.
    pub fn from_iges_named(data: &[u8]) -> Result<(Shape, IgesInfo, Vec<String>)> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = temp_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(format!("pinocchio-{}-{n}.igs", std::process::id()));
        std::fs::write(&path, data).map_err(|e| Error(format!("no se pudo escribir el IGES temporal: {e}")))?;
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|e| Error(e.to_string()));
        let mut info = [0.0f64; 5];
        let (mut names_ptr, mut names_len): (*mut u8, usize) = (std::ptr::null_mut(), 0);
        let shape = c.and_then(|c| wrap(unsafe { ffi::cad_read_iges(c.as_ptr(), info.as_mut_ptr(), &mut names_ptr, &mut names_len) }));
        let _ = std::fs::remove_file(&path);
        let names = if names_ptr.is_null() {
            Vec::new()
        } else {
            let text = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(names_ptr, names_len) }).into_owned();
            unsafe { ffi::cad_bytes_free(names_ptr) };
            text.lines().map(|l| l.trim().to_string()).collect()
        };
        let info = IgesInfo { solids: info[0] as usize, open_surfaces: info[1] as usize, free_edges: info[2] as usize, curves: info[3] as usize, resolution: info[4] };
        Ok((shape?, info, names))
    }

    /// IGES en mm con varias piezas (nombre y color como [`parts_to_step`](Self::parts_to_step)).
    /// `brep`: sólidos (CAD modernos); si no, caras sueltas (CNC y programas viejos).
    pub fn parts_to_iges(parts: &[(&Shape, &str, Option<[f64; 3]>)], brep: bool) -> Result<Vec<u8>> {
        let (names, shapes, colors) = parts_ffi(parts);
        let name_ptrs: Vec<*const std::ffi::c_char> = names.iter().map(|n| n.as_ptr()).collect();
        take_bytes(|out, len| unsafe {
            ffi::cad_write_iges(shapes.as_ptr(), name_ptrs.as_ptr(), colors.as_ptr(), parts.len() as i32, brep as i32, out, len)
        })
    }

    pub fn to_iges(&self, brep: bool) -> Result<Vec<u8>> {
        Self::parts_to_iges(&[(self, "Pieza", None)], brep)
    }

    /// Las aristas vistas desde arriba (z descartada) como rectas, círculos, arcos,
    /// elipses y B-splines: lo que entiende un sketch.
    pub fn curves_2d(&self) -> Result<Vec<Curve2d>> {
        let bytes = take_bytes(|out, len| unsafe { ffi::cad_curves_2d(self.ptr(), out, len) })?;
        let d: Vec<f64> = bytes.chunks_exact(8).map(|c| f64::from_ne_bytes(c.try_into().unwrap())).collect();
        let mut out = Vec::new();
        let mut i = 0;
        let bad = || Error("curvas mal armadas".into());
        let take = |i: &mut usize, n: usize| -> Result<&[f64]> {
            let s = d.get(*i..*i + n).ok_or_else(bad)?;
            *i += n;
            Ok(s)
        };
        while i < d.len() {
            let kind = d[i] as i32;
            i += 1;
            out.push(match kind {
                0 => {
                    let v = take(&mut i, 4)?;
                    Curve2d::Line { a: [v[0], v[1]], b: [v[2], v[3]] }
                }
                1 => {
                    let v = take(&mut i, 3)?;
                    Curve2d::Circle { c: [v[0], v[1]], r: v[2] }
                }
                2 => {
                    let v = take(&mut i, 6)?;
                    Curve2d::Arc { c: [v[0], v[1]], a: [v[2], v[3]], b: [v[4], v[5]] }
                }
                3 => {
                    let v = take(&mut i, 11)?;
                    Curve2d::Ellipse { c: [v[0], v[1]], major: [v[2], v[3]], minor: [v[4], v[5]], arc: (v[6] == 0.0).then_some(([v[7], v[8]], [v[9], v[10]])) }
                }
                4 => {
                    let h = take(&mut i, 3)?;
                    let (degree, np, nk) = (h[0] as usize, h[1] as usize, h[2] as usize);
                    let p = take(&mut i, 3 * np)?;
                    let poles = p.chunks_exact(3).map(|c| [c[0], c[1]]).collect();
                    let weights = p.chunks_exact(3).map(|c| c[2]).collect();
                    let knots = take(&mut i, nk)?.to_vec();
                    Curve2d::BSpline { degree, poles, weights, knots }
                }
                _ => return Err(bad()),
            });
        }
        Ok(out)
    }

    /// Formato nativo de OCCT: exacto y rápido, para guardar formas importadas.
    pub fn to_brep(&self) -> Result<Vec<u8>> {
        take_bytes(|out, len| unsafe { ffi::cad_write_brep(self.ptr(), out, len) })
    }

    pub fn from_brep(data: &[u8]) -> Result<Shape> {
        wrap(unsafe { ffi::cad_read_brep(data.as_ptr(), data.len()) })
    }
}

fn take_bytes(f: impl FnOnce(*mut *mut u8, *mut usize) -> i32) -> Result<Vec<u8>> {
    let mut p: *mut u8 = std::ptr::null_mut();
    let mut len = 0usize;
    if f(&mut p, &mut len) == 0 || p.is_null() {
        return Err(last_error());
    }
    let v = unsafe { std::slice::from_raw_parts(p, len) }.to_vec();
    unsafe { ffi::cad_bytes_free(p) };
    Ok(v)
}

fn point_segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l2 = dx * dx + dy * dy;
    let t = if l2 < 1e-24 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) };
    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt()
}

/// Matriz 3×4 de rotación de `angle` alrededor de `axis`.
pub fn rotation_matrix(axis: Axis, angle: f64) -> [[f64; 4]; 3] {
    let d = axis.dir;
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let [x, y, z] = [d[0] / len, d[1] / len, d[2] / len];
    let (s, c) = angle.sin_cos();
    let t = 1.0 - c;
    let r = [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ];
    // Trasladar para rotar alrededor de axis.origin: p' = R(p − o) + o
    let o = axis.origin;
    let mut m = [[0.0; 4]; 3];
    for i in 0..3 {
        m[i][..3].copy_from_slice(&r[i]);
        m[i][3] = o[i] - (r[i][0] * o[0] + r[i][1] * o[1] + r[i][2] * o[2]);
    }
    m
}
