//! Recálculo del árbol. Una operación que falla queda marcada con su error y el
//! cuerpo sigue como estaba: las siguientes se recalculan igual.

use std::cell::RefCell;
use std::collections::HashMap;

use cad_occt::{Axis, Curve, Frame, History, Shape, SurfaceKind, SurfacePoint, with_history};
use serde::{Deserialize, Serialize};

use crate::document::{Document, ResolvedValue};
use crate::feature::*;
use crate::geom::*;
use crate::regions::{Loop, LoopPiece, Region, arc_sweep, find_regions};
use crate::sketch::{Geometry, Sketch, SketchConstraint, SketchStatus, SolveReport};
use crate::sketch3d::{ModelRef, Report3d, Sketch3d, Targets};
use crate::standard::Threading;
use crate::threads::{ThreadAxis, default_x, spec_name};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum FeatureState {
    Ok,
    /// Falló; `missing` dice qué referencias no se encontraron (si fue por eso).
    Error {
        message: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        missing: Vec<MissingRef>,
    },
    /// Se calculó con parte de lo elegido: el resto ya no está.
    Warning { message: String, missing: Vec<MissingRef> },
    Suppressed,
    RolledBack,
}

/// Referencia de una operación que no se encontró: el campo (como se llama en
/// la operación: `edges`, `faces`, `regions`, `plane`, `neutral`, `axis`,
/// `extent`) y su posición en la lista (0 si es una sola).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissingRef {
    pub field: String,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeatureStatus {
    pub id: FeatureId,
    #[serde(flatten)]
    pub state: FeatureState,
    /// Milisegundos que tardó la última vez que se calculó (de la caché, el de entonces).
    #[serde(default)]
    pub ms: f64,
    /// Piezas que eligió sola (sin alcance elegido; p. ej. la más cercana a un agujero).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_scope: Vec<PartId>,
    /// Flechas y arcos para el visor (extrusiones, giros, desplazamientos...).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handles: Vec<Handle>,
    /// Lo que la operación midió para mostrar (relieve: medidas en el plano y sobre la piel).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Flecha de una operación en el visor: hacia dónde va y hasta dónde llega.
/// Al pincharla se invierte; al arrastrarla cambia el largo (según `kind`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Handle {
    pub origin: P3,
    /// Sentido en que avanza (unitario).
    pub dir: P3,
    /// Hasta dónde llega la punta (mm desde `origin`).
    pub length: f64,
    /// Sentido efectivo: en la extrusión y la chapa, el `reverse`/`flip` con
    /// que se calculó; en el agujero, si va a favor de la normal del plano.
    pub reversed: bool,
    pub kind: HandleKind,
    /// Arco (giros): el eje del giro, unitario. Entonces `origin` es el
    /// centro (sobre el eje), `dir` hacia dónde arranca el arco y `length` su radio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub axis: Option<P3>,
    /// Arco: dónde está la punta (grados desde `dir` alrededor de `axis`, con signo).
    #[serde(default)]
    pub angle: f64,
    /// Qué número cambia, si la operación tiene varias flechas (desplazar: 0, 1, 2 = X, Y, Z).
    #[serde(default)]
    pub slot: u8,
}

impl Handle {
    /// Flecha desde `origin` hacia `dir` hasta `length` mm.
    pub fn arrow(origin: P3, dir: P3, length: f64, reversed: bool, kind: HandleKind) -> Handle {
        Handle { origin, dir, length, reversed, kind, axis: None, angle: 0.0, slot: 0 }
    }

    /// Arco de radio `radius` alrededor de `axis` (por `center`), desde `start` hasta `angle` grados.
    pub fn arc(center: P3, axis: P3, start: P3, radius: f64, angle: f64, kind: HandleKind) -> Handle {
        Handle { origin: center, dir: start, length: radius, reversed: false, kind, axis: Some(axis), angle, slot: 0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandleKind {
    /// La punta es la distancia (o la profundidad).
    Blind,
    /// La punta es la mitad de la distancia.
    Symmetric,
    /// La punta es la distancia del primer lado.
    TwoSides,
    /// El largo no se cambia arrastrando (pasante, hasta una cara...).
    Fixed,
    /// Flecha que va con la pieza (desplazar): arrastrar suma al valor que
    /// había lo que se corrió la punta; `length` es solo el tamaño en pantalla.
    Move,
}

/// Sketch ya resuelto y ubicado.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchResult {
    pub plane: Plane,
    /// El plano antes de orientarlo (`x_axis`, `flip_normal`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Plane>,
    pub sketch: Sketch,
    pub report: SolveReport,
    pub regions: Vec<Region>,
}

/// Sólido con el origen de cada cara (`tags[i]` = orígenes de la cara i).
#[derive(Debug, Clone)]
struct Tagged {
    shape: Shape,
    tags: Vec<Vec<FaceTag>>,
}

/// Geometría de referencia calculada (mm, Z arriba).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RefGeom {
    Plane { plane: Plane },
    Axis { origin: P3, dir: P3 },
    Point { point: P3 },
    /// Curva (hélice), como polilínea para dibujarla.
    Curve { points: Vec<P3> },
    /// Varias curvas (un sketch 3D o envuelto), una polilínea por arista.
    Curves { lines: Vec<Vec<P3>> },
    /// Sistema de coordenadas: origen y ejes unitarios (derecho: z = x × y).
    Frame { origin: P3, x: P3, y: P3, z: P3 },
    /// Cota: el valor (mm o grados, con `unit`), lo que se dibuja (polilíneas) y
    /// dónde va el número.
    Dimension { value: f64, unit: String, lines: Vec<Vec<P3>>, label: P3 },
}

impl RefGeom {
    /// Eje `which` de un sistema de coordenadas.
    pub fn frame_axis(&self, which: FrameAxis) -> Option<Axis> {
        let RefGeom::Frame { origin, x, y, z } = self else { return None };
        let dir = match which {
            FrameAxis::X => *x,
            FrameAxis::Y => *y,
            FrameAxis::Z => *z,
        };
        Some(Axis { origin: *origin, dir })
    }

    /// Plano de un sistema de coordenadas perpendicular a `normal`, con la
    /// misma orientación que los planos base (planta, frente, lateral).
    pub fn frame_plane(&self, normal: FrameAxis) -> Option<Plane> {
        let RefGeom::Frame { origin, x, y, z } = self else { return None };
        let origin = *origin;
        Some(match normal {
            FrameAxis::Z => Plane { origin, normal: *z, x_dir: *x },
            FrameAxis::Y => Plane { origin, normal: scale(*y, -1.0), x_dir: *x },
            FrameAxis::X => Plane { origin, normal: *x, x_dir: *y },
        })
    }
}

/// Sketch 3D resuelto.
#[derive(Debug, Clone, Serialize)]
pub struct Sketch3dResult {
    pub sketch: Sketch3d,
    pub report: Report3d,
}

/// Pieza calculada.
#[derive(Debug, Clone)]
pub struct Part {
    pub id: PartId,
    pub shape: Shape,
    /// Orígenes de cada cara de la pieza.
    pub tags: Vec<Vec<FaceTag>>,
    /// Pieza de malla (nació de un escaneo o de una booleana con uno): sus
    /// triángulos, que mandan en las booleanas (por manifold, sin OCCT; ver
    /// `mesh_bool`). `shape` es la misma malla como sólido OCCT.
    pub mesh: Option<crate::mesh_bool::MeshData>,
}

impl Part {
    /// Superficie (caras sin volumen) en vez de sólido.
    pub fn is_surface(&self) -> bool {
        is_surface(&self.shape)
    }
}

/// Sin sólidos adentro: caras o conchas sueltas.
pub fn is_surface(shape: &Shape) -> bool {
    shape.solids().is_ok_and(|s| s.is_empty())
}

#[derive(Debug, Default)]
pub struct Evaluation {
    /// Todas las piezas juntas (la pieza misma si hay una sola): sus caras y
    /// aristas son las de cada pieza, en el orden de `parts`.
    pub body: Option<Shape>,
    /// Diagonal de la caja del cuerpo, con el cuerpo de cuando se midió.
    diag_memo: std::sync::Mutex<Option<(Shape, f64)>>,
    /// Orígenes de cada cara del cuerpo (mismo orden que sus índices).
    pub face_tags: Vec<Vec<FaceTag>>,
    /// Piezas, en el orden en que se crearon.
    pub parts: Vec<Part>,
    /// Piezas de contexto de un ensamble (solo de referencia, EN14).
    pub context: Vec<PartId>,
    pub status: Vec<FeatureStatus>,
    pub sketches: HashMap<FeatureId, SketchResult>,
    pub sketches3d: HashMap<FeatureId, Sketch3dResult>,
    /// Planos, ejes y puntos de referencia.
    pub references: HashMap<FeatureId, RefGeom>,
    /// Qué se dedujo de lo elegido en las referencias por clics («Plano medio», «Por dos puntos»...).
    pub ref_kinds: HashMap<FeatureId, String>,
    /// Curvas de referencia (alambres), para barridos.
    pub curves: HashMap<FeatureId, Shape>,
    /// Herramienta de cada operación que la tiene (para patrones y simetrías).
    tools: HashMap<FeatureId, (Tagged, BodyOp)>,
    /// Parámetros y campos vinculados, ya calculados.
    pub parameters: Vec<ResolvedValue>,
    pub bindings: Vec<ResolvedValue>,
    /// Cuántas operaciones se calcularon (las demás salieron de la caché).
    pub recomputed: usize,
    /// Se cortó a medias (ver `EvalCache::cancel`): no es el resultado del documento.
    pub cancelled: bool,
    /// Roscas (agujeros roscados, roscas, tornillos y tuercas), en orden.
    pub threads: Vec<ThreadAxis>,
    /// Engranes, en orden (para engranar otros con ellos).
    pub gears: Vec<crate::gear_part::GearAxis>,
    /// Dobleces de las pestañas, en orden (para los alivios de esquina).
    pub bends: Vec<BendInfo>,
    /// Piezas reemplazadas por cortes que las parten y uniones, en orden.
    pub replaced: Vec<Replaced>,
    /// Desarrollos hechos como pieza, para volver a doblar lo que se les corte.
    pub flats: HashMap<FeatureId, FlatRecord>,
}

/// Cómo se hizo un desarrollo como pieza: de qué pieza doblada (y cómo era en ese
/// momento), la chapa plana que salió y dónde se puso.
#[derive(Debug, Clone)]
pub struct FlatRecord {
    pub source: PartId,
    pub folded: Shape,
    pub original: Shape,
    /// Corrimiento del plano del desarrollo a donde quedó la pieza (z = 0 abajo)
    pub shift: P3,
    pub k_factor: f64,
    pub thickness: f64,
}

/// Piezas que una operación consumió y las que salieron: un corte que parte
/// una pieza en varias, o una unión de varias en una. Las de `from` ya no
/// están (el Outliner las muestra tachadas); las referencias a ellas pasan a
/// las de `into`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Replaced {
    pub feature: FeatureId,
    pub from: Vec<PartId>,
    pub into: Vec<PartId>,
}

/// Arista de la chapa de la que sale una pestaña.
#[derive(Debug, Clone, Serialize)]
pub struct BendInfo {
    pub feature: FeatureId,
    pub part: PartId,
    pub start: P3,
    pub end: P3,
    /// Normal de la cara de la arista (la chapa queda del otro lado)
    pub normal: P3,
    pub thickness: f64,
    /// Hacia dónde dobla, normal del canto (afuera), radio interior, ángulo
    /// (grados) y largo de la pared
    pub bend: P3,
    pub outward: P3,
    pub radius: f64,
    pub angle: f64,
    pub length: f64,
}

/// Lo que una pestaña sabe de su arista, para los alivios.
struct FlangeGeom {
    start: P3,
    end: P3,
    /// De `start` a `end`
    dir: P3,
    /// Normal de la cara de la arista
    n: P3,
    /// Normal del canto (hacia afuera de la chapa)
    m: P3,
    t: f64,
    r: f64,
    /// Hacia dónde dobla
    b: P3,
    angle: f64,
    length: f64,
    /// Sale de una arista circular: sin alivios, esquinas ni desarrollo
    curved: bool,
}

/// Estado después de una operación, guardado por la huella de todo lo que
/// llevó hasta ahí (la operación y las anteriores).
#[derive(Debug, Clone)]
struct CacheEntry {
    body: Option<Shape>,
    face_tags: Vec<Vec<FaceTag>>,
    parts: Vec<Part>,
    state: FeatureState,
    ms: f64,
    sketch: Option<SketchResult>,
    sketch3d: Option<Sketch3dResult>,
    reference: Option<RefGeom>,
    ref_kind: Option<String>,
    note: Option<String>,
    curve: Option<Shape>,
    tool: Option<(Tagged, BodyOp)>,
    threads: Vec<ThreadAxis>,
    gears: Vec<crate::gear_part::GearAxis>,
    bends: Vec<BendInfo>,
    replaced: Vec<Replaced>,
    flat: Option<FlatRecord>,
    auto_scope: Vec<PartId>,
    handles: Vec<Handle>,
    /// Para descartar las menos usadas.
    used: u64,
}

/// Caché del recálculo por operación: cambiar algo al final de un historial
/// largo solo recalcula desde ahí. Las huellas encadenan cada operación con
/// las anteriores, así se reutiliza cualquier prefijo ya calculado (la vista
/// previa de una operación y el documento guardado comparten el comienzo).
#[derive(Debug)]
pub struct EvalCache {
    entries: HashMap<u64, CacheEntry>,
    clock: u64,
    /// Reloj al empezar el recálculo en curso: lo usado desde ahí se bota al final.
    epoch: u64,
    /// Sketches ya resueltos por su contenido (con lo proyectado del cuerpo):
    /// cambiar una operación de antes invalida la cadena, pero un sketch igual
    /// no se vuelve a resolver ni a buscar sus regiones.
    sketches: SketchMemo,
    /// Máximo de estados guardados (entre todas las pestañas).
    pub capacity: usize,
    /// Cancelar: si el contador ya no vale lo que tenía al empezar, el
    /// recálculo para antes de la próxima operación sin caché (lo hecho queda
    /// guardado) y sale con `cancelled`.
    pub cancel: Option<(&'static std::sync::atomic::AtomicU64, u64)>,
}

impl Default for EvalCache {
    fn default() -> Self {
        Self { entries: HashMap::new(), clock: 0, epoch: 0, sketches: HashMap::new(), capacity: 512, cancel: None }
    }
}

impl EvalCache {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.sketches.clear();
    }

    fn get(&mut self, key: u64) -> Option<&CacheEntry> {
        self.clock += 1;
        let clock = self.clock;
        let e = self.entries.get_mut(&key)?;
        e.used = clock;
        Some(e)
    }

    fn put(&mut self, key: u64, mut e: CacheEntry) {
        self.clock += 1;
        e.used = self.clock;
        self.entries.insert(key, e);
        if self.entries.len() > self.capacity {
            // Fuera la cuarta parte menos usada, primero lo que no tocó el
            // recálculo en curso: botar el comienzo de la cadena que se está
            // recorriendo obligaba a rehacerlo en el cambio siguiente
            let epoch = self.epoch;
            let mut by_use: Vec<(bool, u64, u64)> = self.entries.iter().map(|(k, e)| (e.used >= epoch, e.used, *k)).collect();
            by_use.sort_unstable();
            for (_, _, k) in by_use.iter().take(self.entries.len() / 4) {
                self.entries.remove(k);
            }
        }
    }
}

/// Huella de una operación encadenada con la anterior: todo lo que el cálculo
/// lee (la operación ya resuelta, si está suprimida o detrás de la barra). El
/// nombre no entra: renombrar no recalcula.
/// Semilla de la caché: la impresora y el material cuando existen
fn fabrication_key(doc: &Document) -> u64 {
    use std::hash::{Hash, Hasher};
    let Some(fab) = &doc.fabrication else { return 0 };
    let t = fab.tolerances();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for v in [t.clearance, t.hole_comp, t.min_wall].into_iter().chain(t.shrink) {
        v.to_bits().hash(&mut h);
    }
    (fab.fit as u8).hash(&mut h);
    fab.compensate_all.hash(&mut h);
    h.finish() | 1
}

/// Sketch resuelto, su informe y sus regiones, por la huella del sketch a resolver
type SketchMemo = HashMap<u64, (Sketch, SolveReport, Vec<Region>)>;

/// Hasta cuántos sketches resueltos se guardan (lleno, se empieza de nuevo)
const SKETCH_MEMO_MAX: usize = 256;

/// Lleva lo que escribe serde directo al hasher (sin armar el texto JSON)
struct HashSink<'a>(&'a mut std::collections::hash_map::DefaultHasher);

impl std::io::Write for HashSink<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        std::hash::Hasher::write(self.0, bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn fingerprint(prev: u64, f: &Feature, rolled_back: bool) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    prev.hash(&mut h);
    f.id.hash(&mut h);
    f.suppressed.hash(&mut h);
    rolled_back.hash(&mut h);
    // Separador entre los dos: que no se confundan los límites
    let _ = serde_json::to_writer(HashSink(&mut h), &f.kind);
    0xffu8.hash(&mut h);
    let _ = serde_json::to_writer(HashSink(&mut h), &f.scope);
    f.keep_tool.hash(&mut h);
    f.tool_offset.to_bits().hash(&mut h);
    // Lo traído de otra pestaña no se guarda: cuenta su huella
    if let FeatureKind::Derived(d) = &f.kind {
        (d.source.hash, &d.source.error).hash(&mut h);
    }
    h.finish()
}

impl Evaluation {
    /// Dirección de un eje en el diseño ya calculado.
    pub fn axis_dir(&self, spec: &AxisSpec) -> R<P3> {
        Ok(match spec {
            AxisSpec::X => [1.0, 0.0, 0.0],
            AxisSpec::Y => [0.0, 1.0, 0.0],
            AxisSpec::Z => [0.0, 0.0, 1.0],
            AxisSpec::Custom { direction, .. } => normalize(*direction),
            AxisSpec::Reference { feature } => match self.references.get(feature) {
                Some(RefGeom::Axis { dir, .. }) => *dir,
                _ => return Err("el eje de referencia no está calculado".into()),
            },
            AxisSpec::Frame { feature, axis } => match self.references.get(feature).and_then(|g| g.frame_axis(*axis)) {
                Some(a) => a.dir,
                None => return Err("el sistema de coordenadas no está calculado".into()),
            },
            AxisSpec::SketchLine { sketch, line } => {
                let s = self.sketches.get(sketch).ok_or("el sketch del eje no está calculado")?;
                let Geometry::Line { start, end } = s.sketch.entity(*line).map_err(err)?.geometry else {
                    return Err("el eje debe ser una línea".into());
                };
                let a = s.plane.to_world(s.sketch.point(start).map_err(err)?);
                let b = s.plane.to_world(s.sketch.point(end).map_err(err)?);
                normalize(sub(b, a))
            }
            AxisSpec::Edge { edge } => {
                let i = self.resolve_edge(edge)?;
                let info = self.body.as_ref().ok_or("todavía no hay un sólido")?.edge_info(i).map_err(err)?;
                match info.circle {
                    Some((_, axis, _)) => axis,
                    None => normalize(sub(info.end, info.start)),
                }
            }
        })
    }

    /// Eje x que tendría el sketch `feature` con la horizontal `x_axis` (para
    /// girar el dibujo y que quede en su lugar al cambiarla).
    pub fn sketch_x(&self, feature: FeatureId, x_axis: Option<&AxisSpec>) -> R<P3> {
        let s = self.sketches.get(&feature).ok_or("el sketch no está calculado")?;
        let base = s.base.unwrap_or(s.plane);
        let x = match x_axis {
            Some(a) => Some(self.axis_dir(a)?),
            None => None,
        };
        Ok(base.oriented(x, false).x_dir)
    }

    pub fn state(&self, id: FeatureId) -> Option<&FeatureState> {
        self.status.iter().find(|s| s.id == id).map(|s| &s.state)
    }

    /// Caras y aristas de cada pieza dentro del cuerpo: (pieza, caras, aristas).
    pub fn part_ranges(&self) -> Vec<(PartId, std::ops::Range<usize>, std::ops::Range<usize>)> {
        let (mut f, mut e) = (0, 0);
        self.parts
            .iter()
            .map(|p| {
                let (nf, ne) = (p.shape.face_count(), p.shape.edge_count());
                let r = (p.id, f..f + nf, e..e + ne);
                f += nf;
                e += ne;
                r
            })
            .collect()
    }

    /// Pieza dueña de una cara del cuerpo.
    pub fn part_of_face(&self, face: usize) -> Option<PartId> {
        self.part_ranges().into_iter().find(|(_, f, _)| f.contains(&face)).map(|(id, _, _)| id)
    }

    pub fn errors(&self) -> Vec<(FeatureId, String)> {
        self.status
            .iter()
            .filter_map(|s| match &s.state {
                FeatureState::Error { message, .. } => Some((s.id, message.clone())),
                _ => None,
            })
            .collect()
    }

    /// Herramienta de una operación (el prisma de una extrusión, la primitiva…)
    /// y cómo se combinó con el cuerpo; para la vista previa.
    pub fn tool(&self, id: FeatureId) -> Option<(&Shape, BodyOp)> {
        self.tools.get(&id).map(|(t, op)| (&t.shape, *op))
    }

    /// Referencia estable a una cara del cuerpo actual.
    pub fn face_ref(&self, face: usize) -> Option<FaceRef> {
        let info = self.body.as_ref()?.face_info(face).ok()?;
        let tags = self.face_tags.get(face).cloned().unwrap_or_default();
        Some(FaceRef { point: info.point, normal: info.normal, tags })
    }

    /// Referencia estable a una arista del cuerpo actual.
    pub fn edge_ref(&self, edge: usize) -> Option<EdgeRef> {
        self.edge_refs(&[edge]).pop().flatten()
    }

    /// [`edge_ref`](Self::edge_ref) de varias aristas: las caras de cada lado
    /// se leen una vez (por arista era recorrer todo el cuerpo cada vez).
    pub fn edge_refs(&self, edges: &[usize]) -> Vec<Option<EdgeRef>> {
        let (Some(body), Ok(pairs)) = (self.body.as_ref(), self.body.as_ref().map_or(Ok(Vec::new()), |b| b.edge_face_pairs())) else {
            return vec![None; edges.len()];
        };
        let side = |f: Option<usize>| f.and_then(|f| self.face_tags.get(f).cloned()).unwrap_or_default();
        edges
            .iter()
            .map(|&edge| {
                let info = body.edge_info(edge).ok()?;
                let pair = pairs.get(edge).copied()?;
                let sides = vec![side(pair[0]), side(pair[1])];
                let sides = if sides.iter().all(|s| !s.is_empty()) { sides } else { vec![] };
                Some(EdgeRef { point: info.mid, direction: info.tangent, sides })
            })
            .collect()
    }

    fn diag(&self) -> f64 {
        let Some(body) = self.body.as_ref() else { return 1.0 };
        // Recordada mientras el cuerpo sea el mismo (la caja exacta se pedía
        // decenas de veces por operación)
        let mut memo = self.diag_memo.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((shape, d)) = memo.as_ref()
            && shape.is_same(body)
        {
            return *d;
        }
        let d = body.bounds().ok().map_or(1.0, |(lo, hi)| norm(sub(hi, lo)).max(1.0));
        *memo = Some((body.clone(), d));
        d
    }

    /// Índice de la cara del cuerpo que corresponde a la referencia.
    pub fn resolve_face(&self, r: &FaceRef) -> R<usize> {
        let body = self.body.as_ref().ok_or("todavía no hay un sólido")?;
        // Por origen: las caras que lo conservan (la primera etiqueta es la
        // principal); entre ellas, la más cercana al punto guardado
        for wanted in [&r.tags[..r.tags.len().min(1)], &r.tags[..]] {
            let candidates: Vec<usize> = (0..self.face_tags.len())
                .filter(|&f| self.face_tags[f].iter().any(|t| wanted.contains(t)))
                .collect();
            let dist = body.face_distances(&candidates, r.point);
            if let Some(best) = candidates
                .iter()
                .zip(dist)
                .map(|(&f, d)| (f, d.unwrap_or(f64::MAX)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
            {
                return Ok(best.0);
            }
        }
        let (i, d) = body
            .closest_face(r.point, Some(r.normal), 0.9)
            .ok_or("la cara de referencia ya no existe")?;
        if d > self.diag() * 0.5 {
            return Err("la cara de referencia ya no existe".into());
        }
        Ok(i)
    }

    /// Índice de la arista del cuerpo que corresponde a la referencia.
    pub fn resolve_edge(&self, r: &EdgeRef) -> R<usize> {
        let body = self.body.as_ref().ok_or("todavía no hay un sólido")?;
        // Por origen: la arista entre una cara de cada lado
        if r.sides.len() == 2 && r.sides.iter().all(|s| !s.is_empty()) {
            let has = |f: Option<usize>, side: &[FaceTag]| {
                f.and_then(|f| self.face_tags.get(f)).is_some_and(|ts| ts.iter().any(|t| side.contains(t)))
            };
            let pairs = body.edge_face_pairs().map_err(err)?;
            let candidates: Vec<usize> = pairs
                .iter()
                .enumerate()
                .filter(|(_, [a, b])| {
                    (has(*a, &r.sides[0]) && has(*b, &r.sides[1])) || (has(*a, &r.sides[1]) && has(*b, &r.sides[0]))
                })
                .map(|(e, _)| e)
                .collect();
            let dist = body.edge_distances(&candidates, r.point);
            let best = candidates.iter().zip(dist).map(|(&e, d)| (e, d.unwrap_or(f64::MAX))).min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((e, _)) = best {
                return Ok(e);
            }
        }
        let (i, d) = body
            .closest_edge(r.point, Some(r.direction), 0.9)
            .ok_or("la arista de referencia ya no existe")?;
        if d > self.diag() * 0.5 {
            return Err("la arista de referencia ya no existe".into());
        }
        Ok(i)
    }
}

type R<T> = Result<T, String>;
type ShapeFn = Box<dyn Fn(&Shape) -> R<Shape>>;

/// Delgada: el anillo entre el contorno desplazado hacia afuera y hacia adentro
/// (extrusión y revolución delgadas); sin espesor, las caras como están.
fn thin_faces(faces: Vec<Shape>, thin: Option<f64>, warn: impl Fn(String)) -> R<Vec<Shape>> {
    match thin {
        Some(t) if t > 0.0 => faces
            .iter()
            .map(|f| {
                let outer = f.offset_face(t / 2.0).map_err(err)?;
                match f.offset_face(-t / 2.0) {
                    Ok(inner) => outer.cut(&inner).map_err(err),
                    // Más angosto que la pared: queda lleno
                    Err(_) => {
                        warn(format!("una región es más angosta que la pared de {t} mm: quedó llena"));
                        Ok(outer)
                    }
                }
            })
            .collect(),
        Some(_) => Err("el espesor tiene que ser mayor que cero".into()),
        None => Ok(faces),
    }
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn tag(feature: FeatureId, name: impl Into<String>) -> FaceTag {
    FaceTag { feature, name: name.into() }
}

/// Orígenes de las caras de un resultado a partir de los de sus entradas.
/// Devuelve también cuántas entradas de la historia se consumieron (lo que
/// sigue son caras generadas por aristas, en redondeos y chaflanes).
fn propagate(inputs: &[&[Vec<FaceTag>]], h: &History, n_out: usize) -> (Vec<Vec<FaceTag>>, usize) {
    let mut out = vec![Vec::new(); n_out];
    let mut k = 0;
    for tags in inputs {
        for t in tags.iter() {
            if let Some(images) = h.images.get(k) {
                for &f in images {
                    if let Some(slot) = out.get_mut(f) {
                        for x in t {
                            if !slot.contains(x) {
                                slot.push(x.clone());
                            }
                        }
                    }
                }
            }
            k += 1;
        }
    }
    (out, k)
}

/// Dobladillo cerrado (180° sin radio): la pared queda apoyada en la chapa. Con radio cero
/// las dos se tocarían en toda la cara y se fundirían en una sola: queda una rendija mínima
/// (y el doblez sigue siendo un cilindro para el desarrollo).
fn closed_hem(r: f64, t: f64, angle: f64) -> f64 {
    let least = (t * 0.01).max(0.005);
    if angle >= 180.0 - 1e-9 && r < least { least } else { r }
}

/// Copia de los orígenes con un sufijo (copias de patrones y simetrías).
fn suffixed(tags: &[Vec<FaceTag>], h: &History, n_out: usize, suffix: &str) -> Vec<Vec<FaceTag>> {
    let renamed: Vec<Vec<FaceTag>> =
        tags.iter().map(|ts| ts.iter().map(|t| FaceTag { feature: t.feature, name: format!("{}{suffix}", t.name) }).collect()).collect();
    propagate(&[&renamed], h, n_out).0
}

fn occt_err(e: String) -> cad_occt::Error {
    cad_occt::Error(e)
}

/// Aviso de un corte que no se lleva nada.
/// El prisma menos el escaneo, solo los sólidos que arrancan en el plano del
/// perfil (lo que queda del otro lado del escaneo se descarta).
/// Lo del prisma que va desde su comienzo (la tapa en `start`, normal a `cap`)
/// hasta la lámina `sheet` (una cara curva extendida): se parte con ella y quedan
/// los pedazos que arrancan en la tapa.
fn until_sheet(prism: &Shape, sheet: &Shape, start: P3, cap: P3) -> R<Shape> {
    let pieces = prism.split_by(std::slice::from_ref(sheet)).map_err(err)?.solids().map_err(err)?;
    let size = prism.bbox().map(|m| norm(sub(m.bbox_max, m.bbox_min))).unwrap_or(1.0).max(1.0);
    let starts = |s: &Shape| {
        (0..s.face_count()).any(|i| {
            s.face_info(i).is_ok_and(|f| f.surface == SurfaceKind::Plane && dot(f.normal, cap).abs() > 0.999 && dot(sub(f.point, start), cap).abs() < size * 1e-6)
        })
    };
    if pieces.len() < 2 {
        return Err("la cara no corta el perfil: no tapa lo que se extruye".into());
    }
    let kept: Vec<Shape> = pieces.into_iter().filter(starts).collect();
    match kept.len() {
        0 => Err("no quedó nada entre el perfil y la cara".into()),
        1 => Ok(kept.into_iter().next().unwrap()),
        _ => fuse(kept),
    }
}

/// La malla cerrada de un escaneo preparado (los mismos avisos que `scan_solid`).
fn scan_data(mesh: Option<&ScanBodyMesh>) -> R<crate::mesh_bool::MeshData> {
    let mesh = mesh.ok_or("no hay un escaneo elegido")?;
    if let Some(e) = &mesh.error {
        return Err(format!("no se pudo preparar el escaneo: {e}"));
    }
    if mesh.data.1.is_empty() {
        return Err("no hay un escaneo elegido".into());
    }
    Ok(mesh.data.clone())
}

fn mesh_bounds(v: &[P3]) -> (P3, P3) {
    v.iter().fold(([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]), |(lo, hi), p| ([0, 1, 2].map(|k| lo[k].min(p[k])), [0, 1, 2].map(|k| hi[k].max(p[k]))))
}

/// Varias mallas cerradas (pedazos sueltos) en una.
fn merge_meshes(pieces: &[crate::mesh_bool::MeshData]) -> crate::mesh_bool::MeshData {
    let mut v = Vec::new();
    let mut t = Vec::new();
    for p in pieces {
        let base = v.len() as u32;
        v.extend_from_slice(&p.0);
        t.extend(p.1.iter().map(|tri| tri.map(|i| i + base)));
    }
    std::sync::Arc::new((v, t))
}

fn translate_mesh(m: &crate::mesh_bool::MeshData, by: P3) -> crate::mesh_bool::MeshData {
    std::sync::Arc::new((m.0.iter().map(|p| add(*p, by)).collect(), m.1.clone()))
}

/// El punto de la malla más lejos a lo largo de `n` desde `origin`.
fn mesh_tip(m: &crate::mesh_bool::MeshData, origin: P3, n: P3) -> f64 {
    m.0.iter().map(|p| dot(sub(*p, origin), n)).fold(f64::NEG_INFINITY, f64::max)
}

/// ¿Tiene la malla vértices en el plano (`origin`, `n`)? (la tapa donde arranca el prisma)
fn mesh_starts(m: &crate::mesh_bool::MeshData, origin: P3, n: P3, tol: f64) -> bool {
    m.0.iter().any(|p| dot(sub(*p, origin), n).abs() < tol)
}

/// Como `keep_seen`, con mallas: los pedazos que se ven primero desde `from` hacia `dir`.
fn mesh_keep_seen(pieces: Vec<crate::mesh_bool::MeshData>, from: &[P3], dir: P3) -> R<crate::mesh_bool::MeshData> {
    if pieces.is_empty() {
        return Err("no quedó nada: ¿las regiones caen sobre la piel?".into());
    }
    let rays: Vec<MeshRay> = pieces.iter().map(|p| MeshRay::new(&p.0, &p.1)).collect();
    let mut keep = vec![false; pieces.len()];
    for p in from {
        if let Some((k, _)) = rays.iter().enumerate().filter_map(|(k, m)| m.hit(*p, dir).map(|t| (k, t))).min_by(|a, b| a.1.total_cmp(&b.1)) {
            keep[k] = true;
        }
    }
    let kept: Vec<_> = pieces.into_iter().zip(keep).filter(|(_, k)| *k).map(|(m, _)| m).collect();
    if kept.is_empty() {
        return Err("desde el sketch no se ve la piel".into());
    }
    Ok(merge_meshes(&kept))
}

/// Como `keep_starting`, con mallas: los pedazos que arrancan en el plano del sketch.
fn mesh_keep_starting(pieces: Vec<crate::mesh_bool::MeshData>, origin: P3, n: P3, size: f64) -> R<crate::mesh_bool::MeshData> {
    let kept: Vec<_> = pieces.into_iter().filter(|m| mesh_starts(m, origin, n, size * 1e-6)).collect();
    if kept.is_empty() {
        return Err("el plano del sketch no queda adentro del material".into());
    }
    Ok(merge_meshes(&kept))
}

/// Como `until_scan`, con mallas: el prisma menos el escaneo, los pedazos que
/// arrancan en el plano del perfil; error si alguno no encuentra el escaneo.
fn mesh_until_scan(prism: &Shape, scan: &crate::mesh_bool::MeshData, origin: P3, n: P3, cap: P3) -> R<crate::mesh_bool::MeshData> {
    let (lo, hi) = prism.bounds().map_err(err)?;
    let size = norm(sub(hi, lo)).max(1.0);
    let pmesh = crate::mesh_bool::shape_mesh(prism)?;
    // El fin del prisma por sus vértices (con la caja, en un plano inclinado,
    // quedaba más lejos que cualquier punta y el «no encuentra el escaneo» no salía)
    let far = mesh_tip(&pmesh, origin, n).max(0.0);
    let rest = crate::mesh_bool::boolean(&pmesh, std::slice::from_ref(scan), crate::mesh_bool::MeshOp::Difference)?;
    let kept: Vec<_> = rest.into_iter().filter(|m| mesh_starts(m, origin, cap, size * 1e-6)).collect();
    // Lo que no encuentra el escaneo sigue hasta el final del prisma
    if kept.iter().any(|m| mesh_tip(m, origin, n) > far - size * 1e-6) {
        return Err("parte del perfil no queda frente al escaneo: no tiene hasta dónde llegar".into());
    }
    if kept.is_empty() {
        return Err("el perfil empieza dentro del escaneo".into());
    }
    Ok(merge_meshes(&kept))
}

/// `cap`: la normal de la tapa donde arranca (la de `n` salvo con dirección propia).
fn until_scan(prism: &Shape, scan: &Shape, origin: P3, n: P3, cap: P3) -> R<Shape> {
    let reach = prism.bbox().map_err(err)?;
    let far = (0..8)
        .map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { reach.bbox_min[a] } else { reach.bbox_max[a] }))
        .map(|c| dot(sub(c, origin), n))
        .fold(0.0, f64::max);
    let rest = prism.cut(scan).map_err(err)?;
    let size = rest.bbox().map(|m| norm(sub(m.bbox_max, m.bbox_min))).unwrap_or(1.0).max(1.0);
    let starts = |s: &Shape| {
        (0..s.face_count()).any(|i| {
            s.face_info(i).is_ok_and(|f| {
                f.surface == SurfaceKind::Plane && dot(f.normal, cap).abs() > 0.999 && dot(sub(f.point, origin), cap).abs() < size * 1e-6
            })
        })
    };
    let kept: Vec<Shape> = rest.solids().map_err(err)?.into_iter().filter(starts).collect();
    // Lo que no encuentra el escaneo sigue hasta el final del prisma
    let tip = |s: &Shape| s.bbox().map(|m| (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { m.bbox_min[a] } else { m.bbox_max[a] })).map(|c| dot(sub(c, origin), n)).fold(0.0, f64::max));
    if kept.iter().any(|s| tip(s).is_ok_and(|t| t > far - far.abs() * 1e-6 - 1e-6)) {
        return Err("parte del perfil no queda frente al escaneo: no tiene hasta dónde llegar".into());
    }
    match kept.len() {
        0 => Err("el perfil empieza dentro del escaneo".into()),
        1 => Ok(kept.into_iter().next().unwrap()),
        _ => fuse(kept),
    }
}

/// El escaneo cerrado como sólido (los últimos, por la huella de la malla:
/// armarlo tarda ~1 s cada 20 000 triángulos y lo usan varias operaciones).
fn scan_solid(mesh: Option<&ScanBodyMesh>) -> R<Shape> {
    static SOLIDS: std::sync::Mutex<Vec<(u64, Shape)>> = std::sync::Mutex::new(Vec::new());
    let mesh = mesh.ok_or("no hay un escaneo elegido")?;
    if let Some(e) = &mesh.error {
        return Err(format!("no se pudo preparar el escaneo: {e}"));
    }
    if mesh.data.1.is_empty() {
        return Err("no hay un escaneo elegido".into());
    }
    if let Some((_, s)) = SOLIDS.lock().unwrap().iter().find(|(h, _)| *h == mesh.hash) {
        return Ok(s.clone());
    }
    let solid = Shape::from_mesh(&mesh.data.0, &mesh.data.1, 1e-4).map_err(err)?;
    // Una carcasa puede salir en varios pedazos (un compuesto de sólidos)
    let solid_ok = match solid.kind() {
        cad_occt::ShapeKind::Solid => true,
        cad_occt::ShapeKind::Compound => solid.solids().is_ok_and(|v| !v.is_empty()),
        _ => false,
    };
    if !solid_ok {
        return Err("el escaneo no cerró como sólido".into());
    }
    let mut cache = SOLIDS.lock().unwrap();
    cache.insert(0, (mesh.hash, solid.clone()));
    cache.truncate(4);
    Ok(solid)
}

const NOTHING_CUT: &str = "no toca ninguna pieza: prueba invertir el sentido";

struct Ctx<'a> {
    doc: &'a Document,
    ev: Evaluation,
    /// Referencias no encontradas y avisos de la operación en curso.
    missing: RefCell<Vec<MissingRef>>,
    warnings: RefCell<Vec<String>>,
    /// Alcance de la operación en curso (vacío = las piezas que toca).
    scope: Vec<PartId>,
    /// La operación en curso conserva su herramienta al restar
    keep_tool: bool,
    /// Holgura de la herramienta al restar (mm)
    tool_offset: f64,
    /// Piezas que la operación en curso eligió sola.
    auto_scope: Vec<PartId>,
    /// Flechas de la operación en curso (las de la última herramienta calculada).
    handles: RefCell<Vec<Handle>>,
    /// Distancia entre centros del engrane que se engranó en la operación en curso.
    mesh_distance: std::cell::Cell<f64>,
    /// Medidas que muestra el diálogo (relieve: en el plano y sobre la piel).
    measures: RefCell<HashMap<FeatureId, String>>,
    /// Sketches resueltos (sale de la caché y vuelve al terminar).
    sketch_memo: RefCell<SketchMemo>,
}

pub fn evaluate(doc: &Document) -> Evaluation {
    evaluate_with(doc, &mut EvalCache::default())
}

/// Como `evaluate`, reutilizando lo que la caché ya tiene calculado.
pub fn evaluate_with(doc: &Document, cache: &mut EvalCache) -> Evaluation {
    // Las cotas que dan su medida a un parámetro, antes que las fórmulas (lo crean o lo reemplazan)
    let published = published_dimensions(doc);
    let with_dims;
    let doc = if published.is_empty() {
        doc
    } else {
        let mut d = doc.without_versions();
        for p in published {
            match d.parameters.iter_mut().find(|q| q.name == p.name) {
                Some(q) => q.expr = p.expr,
                None => d.parameters.push(p),
            }
        }
        with_dims = d;
        &with_dims
    };
    // Primero las fórmulas: el árbol se calcula con los números que dan
    let res = doc.resolve();
    let doc = &res.document;
    let mut ctx = Ctx {
        doc,
        ev: Evaluation { parameters: res.parameters, bindings: res.bindings, ..Default::default() },
        missing: RefCell::default(),
        warnings: RefCell::default(),
        scope: Vec::new(),
        keep_tool: false,
        tool_offset: 0.0,
        auto_scope: Vec::new(),
        handles: RefCell::default(),
        mesh_distance: Default::default(),
        measures: RefCell::default(),
        sketch_memo: RefCell::new(std::mem::take(&mut cache.sketches)),
    };
    let limit = doc.rollback.unwrap_or(usize::MAX);
    cache.epoch = cache.clock + 1;
    // Las holguras de la impresora cambian la geometría de varias operaciones: entran en la clave
    let mut key = fabrication_key(doc);
    for (i, f) in doc.features.iter().enumerate() {
        key = fingerprint(key, f, i >= limit);
        if let Some(e) = cache.get(key) {
            ctx.ev.body = e.body.clone();
            ctx.ev.face_tags = e.face_tags.clone();
            ctx.ev.parts = e.parts.clone();
            if let Some(s) = &e.sketch {
                ctx.ev.sketches.insert(f.id, s.clone());
            }
            if let Some(s) = &e.sketch3d {
                ctx.ev.sketches3d.insert(f.id, s.clone());
            }
            if let Some(r) = &e.reference {
                ctx.ev.references.insert(f.id, r.clone());
            }
            if let Some(k) = &e.ref_kind {
                ctx.ev.ref_kinds.insert(f.id, k.clone());
            }
            if let Some(c) = &e.curve {
                ctx.ev.curves.insert(f.id, c.clone());
            }
            if let Some(t) = &e.tool {
                ctx.ev.tools.insert(f.id, t.clone());
            }
            ctx.ev.threads.extend(e.threads.iter().cloned());
            ctx.ev.gears.extend(e.gears.iter().cloned());
            ctx.ev.bends.extend(e.bends.iter().cloned());
            ctx.ev.replaced.extend(e.replaced.iter().cloned());
            if let Some(x) = &e.flat {
                ctx.ev.flats.insert(f.id, x.clone());
            }
            ctx.ev.status.push(FeatureStatus { id: f.id, state: e.state.clone(), ms: e.ms, auto_scope: e.auto_scope.clone(), handles: e.handles.clone(), note: e.note.clone() });
            continue;
        }
        if cache.cancel.is_some_and(|(now, mine)| now.load(std::sync::atomic::Ordering::Relaxed) != mine) {
            ctx.ev.cancelled = true;
            break;
        }
        let start = std::time::Instant::now();
        ctx.auto_scope.clear();
        ctx.handles.take();
        let state = if i >= limit {
            FeatureState::RolledBack
        } else if f.suppressed {
            FeatureState::Suppressed
        } else {
            ctx.ev.recomputed += 1;
            ctx.scope = f.scope.clone();
            ctx.keep_tool = f.keep_tool;
            ctx.tool_offset = f.tool_offset;
            let result = ctx.feature(f);
            let missing = ctx.missing.take();
            let warnings = ctx.warnings.take();
            match result {
                Ok(()) if missing.is_empty() && warnings.is_empty() => FeatureState::Ok,
                Ok(()) => FeatureState::Warning { message: warnings.join("; "), missing },
                Err(message) => FeatureState::Error { message, missing },
            }
        };
        // En centésimas: el JSON queda corto y se vuelve a leer exacto
        let ms = (start.elapsed().as_secs_f64() * 100_000.0).round() / 100.0;
        let note = ctx.measures.borrow_mut().remove(&f.id);
        cache.put(
            key,
            CacheEntry {
                body: ctx.ev.body.clone(),
                face_tags: ctx.ev.face_tags.clone(),
                parts: ctx.ev.parts.clone(),
                state: state.clone(),
                ms,
                sketch: ctx.ev.sketches.get(&f.id).cloned(),
                sketch3d: ctx.ev.sketches3d.get(&f.id).cloned(),
                reference: ctx.ev.references.get(&f.id).cloned(),
                ref_kind: ctx.ev.ref_kinds.get(&f.id).cloned(),
                note: note.clone(),
                curve: ctx.ev.curves.get(&f.id).cloned(),
                tool: ctx.ev.tools.get(&f.id).cloned(),
                threads: ctx.ev.threads.iter().filter(|t| t.feature == f.id).cloned().collect(),
                gears: ctx.ev.gears.iter().filter(|g| g.feature == f.id).cloned().collect(),
                bends: ctx.ev.bends.iter().filter(|b| b.feature == f.id).cloned().collect(),
                replaced: ctx.ev.replaced.iter().filter(|r| r.feature == f.id).cloned().collect(),
                flat: ctx.ev.flats.get(&f.id).cloned(),
                auto_scope: ctx.auto_scope.clone(),
                handles: ctx.handles.borrow().clone(),
                used: 0,
            },
        );
        ctx.ev.status.push(FeatureStatus { id: f.id, state, ms, auto_scope: std::mem::take(&mut ctx.auto_scope), handles: ctx.handles.take(), note });
    }
    cache.sketches = ctx.sketch_memo.take();
    ctx.ev
}

impl Ctx<'_> {
    fn body(&self) -> R<&Shape> {
        self.ev.body.as_ref().ok_or_else(|| "todavía no hay un sólido".to_string())
    }

    /// Rehace el cuerpo (todas las piezas juntas) y sus orígenes de caras.
    fn sync(&mut self) {
        let parts = &self.ev.parts;
        match parts.len() {
            0 => {
                self.ev.body = None;
                self.ev.face_tags.clear();
            }
            1 => {
                self.ev.body = Some(parts[0].shape.clone());
                self.ev.face_tags = parts[0].tags.clone();
            }
            _ => {
                let shapes: Vec<Shape> = parts.iter().map(|p| p.shape.clone()).collect();
                self.ev.body = Shape::compound(&shapes).ok();
                self.ev.face_tags = parts.iter().flat_map(|p| p.tags.iter().cloned()).collect();
            }
        }
    }

    /// Próximo índice libre de pieza para la operación (cuenta también las que ya reemplazó)
    fn next_part_index(&self, feature: FeatureId) -> u32 {
        let ids = self.ev.parts.iter().map(|p| p.id).chain(self.ev.replaced.iter().flat_map(|r| r.from.iter().chain(&r.into).copied()));
        ids.filter(|p| p.feature == feature).map(|p| p.index + 1).max().unwrap_or(0)
    }

    fn new_part(&mut self, feature: FeatureId, tool: Tagged) {
        let index = self.next_part_index(feature);
        self.ev.parts.push(Part { id: PartId { feature, index }, shape: tool.shape, tags: tool.tags, mesh: None });
    }

    fn new_mesh_part(&mut self, feature: FeatureId, tool: Tagged, mesh: Option<crate::mesh_bool::MeshData>) {
        let index = self.next_part_index(feature);
        self.ev.parts.push(Part { id: PartId { feature, index }, shape: tool.shape, tags: tool.tags, mesh });
    }

    /// Piezas que la forma toca (se cruzan o se apoyan).
    fn touching(&self, tool: &Shape) -> Vec<usize> {
        let Ok((tmin, tmax)) = tool.bounds() else { return vec![] };
        let tol = self.diag().max(norm(sub(tmax, tmin))) * 1e-7;
        // Las superficies solo cambian si se eligen en el alcance
        self.ev
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.is_surface() && !self.ev.context.contains(&p.id))
            .filter(|(_, p)| {
                let Ok((pmin, pmax)) = p.shape.bounds() else { return false };
                let apart = (0..3).any(|k| pmin[k] > tmax[k] + tol || tmin[k] > pmax[k] + tol);
                // Pieza de malla: la distancia exacta a 100 000+ caras tarda; alcanza
                // con que las cajas se crucen (si no la toca, la booleana no la cambia)
                !apart && (p.mesh.is_some() || p.shape.min_distance(tool).is_some_and(|(d, _, _)| d <= tol))
            })
            .map(|(i, _)| i)
            .collect()
    }

    /// Por cada punto, la pieza más cercana entre las que toca la herramienta.
    fn nearest_parts(&self, tool: &Shape, points: &[P3]) -> Vec<PartId> {
        let touched = self.touching(tool);
        let mut out = Vec::new();
        for &p in points {
            let Ok(v) = Shape::vertex(p) else { continue };
            let best = touched
                .iter()
                .filter_map(|&i| self.ev.parts[i].shape.min_distance(&v).map(|(d, _, _)| (d, i)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, i)) = best
                && !out.contains(&self.ev.parts[i].id)
            {
                out.push(self.ev.parts[i].id);
            }
        }
        out
    }

    /// Reemplaza la pieza `i` por el resultado de una operación sobre ella:
    /// los orígenes pasan por la historia y `extra` nombra lo generado
    /// después. Si no queda nada, la pieza se va.
    fn replace_part(&mut self, i: usize, new: Shape, h: &History, extra: impl Fn(usize) -> Option<FaceTag>) {
        let n = new.face_count();
        if n == 0 {
            self.ev.parts.remove(i);
            return;
        }
        let (mut tags, used) = propagate(&[&self.ev.parts[i].tags], h, n);
        for (k, images) in h.images.iter().enumerate().skip(used) {
            if let Some(t) = extra(k - used) {
                for &f in images {
                    if let Some(slot) = tags.get_mut(f)
                        && !slot.contains(&t)
                    {
                        slot.push(t.clone());
                    }
                }
            }
        }
        let p = &mut self.ev.parts[i];
        p.shape = new;
        p.mesh = None;
        p.tags = tags;
    }

    /// Posiciones en `parts` de las piezas pedidas; las que no están se anotan
    /// como referencias perdidas del campo `field` (falla si no queda ninguna).
    fn find_parts(&self, field: &str, ids: &[PartId]) -> R<Vec<usize>> {
        let mut out = Vec::new();
        let mut found = 0;
        for (k, id) in ids.iter().enumerate() {
            // Una pieza reemplazada (partida o unida) vale por las que salieron de ella
            let now = self.current_parts(*id);
            if now.is_empty() {
                self.miss(field, k);
                continue;
            }
            found += 1;
            for i in now {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        }
        if out.is_empty() && !ids.is_empty() {
            return Err("no se encontró ninguna de las piezas elegidas".into());
        }
        if found < ids.len() {
            self.warn(format!("faltan {} de {} piezas", ids.len() - found, ids.len()));
        }
        Ok(out)
    }

    /// Piezas sobre las que actúa la operación: las del alcance o las que toca.
    fn targets(&self, tool: &Shape) -> R<Vec<usize>> {
        if self.scope.is_empty() {
            return Ok(self.touching(tool));
        }
        let mut v = self.find_parts("scope", &self.scope)?;
        v.sort_unstable();
        Ok(v)
    }

    fn apply(&mut self, feature: FeatureId, tool: Tagged, op: BodyOp) -> R<()> {
        self.apply_mesh(feature, tool, None, op)
    }

    /// Como [`Self::apply`], con la malla de la herramienta si la tiene (el
    /// escaneo como cuerpo). Donde entra una pieza de malla, o una herramienta
    /// de malla grande, la booleana va por triángulos (`mesh_bool`): con OCCT
    /// tardaba minutos.
    fn apply_mesh(&mut self, feature: FeatureId, tool: Tagged, tool_mesh: Option<crate::mesh_bool::MeshData>, op: BodyOp) -> R<()> {
        // Restando con «conservar»: la herramienta queda además como pieza aparte
        let kept = (self.keep_tool && op == BodyOp::Cut && !is_surface(&tool.shape)).then(|| (tool.clone(), tool_mesh.clone()));
        // Con holgura, corta una herramienta más grande (la que se conserva es la original)
        let (cutter, cutter_mesh) = if op == BodyOp::Cut && self.tool_offset != 0.0 && tool_mesh.is_none() && !is_surface(&tool.shape) {
            let shape = solid_offset(&tool.shape, self.tool_offset)?;
            let tags = vec![Vec::new(); shape.face_count()];
            (Tagged { shape, tags }, None)
        } else {
            (tool, tool_mesh)
        };
        self.apply_mesh_inner(feature, cutter, cutter_mesh, op)?;
        if let Some((t, m)) = kept {
            self.new_mesh_part(feature, t, m);
            self.sync();
        }
        Ok(())
    }

    fn apply_mesh_inner(&mut self, feature: FeatureId, tool: Tagged, tool_mesh: Option<crate::mesh_bool::MeshData>, op: BodyOp) -> R<()> {
        if self.ev.parts.is_empty() && matches!(op, BodyOp::Cut | BodyOp::Intersect) {
            return Err("no hay sólido que cortar".into());
        }
        // Una superficie no se une ni resta: queda como pieza aparte
        let op = if is_surface(&tool.shape) { BodyOp::New } else { op };
        if op == BodyOp::New {
            self.new_mesh_part(feature, tool, tool_mesh);
            self.sync();
            return Ok(());
        }
        let big_tool = tool_mesh.as_ref().is_some_and(|m| m.1.len() > crate::mesh_bool::MESH_BOOLEAN_FACES);
        let targets = match op {
            BodyOp::Join | BodyOp::Cut => self.targets(&tool.shape)?,
            _ => {
                let mut t = self.targets(&tool.shape)?;
                t.sort_unstable();
                t
            }
        };
        if !targets.is_empty() && (big_tool || targets.iter().any(|&i| self.is_mesh_part(i))) {
            return self.apply_by_mesh(feature, tool, tool_mesh, op, targets);
        }
        match op {
            BodyOp::New => self.new_part(feature, tool),
            BodyOp::Join => {
                let touched = self.targets(&tool.shape)?;
                if touched.is_empty() {
                    self.new_part(feature, tool);
                } else {
                    // Las piezas que toca y la herramienta, en una: la primera
                    let mut inputs: Vec<&Tagged> = Vec::new();
                    let parts: Vec<Tagged> =
                        touched.iter().map(|&i| Tagged { shape: self.ev.parts[i].shape.clone(), tags: self.ev.parts[i].tags.clone() }).collect();
                    inputs.extend(parts.iter());
                    inputs.push(&tool);
                    let shapes: Vec<Shape> = inputs.iter().map(|t| t.shape.clone()).collect();
                    let (new, h) = with_history(|| Shape::fuse_all(&shapes)).map_err(err)?;
                    let tag_lists: Vec<&[Vec<FaceTag>]> = inputs.iter().map(|t| t.tags.as_slice()).collect();
                    let tags = propagate(&tag_lists, &h, new.face_count()).0;
                    if touched.len() == 1 {
                        let p = &mut self.ev.parts[touched[0]];
                        p.shape = new;
                        p.mesh = None;
                        p.tags = tags;
                    } else {
                        // Une varias piezas: salen y queda una nueva
                        self.replace_parts(feature, touched, vec![Tagged { shape: new, tags }]);
                    }
                }
            }
            BodyOp::Cut => {
                let targets = self.targets(&tool.shape)?;
                if targets.is_empty() {
                    self.warn(NOTHING_CUT.into());
                }
                for i in targets.into_iter().rev() {
                    let part = self.ev.parts[i].shape.clone();
                    let solids_before = part.solids().map(|v| v.len()).unwrap_or(1);
                    let (new, h) = with_history(|| part.cut(&tool.shape)).map_err(err)?;
                    let n = new.face_count();
                    if n == 0 {
                        self.ev.parts.remove(i);
                        continue;
                    }
                    let tags = propagate(&[&self.ev.parts[i].tags, &tool.tags], &h, n).0;
                    let p = &mut self.ev.parts[i];
                    p.shape = new;
                    p.mesh = None;
                    p.tags = tags;
                    self.split_loose(feature, i, solids_before)?;
                }
            }
            BodyOp::Intersect => {
                // Automático: lo que la herramienta no toca desaparece; con
                // alcance, solo cambian las piezas elegidas
                let explicit = !self.scope.is_empty();
                let touched = self.targets(&tool.shape)?;
                for i in (0..self.ev.parts.len()).rev() {
                    if !touched.contains(&i) {
                        if !explicit {
                            self.ev.parts.remove(i);
                        }
                        continue;
                    }
                    let part = self.ev.parts[i].shape.clone();
                    let solids_before = part.solids().map(|v| v.len()).unwrap_or(1);
                    let (new, h) = with_history(|| part.intersect(&tool.shape)).map_err(err)?;
                    let n = new.face_count();
                    if n == 0 {
                        self.ev.parts.remove(i);
                        continue;
                    }
                    let tags = propagate(&[&self.ev.parts[i].tags, &tool.tags], &h, n).0;
                    let p = &mut self.ev.parts[i];
                    p.shape = new;
                    p.mesh = None;
                    p.tags = tags;
                    self.split_loose(feature, i, solids_before)?;
                }
            }
        }
        self.sync();
        Ok(())
    }

    /// Pieza de malla: guarda sus triángulos, o es tan grande en caras (una malla
    /// pasada a OCCT por otra operación) que OCCT no conviene para booleanas.
    fn is_mesh_part(&self, i: usize) -> bool {
        let p = &self.ev.parts[i];
        !p.is_surface() && (p.mesh.is_some() || p.shape.face_count() > crate::mesh_bool::MESH_BOOLEAN_FACES)
    }

    /// Los triángulos de la pieza `i`: los suyos o su forma teselada.
    fn part_mesh(&self, i: usize) -> R<crate::mesh_bool::MeshData> {
        let p = &self.ev.parts[i];
        match &p.mesh {
            Some(m) => Ok(m.clone()),
            None => crate::mesh_bool::shape_mesh(&p.shape),
        }
    }

    /// Booleana por triángulos (`mesh_bool`) sobre las piezas `targets`: cada
    /// resultado es una pieza de malla. Mismas reglas de piezas que por OCCT:
    /// lo que un corte separa sale en piezas nuevas, una unión de varias deja
    /// una, y la intersección sin alcance quita las piezas que no toca.
    fn apply_by_mesh(&mut self, feature: FeatureId, tool: Tagged, tool_mesh: Option<crate::mesh_bool::MeshData>, op: BodyOp, targets: Vec<usize>) -> R<()> {
        use crate::mesh_bool::{MeshOp, boolean, shape_mesh, to_shape};
        let tool_mesh = match tool_mesh {
            Some(m) => m,
            None => shape_mesh(&tool.shape)?,
        };
        // Todas las caras de una pieza de malla tienen el origen de su primera cara
        // (la piel del escaneo, o lo que era la pieza)
        let fallback = tool.tags.first().cloned().unwrap_or_else(|| vec![tag(feature, "malla")]);
        let as_part = |m: crate::mesh_bool::MeshData, origin: &Vec<FaceTag>| -> R<(Tagged, Option<crate::mesh_bool::MeshData>)> {
            let shape = to_shape(&m)?;
            let tags = vec![origin.clone(); shape.face_count()];
            Ok((Tagged { shape, tags }, Some(m)))
        };
        match op {
            BodyOp::Join => {
                let first = self.part_mesh(targets[0])?;
                let mut others: Vec<crate::mesh_bool::MeshData> = targets[1..].iter().map(|&i| self.part_mesh(i)).collect::<R<_>>()?;
                others.push(tool_mesh);
                let origin = self.ev.parts[targets[0]].tags.first().cloned().unwrap_or(fallback);
                let pieces = boolean(&first, &others, MeshOp::Union)?;
                let new: Vec<_> = pieces.into_iter().map(|m| as_part(m, &origin)).collect::<R<_>>()?;
                if targets.len() == 1 && new.len() == 1 {
                    let (t, m) = new.into_iter().next().unwrap();
                    let p = &mut self.ev.parts[targets[0]];
                    p.shape = t.shape;
                    p.tags = t.tags;
                    p.mesh = m;
                } else {
                    self.replace_parts_mesh(feature, targets, new);
                }
            }
            BodyOp::Cut | BodyOp::Intersect => {
                let mesh_op = if op == BodyOp::Cut { MeshOp::Difference } else { MeshOp::Intersection };
                // Por id: borrar piezas corre los índices
                let ids: Vec<PartId> = targets.iter().map(|&i| self.ev.parts[i].id).collect();
                if op == BodyOp::Intersect && self.scope.is_empty() {
                    // Automático: lo que la herramienta no toca desaparece
                    for i in (0..self.ev.parts.len()).rev() {
                        if !targets.contains(&i) && !self.ev.parts[i].is_surface() {
                            self.ev.parts.remove(i);
                        }
                    }
                }
                for id in ids.into_iter().rev() {
                    let Some(i) = self.ev.parts.iter().position(|p| p.id == id) else { continue };
                    let part = self.part_mesh(i)?;
                    let origin = self.ev.parts[i].tags.first().cloned().unwrap_or_else(|| fallback.clone());
                    let pieces = boolean(&part, std::slice::from_ref(&tool_mesh), mesh_op)?;
                    if pieces.is_empty() {
                        self.ev.parts.remove(i);
                        continue;
                    }
                    let new: Vec<_> = pieces.into_iter().map(|m| as_part(m, &origin)).collect::<R<_>>()?;
                    if new.len() == 1 {
                        let (t, m) = new.into_iter().next().unwrap();
                        let p = &mut self.ev.parts[i];
                        p.shape = t.shape;
                        p.tags = t.tags;
                        p.mesh = m;
                    } else {
                        self.replace_parts_mesh(feature, vec![i], new);
                    }
                }
            }
            BodyOp::New => unreachable!("las piezas nuevas no pasan por aquí"),
        }
        self.sync();
        Ok(())
    }

    /// Índices de las piezas que hoy son `id`: ella misma o, si la reemplazó
    /// una operación, las que salieron (siguiendo la cadena).
    fn current_parts(&self, id: PartId) -> Vec<usize> {
        if let Some(i) = self.ev.parts.iter().position(|p| p.id == id) {
            return vec![i];
        }
        let mut out = Vec::new();
        for r in self.ev.replaced.iter().filter(|r| r.from.contains(&id)) {
            for &n in &r.into {
                for i in self.current_parts(n) {
                    if !out.contains(&i) {
                        out.push(i);
                    }
                }
            }
        }
        out
    }

    /// Saca las piezas `old` y agrega `new` al final como piezas nuevas de la
    /// operación; queda anotado qué reemplazó a qué.
    fn replace_parts(&mut self, feature: FeatureId, old: Vec<usize>, new: Vec<Tagged>) {
        self.replace_parts_mesh(feature, old, new.into_iter().map(|t| (t, None)).collect());
    }

    /// Como [`Self::replace_parts`], con la malla de cada pieza nueva (piezas de malla).
    fn replace_parts_mesh(&mut self, feature: FeatureId, mut old: Vec<usize>, new: Vec<(Tagged, Option<crate::mesh_bool::MeshData>)>) {
        old.sort_unstable();
        old.dedup();
        let from: Vec<PartId> = old.iter().map(|&i| self.ev.parts[i].id).collect();
        for &i in old.iter().rev() {
            self.ev.parts.remove(i);
        }
        let mut into = Vec::new();
        for (t, mesh) in new {
            let id = PartId { feature, index: self.next_part_index(feature) };
            self.ev.parts.push(Part { id, shape: t.shape, tags: t.tags, mesh });
            into.push(id);
        }
        self.ev.replaced.push(Replaced { feature, from, into });
    }

    /// Si la pieza `i` quedó en más sólidos sueltos que antes (un corte la
    /// partió), sale de las piezas y cada pedazo pasa a ser una pieza nueva al
    /// final (del más grande al más chico).
    fn split_loose(&mut self, feature: FeatureId, i: usize, solids_before: usize) -> R<()> {
        let whole = self.ev.parts[i].shape.clone();
        if is_surface(&whole) {
            return Ok(());
        }
        let solids = whole.solids().map_err(err)?;
        if solids.len() < 2 || solids.len() <= solids_before {
            return Ok(());
        }
        let tags_of = |s: &Shape| -> R<Vec<Vec<FaceTag>>> {
            let idx = whole.face_indices_of(s).map_err(err)?;
            Ok(idx.iter().map(|k| k.and_then(|k| self.ev.parts[i].tags.get(k).cloned()).unwrap_or_default()).collect())
        };
        let mut pieces: Vec<(f64, Tagged)> = solids
            .iter()
            .map(|s| Ok((s.mass().map(|m| m.volume).unwrap_or(0.0), Tagged { tags: tags_of(s)?, shape: s.clone() })))
            .collect::<R<_>>()?;
        pieces.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Astillas del corte (un grabado sobre un escaneo dejaba cuatro de
        // 0,0004 mm³ como piezas aparte): fuera las de menos de una millonésima
        // de la mayor
        let largest = pieces[0].0.abs();
        pieces.retain(|(v, _)| v.abs() >= largest * 1e-6);
        if pieces.len() <= solids_before {
            // Quedó lo que había: la pieza sigue siendo la misma, sin las astillas
            if pieces.len() == 1 {
                let (_, t) = pieces.pop().unwrap();
                let p = &mut self.ev.parts[i];
                p.shape = t.shape;
                p.mesh = None;
                p.tags = t.tags;
            }
            return Ok(());
        }
        self.replace_parts(feature, vec![i], pieces.into_iter().map(|(_, t)| t).collect());
        Ok(())
    }

    /// Reparte índices del cuerpo (caras o aristas) por pieza: (pieza, índices locales).
    fn by_part(&self, global: &[usize], edges: bool) -> Vec<(usize, Vec<usize>)> {
        let ranges = self.ev.part_ranges();
        let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
        for &g in global {
            let Some((pi, r)) = ranges.iter().enumerate().map(|(i, (_, f, e))| (i, if edges { e } else { f })).find(|(_, r)| r.contains(&g))
            else {
                continue;
            };
            let local = g - r.start;
            match out.iter_mut().find(|(p, _)| *p == pi) {
                Some((_, v)) => {
                    if !v.contains(&local) {
                        v.push(local)
                    }
                }
                None => out.push((pi, vec![local])),
            }
        }
        out
    }

    /// Aplica `op` a cada pieza con sus índices locales (de atrás para
    /// adelante: una pieza que se vacía se puede ir sin correr las demás);
    /// `extra(k)` nombra lo generado por el k-ésimo índice de todos.
    fn per_part(
        &mut self,
        groups: Vec<(usize, Vec<usize>)>,
        op: impl Fn(&Shape, &[usize]) -> cad_occt::Result<Shape>,
        extra: impl Fn(usize) -> Option<FaceTag>,
    ) -> R<()> {
        let offsets: Vec<usize> = groups.iter().scan(0, |acc, (_, v)| {
            let o = *acc;
            *acc += v.len();
            Some(o)
        }).collect();
        let mut work: Vec<(usize, Vec<usize>, usize)> = groups.into_iter().zip(offsets).map(|((p, v), o)| (p, v, o)).collect();
        work.sort_by(|a, b| b.0.cmp(&a.0));
        for (pi, local, offset) in work {
            let part = self.ev.parts[pi].shape.clone();
            let (new, h) = with_history(|| op(&part, &local)).map_err(err)?;
            self.replace_part(pi, new, &h, |k| extra(k + offset));
        }
        self.sync();
        Ok(())
    }

    /// Booleana entre piezas ya hechas.
    fn boolean(&mut self, feature: FeatureId, op: PartBoolean, targets: &[PartId], tools: &[PartId], keep_tools: bool) -> R<()> {
        if targets.is_empty() {
            return Err("elegir las piezas".into());
        }
        let t = self.find_parts("targets", targets)?;
        let tl = self.find_parts("tools", tools)?;
        let tagged = |i: usize| Tagged { shape: self.ev.parts[i].shape.clone(), tags: self.ev.parts[i].tags.clone() };
        let mut remove: Vec<usize> = Vec::new();
        match op {
            PartBoolean::Union => {
                // Todas en la primera
                let all: Vec<usize> = t.iter().chain(tl.iter()).copied().fold(Vec::new(), |mut v, i| {
                    if !v.contains(&i) {
                        v.push(i);
                    }
                    v
                });
                if all.len() < 2 {
                    return Err("hacen falta al menos dos piezas para unir".into());
                }
                let fused = fuse_tagged(all.iter().map(|&i| tagged(i)).collect())?;
                // Las unidas salen y queda una nueva
                self.replace_parts(feature, all, vec![fused]);
                self.sync();
                return Ok(());
            }
            PartBoolean::Subtract => {
                let tl: Vec<usize> = tl.into_iter().filter(|i| !t.contains(i)).collect();
                if tl.is_empty() {
                    return Err("elegir las piezas que restan".into());
                }
                let tool = fuse_tagged(tl.iter().map(|&i| tagged(i)).collect())?;
                // Las que quedan partidas se separan al final (por id: los índices cambian al sacar)
                let mut split: Vec<(PartId, usize)> = Vec::new();
                for &i in &t {
                    let part = self.ev.parts[i].shape.clone();
                    let before = part.solids().map(|v| v.len()).unwrap_or(1);
                    let (new, h) = with_history(|| part.cut(&tool.shape)).map_err(err)?;
                    let n = new.face_count();
                    if n == 0 {
                        remove.push(i);
                        continue;
                    }
                    let tags = propagate(&[&self.ev.parts[i].tags, &tool.tags], &h, n).0;
                    let p = &mut self.ev.parts[i];
                    p.shape = new;
                    p.mesh = None;
                    p.tags = tags;
                    split.push((p.id, before));
                }
                if !keep_tools {
                    remove.extend(tl);
                }
                remove.sort_unstable();
                remove.dedup();
                for i in remove.drain(..).rev() {
                    self.ev.parts.remove(i);
                }
                for (id, before) in split {
                    if let Some(i) = self.ev.parts.iter().position(|p| p.id == id) {
                        self.split_loose(feature, i, before)?;
                    }
                }
            }
            PartBoolean::Intersect => {
                // Lo común a todas, en la primera
                let all: Vec<usize> = t.iter().chain(tl.iter()).copied().fold(Vec::new(), |mut v, i| {
                    if !v.contains(&i) {
                        v.push(i);
                    }
                    v
                });
                if all.len() < 2 {
                    return Err("hacen falta al menos dos piezas para intersecar".into());
                }
                let mut acc = tagged(all[0]);
                for &i in &all[1..] {
                    let other = tagged(i);
                    let (new, h) = with_history(|| acc.shape.intersect(&other.shape)).map_err(err)?;
                    let tags = propagate(&[&acc.tags, &other.tags], &h, new.face_count()).0;
                    acc = Tagged { shape: new, tags };
                }
                if acc.shape.face_count() == 0 {
                    remove.extend(&all);
                } else {
                    // Las intersecadas salen y queda una nueva con lo común
                    self.replace_parts(feature, all, vec![acc]);
                    self.sync();
                    return Ok(());
                }
            }
        }
        remove.sort_unstable();
        remove.dedup();
        for i in remove.into_iter().rev() {
            self.ev.parts.remove(i);
        }
        self.sync();
        Ok(())
    }

    /// Todas las piezas, cada una con su lista vacía.
    fn all_parts(&self) -> Vec<(usize, Vec<usize>)> {
        (0..self.ev.parts.len()).map(|i| (i, vec![])).collect()
    }

    fn diag(&self) -> f64 {
        self.ev.diag()
    }

    /// La flecha de la operación en curso (reemplaza las que hubiera).
    fn set_handle(&self, h: Handle) {
        *self.handles.borrow_mut() = vec![h];
    }

    /// Arco de un giro de `angle` grados alrededor de `axis`, a la altura de
    /// `near` (lo que gira): centro sobre el eje, arranca hacia `near`.
    fn arc_handle(&self, axis: Axis, near: P3, angle: f64, kind: HandleKind) -> Option<Handle> {
        let a = normalize(axis.dir);
        let rel = sub(near, axis.origin);
        let center = add(axis.origin, scale(a, dot(rel, a)));
        let radial = sub(near, center);
        let min = self.diag().max(1.0) * 0.15;
        let (start, radius) = if norm(radial) > min * 0.5 {
            (normalize(radial), norm(radial))
        } else {
            // Lo que gira está sobre el eje: cualquier perpendicular
            let t = if a[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
            (normalize(cross(a, t)), min)
        };
        (radius.is_finite() && radius > 1e-9).then(|| Handle::arc(center, a, start, radius, angle, kind))
    }

    /// Anota una referencia no encontrada (una sola vez: la extrusión puede
    /// calcularse dos veces para darse vuelta).
    fn miss(&self, field: &str, index: usize) {
        let m = MissingRef { field: field.to_string(), index };
        let mut v = self.missing.borrow_mut();
        if !v.contains(&m) {
            v.push(m);
        }
    }

    /// Una referencia sola: si no está, la operación falla.
    fn face(&self, field: &str, r: &FaceRef) -> R<usize> {
        self.body()?;
        self.ev.resolve_face(r).inspect_err(|_| self.miss(field, 0))
    }

    fn edge(&self, field: &str, r: &EdgeRef) -> R<usize> {
        self.body()?;
        self.ev.resolve_edge(r).inspect_err(|_| self.miss(field, 0))
    }

    /// Una lista de referencias: se sigue con las que están (la operación
    /// queda con advertencia); si no está ninguna, falla.
    fn all<T>(&self, field: &str, noun: &str, refs: &[T], resolve: impl Fn(&T) -> R<usize>) -> R<Vec<usize>> {
        self.body()?;
        let mut found = Vec::new();
        let mut lost = 0;
        for (i, r) in refs.iter().enumerate() {
            match resolve(r) {
                Ok(x) => found.push(x),
                Err(_) => {
                    self.miss(field, i);
                    lost += 1;
                }
            }
        }
        if lost > 0 {
            if found.is_empty() {
                return Err(format!("no se encontró ninguna de las {noun} elegidas"));
            }
            self.warn(format!("faltan {lost} de {} {noun}", refs.len()));
        }
        Ok(found)
    }

    fn warn(&self, message: String) {
        let mut v = self.warnings.borrow_mut();
        if !v.contains(&message) {
            v.push(message);
        }
    }

    fn faces(&self, field: &str, refs: &[FaceRef]) -> R<Vec<usize>> {
        self.all(field, "caras", refs, |r| self.ev.resolve_face(r))
    }

    fn edges(&self, field: &str, refs: &[EdgeRef]) -> R<Vec<usize>> {
        self.all(field, "aristas", refs, |r| self.ev.resolve_edge(r))
    }

    fn plane(&self, field: &str, spec: &PlaneSpec) -> R<Plane> {
        Ok(match spec {
            PlaneSpec::Xy => Plane::XY,
            PlaneSpec::Xz => Plane::XZ,
            PlaneSpec::Yz => Plane::YZ,
            PlaneSpec::Custom { plane } => *plane,
            PlaneSpec::Reference { feature } => match self.ev.references.get(feature) {
                Some(RefGeom::Plane { plane }) => *plane,
                _ => {
                    self.miss(field, 0);
                    return Err("el plano de referencia no está calculado".into());
                }
            },
            PlaneSpec::Frame { feature, normal } => match self.ev.references.get(feature).and_then(|g| g.frame_plane(*normal)) {
                Some(plane) => plane,
                None => {
                    self.miss(field, 0);
                    return Err("el sistema de coordenadas no está calculado".into());
                }
            },
            PlaneSpec::Face { face } => {
                let i = self.face(field, face)?;
                let info = self.body()?.face_info(i).map_err(err)?;
                if info.surface != cad_occt::SurfaceKind::Plane {
                    return Err("la cara elegida no es plana".into());
                }
                // Origen = proyección del origen del mundo: estable si la cara
                // se desplaza a lo largo de su normal.
                let n = normalize(info.normal);
                Plane::from_normal(scale(n, dot(info.point, n)), n)
            }
        })
    }

    fn axis(&self, field: &str, spec: &AxisSpec) -> R<Axis> {
        Ok(match spec {
            AxisSpec::X => Axis { origin: [0.0; 3], dir: [1.0, 0.0, 0.0] },
            AxisSpec::Y => Axis { origin: [0.0; 3], dir: [0.0, 1.0, 0.0] },
            AxisSpec::Z => Axis { origin: [0.0; 3], dir: [0.0, 0.0, 1.0] },
            AxisSpec::Custom { origin, direction } => Axis { origin: *origin, dir: *direction },
            AxisSpec::Frame { feature, axis } => match self.ev.references.get(feature).and_then(|g| g.frame_axis(*axis)) {
                Some(a) => a,
                None => {
                    self.miss(field, 0);
                    return Err("el sistema de coordenadas no está calculado".into());
                }
            },
            AxisSpec::Reference { feature } => match self.ev.references.get(feature) {
                Some(RefGeom::Axis { origin, dir }) => Axis { origin: *origin, dir: *dir },
                _ => {
                    self.miss(field, 0);
                    return Err("el eje de referencia no está calculado".into());
                }
            },
            AxisSpec::SketchLine { sketch, line } => {
                let s = self.ev.sketches.get(sketch).ok_or("el sketch del eje no está calculado")?;
                let Geometry::Line { start, end } = s.sketch.entity(*line).map_err(err)?.geometry else {
                    return Err("el eje debe ser una línea".into());
                };
                let a = s.plane.to_world(s.sketch.point(start).map_err(err)?);
                let b = s.plane.to_world(s.sketch.point(end).map_err(err)?);
                Axis { origin: a, dir: normalize(sub(b, a)) }
            }
            AxisSpec::Edge { edge } => {
                let i = self.edge(field, edge)?;
                let info = self.body()?.edge_info(i).map_err(err)?;
                match info.circle {
                    Some((center, axis, _)) => Axis { origin: center, dir: axis },
                    None => Axis { origin: info.start, dir: normalize(sub(info.end, info.start)) },
                }
            }
        })
    }

    /// Perforación: cada punto atado a una curva va donde la curva cruza el
    /// plano del sketch (el cruce más cercano a donde estaba).
    fn pierce(&self, plane: &Plane, sketch: &mut Sketch) {
        for i in 0..sketch.constraints.len() {
            let SketchConstraint::Pierce { curve, at, .. } = sketch.constraints[i] else { continue };
            let Some(shape) = self.ev.curves.get(&FeatureId(curve)) else {
                self.miss("sketch", i);
                self.warn("la curva que perfora el sketch no está calculada".into());
                continue;
            };
            let hits = shape.plane_hits(plane.origin, plane.normal).unwrap_or_default();
            let near = plane.to_world(at);
            match hits.iter().min_by(|a, b| norm(sub(**a, near)).total_cmp(&norm(sub(**b, near)))) {
                Some(&h) => {
                    let local = plane.to_local(h);
                    if let SketchConstraint::Pierce { at, .. } = &mut sketch.constraints[i] {
                        *at = [(local[0] * 1e9).round() / 1e9, (local[1] * 1e9).round() / 1e9];
                    }
                }
                None => self.warn("la curva no cruza el plano del sketch".into()),
            }
        }
    }

    /// Sketch 3D: resuelve lo que nombra del modelo, el sketch y sus caminos.
    fn sketch3d(&mut self, id: FeatureId, sketch: &Sketch3d) -> R<()> {
        let mut targets = Targets::default();
        for (i, r) in sketch.model_refs() {
            let field = format!("sketch.constraints.{i}");
            match r {
                ModelRef::Point(spec) => match self.point(&field, spec) {
                    Ok(p) => drop(targets.points.insert(i, p)),
                    Err(e) => self.warn(format!("restricción {}: {e}", i + 1)),
                },
                ModelRef::Plane(spec) => match self.plane(&field, spec) {
                    Ok(p) => drop(targets.planes.insert(i, p)),
                    Err(e) => self.warn(format!("restricción {}: {e}", i + 1)),
                },
            }
        }
        let mut solved = sketch.clone();
        let report = solved.solve(&targets).map_err(err)?;
        if report.status == SketchStatus::OverConstrained {
            self.warn("hay restricciones en conflicto en el sketch 3D".into());
        }
        let chains = solved.chains().map_err(err);
        self.ev.sketches3d.insert(id, crate::eval::Sketch3dResult { sketch: solved, report });
        self.curves_from(id, chains?)
    }

    /// Alambres de una lista de caminos: la curva de la operación (uno solo,
    /// el alambre; varios, un compuesto) y sus polilíneas para el visor.
    fn curves_from(&mut self, id: FeatureId, chains: Vec<Vec<Curve>>) -> R<()> {
        if chains.is_empty() {
            self.ev.references.insert(id, RefGeom::Curves { lines: vec![] });
            return Ok(());
        }
        let wires: Vec<Shape> = chains.iter().map(|c| Shape::wire(c)).collect::<Result<_, _>>().map_err(err)?;
        let shape = if wires.len() == 1 { wires[0].clone() } else { Shape::compound(&wires).map_err(err)? };
        let lines = shape.tessellate(0.02, 0.1).map_err(err)?.edges;
        self.ev.references.insert(id, RefGeom::Curves { lines });
        self.ev.curves.insert(id, shape);
        Ok(())
    }

    /// Sketch envuelto sobre una cara: el sketch se dibuja en el plano tangente
    /// en el centro de la cara (X a lo largo de u, Y de v) y cada curva se lleva
    /// a la superficie midiendo sobre ella (en un cilindro, el desarrollo).
    /// Cómo se envuelve un sketch sobre la cara `i`: el plano tangente en el
    /// centro del parámetro y el paso de (x, y) del sketch a (u, v):
    /// u = u0 + x / su, v = v0 + flip · y / sv.
    fn wrap_frame(&self, i: usize) -> R<(Plane, [f64; 5])> {
        let body = self.body()?;
        let (b, _) = body.face_eval(i, &[]).map_err(err)?;
        let (u0, v0) = ((b[0] + b[1]) / 2.0, (b[2] + b[3]) / 2.0);
        let (_, c) = body.face_eval(i, &[[u0, v0]]).map_err(err)?;
        let c = c[0];
        let (su, sv) = (norm(c.du), norm(c.dv));
        if su < 1e-12 || sv < 1e-12 {
            return Err("la cara no tiene una parametrización usable en el centro".into());
        }
        let x = normalize(c.du);
        let plane = Plane { origin: c.point, normal: normalize(c.normal), x_dir: x };
        let flip = if dot(c.dv, plane.y_dir()) < 0.0 { -1.0 } else { 1.0 };
        Ok((plane, [u0, v0, su, sv, flip]))
    }

    fn surface_sketch(&mut self, id: FeatureId, face: &FaceRef, sketch: &Sketch) -> R<()> {
        let i = self.face("face", face)?;
        let body = self.body()?.clone();
        let (plane, [u0, v0, su, sv, flip]) = self.wrap_frame(i)?;
        let mut solved = sketch.clone();
        let report = solved.solve().map_err(err)?;
        let regions = find_regions(&solved).map_err(err)?;
        // Curvas: muestras de cada entidad (densas: una recta no queda recta)
        let step = (solved.extent().max(1.0) / 64.0).max(0.2);
        let mut open = Vec::new();
        let mut closed = Vec::new();
        for e in solved.entities.iter().filter(|e| !e.construction) {
            if matches!(e.geometry, Geometry::Point { .. }) {
                continue;
            }
            let pts = crate::regions::sample_entity(&solved, e.id).map_err(err)?;
            let mut dense: Vec<P2> = Vec::new();
            for w in pts.windows(2) {
                let n = (dist2(w[0], w[1]) / step).ceil().clamp(1.0, 200.0) as usize;
                for k in 0..n {
                    let t = k as f64 / n as f64;
                    dense.push([w[0][0] + t * (w[1][0] - w[0][0]), w[0][1] + t * (w[1][1] - w[0][1])]);
                }
            }
            dense.push(*pts.last().ok_or("entidad vacía")?);
            let uv: Vec<[f64; 2]> = dense.iter().map(|p| [u0 + p[0] / su, v0 + flip * p[1] / sv]).collect();
            let (_, on) = body.face_eval(i, &uv).map_err(err)?;
            let mut world: Vec<P3> = on.iter().map(|q| q.point).collect();
            if e.geometry.is_closed() {
                world.pop();
                closed.push(Curve::SplineTangents { points: world, tangents: vec![], periodic: true });
            } else if let Some((a, b)) = e.geometry.ends() {
                open.push((a, b, Curve::Spline(world)));
            }
        }
        let mut chains = crate::sketch3d::chain_curves(open)?;
        chains.extend(closed.into_iter().map(|c| vec![c]));
        self.ev.sketches.insert(id, SketchResult { plane, base: None, sketch: solved, report, regions });
        self.curves_from(id, chains)
    }

    fn point(&self, field: &str, spec: &PointSpec) -> R<P3> {
        Ok(match spec {
            PointSpec::At { point } | PointSpec::Scan { point, .. } => *point,
            PointSpec::Center { edge } => {
                let i = self.edge(field, edge)?;
                let info = self.body()?.edge_info(i).map_err(err)?;
                info.circle.map_or(info.mid, |c| c.0)
            }
            PointSpec::OnEdge { edge, at } => {
                let i = self.edge(field, edge)?;
                let info = self.body()?.edge_info(i).map_err(err)?;
                if info.circle.is_some() || norm(sub(info.end, info.start)) < 1e-12 {
                    return Err("un punto sobre la arista necesita una arista recta".into());
                }
                add(info.start, scale(sub(info.end, info.start), *at))
            }
            PointSpec::EdgeEnd { edge, end } => {
                let i = self.edge(field, edge)?;
                let info = self.body()?.edge_info(i).map_err(err)?;
                if *end { info.end } else { info.start }
            }
            PointSpec::Picked { refs } => self.picked_point(refs)?.0,
            PointSpec::Reference { feature } => match self.ev.references.get(feature) {
                Some(RefGeom::Point { point }) => *point,
                // El origen de un sistema de coordenadas
                Some(RefGeom::Frame { origin, .. }) => *origin,
                _ => {
                    self.miss(field, 0);
                    return Err("el punto de referencia no está calculado".into());
                }
            },
        })
    }

    /// Herramienta de los agujeros: por cada centro, el cilindro (con punta en
    /// los ciegos) más la caja o el avellanado; entra contra la normal del plano
    /// (o a favor, si solo de ese lado hay material).
    /// Con `src`, el filete del centro que está en su eje sale alineado con
    /// ella. Devuelve también las roscas (una por centro, si es roscado) y los
    /// centros.
    fn hole_tool(&self, id: FeatureId, h: &Hole, src: Option<&ThreadAxis>) -> R<(Tagged, Vec<ThreadAxis>, Vec<P3>)> {
        let s = self.ev.sketches.get(&h.sketch).ok_or("el sketch de los centros no está calculado")?;
        let ids: Vec<u32> = if !h.points.is_empty() {
            h.points.clone()
        } else {
            let loose: Vec<u32> = s
                .sketch
                .entities
                .iter()
                .filter_map(|e| match e.geometry {
                    Geometry::Point { point } if !e.construction => Some(point),
                    _ => None,
                })
                .collect();
            if loose.is_empty() {
                s.sketch.entities.iter().filter_map(|e| match e.geometry {
                    Geometry::Circle { center, .. } if !e.construction => Some(center),
                    _ => None,
                }).collect()
            } else {
                loose
            }
        };
        if ids.is_empty() {
            return Err("el sketch no tiene puntos ni círculos para los agujeros".into());
        }
        if h.diameter <= 0.0 {
            return Err("el diámetro tiene que ser mayor que cero".into());
        }
        let r = h.diameter / 2.0;
        let mut down = scale(normalize(s.plane.normal), -1.0);
        let x = normalize(s.plane.x_dir);
        // Un poco por encima del plano: que la herramienta no quede pegada a la cara
        let lift = (self.diag() * 1e-4).max(1e-3);
        let depth = match h.depth {
            HoleDepth::Blind { depth } if depth > 0.0 => depth,
            HoleDepth::Blind { .. } => return Err("la profundidad tiene que ser mayor que cero".into()),
            HoleDepth::ThroughAll => {
                let center = self.body().ok().and_then(|b| b.bbox().ok()).map_or(s.plane.origin, |m| scale(add(m.bbox_min, m.bbox_max), 0.5));
                self.diag() * 2.0 + 2.0 * norm(sub(center, s.plane.origin))
            }
        };
        if let Some(t) = &h.modeled
            && !(t.pitch > 0.0 && t.minor() > 0.0)
        {
            return Err("la rosca necesita un paso positivo y menor que el diámetro".into());
        }
        let taper = match h.style {
            HoleStyle::Tapered { angle } if h.modeled.is_some() => return Err(format!("un agujero cónico ({angle}°) no lleva rosca modelada")),
            HoleStyle::Tapered { angle } if !(angle > 0.0 && angle < 45.0) => return Err("el ángulo del cono va entre 0 y 45°".into()),
            HoleStyle::Tapered { angle } => Some(angle.to_radians().tan()),
            _ => None,
        };
        // Con rosca modelada el taladro es el diámetro menor (más la holgura)
        let r = h.modeled.map_or(r, |t| (t.minor() + t.clearance) / 2.0);
        let centers = ids.iter().map(|pid| s.sketch.point(*pid).map(|p| s.plane.to_world(p))).collect::<Result<Vec<P3>, _>>().map_err(err)?;
        // Sin sentido elegido: si contra la normal no hay material y del otro
        // lado sí (un sketch en un plano con el sólido encima), hacia allá
        if h.reverse == Some(true) {
            down = scale(down, -1.0);
        }
        if !self.ev.parts.is_empty() {
            // Pieza por pieza: con varias, el cuerpo es un compuesto y la intersección falla
            let cuts_at = |c: P3, dir: P3| {
                let Ok(cyl) = Shape::cylinder(Frame { origin: sub(c, scale(dir, lift)), z: dir, x }, r, depth + lift) else {
                    return false;
                };
                self.ev.parts.iter().any(|p| {
                    cyl.intersect(&p.shape)
                        .and_then(|i| i.mass())
                        // Más que lo que sobresale del plano (`lift`)
                        .is_ok_and(|m| m.volume > 3.0 * std::f64::consts::PI * r * r * lift)
                })
            };
            let hits = |dir: P3| centers.iter().filter(|&&c| cuts_at(c, dir)).count();
            let mut n = hits(down);
            if n == 0 && h.reverse.is_none() {
                let up = scale(down, -1.0);
                let m = hits(up);
                if m > 0 {
                    down = up;
                    n = m;
                }
            }
            if n == 0 {
                self.warn(NOTHING_CUT.into());
            } else if n < centers.len() {
                // Algunos centros caen fuera del material
                self.warn(format!("{} de {} agujeros no cortan nada", centers.len() - n, centers.len()));
            }
        }
        let bbox = self.body().ok().and_then(|b| b.bbox().ok()).map(|m| (m.bbox_min, m.bbox_max));
        // La flecha, desde el primer centro hasta el fondo (o hasta donde termina el sólido)
        let c0 = centers[0];
        let (length, kind) = match (&h.depth, bbox) {
            (HoleDepth::Blind { .. }, _) => (depth, HandleKind::Blind),
            (HoleDepth::ThroughAll, Some((lo, hi))) => {
                let far = (0..8)
                    .map(|i| {
                        let corner = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
                        dot(sub(corner, c0), down)
                    })
                    .fold(0.0, f64::max);
                (far, HandleKind::Fixed)
            }
            _ => (depth, HandleKind::Fixed),
        };
        self.set_handle(Handle::arrow(c0, down, length, dot(down, s.plane.normal) > 0.0, kind));
        let mut parts = Vec::new();
        let mut probes: Vec<(P3, String)> = Vec::new();
        let mut threads = Vec::new();
        // Rosca cosmética: la medida sale de la tabla
        let cosmetic = match src {
            Some(t) => Some(ThreadSpec { clearance: 0.0, ..t.spec }),
            None => h.thread.as_deref().and_then(|name| {
                let (d, pitch) = match crate::standard::size(name) {
                    Some(m) => (m.d, m.pitch),
                    None => crate::standard::inch(name).map(|t| (t.d, t.pitch))?,
                };
                Some(ThreadSpec { nominal: d, pitch, clearance: 0.0, left: false })
            }),
        };
        let mut aligned = false;
        for (k, &c) in centers.iter().enumerate() {
            let top = sub(c, scale(down, lift));
            let frame = |o: P3| Frame { origin: o, z: down, x };
            // La fase del filete: la de la rosca asociada si este centro está en su eje
            let hx = match src {
                Some(t) if t.coaxial(c, down) => {
                    aligned = true;
                    t.phase_x(top, down)
                }
                _ => x,
            };
            let through_len = |pitch: f64| match (&h.depth, bbox) {
                (HoleDepth::ThroughAll, Some((lo, hi))) => (0..8)
                    .map(|i| {
                        let corner = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }];
                        dot(sub(corner, c), down)
                    })
                    .fold(0.0, f64::max)
                    + pitch,
                _ => depth,
            };
            if let Some(spec) = h.modeled.or(cosmetic) {
                threads.push(ThreadAxis {
                    feature: id,
                    index: k as u32,
                    spec,
                    internal: true,
                    modeled: h.modeled.is_some(),
                    origin: top,
                    dir: down,
                    x: hx,
                    mouth: c,
                    out: scale(down, -1.0),
                    length: through_len(0.0),
                    blind: matches!(h.depth, HoleDepth::Blind { .. }),
                    placed: None,
                    link: h.link,
                });
            }
            match &h.modeled {
                Some(t) => {
                    // Pasante: hasta donde termina el sólido (no el largo de sobra de
                    // siempre: cada vuelta del filete cuesta)
                    let len = through_len(t.pitch);
                    let helix = Frame { origin: top, z: down, x: hx };
                    parts.push(Shape::thread(helix, r, (t.nominal + t.clearance) / 2.0, t.pitch, len + lift, t.left).map_err(err)?);
                }
                None => match taper {
                    // Cónico: hasta el fondo (o hasta donde termina el sólido), angostándose
                    Some(t) => {
                        let len = through_len(0.0);
                        if r - len * t <= 1e-6 {
                            return Err("el cono se cierra antes del fondo: menos ángulo o menos profundidad".into());
                        }
                        parts.push(Shape::cone(frame(top), r + lift * t, r - len * t, len + lift).map_err(err)?);
                    }
                    None => parts.push(Shape::cylinder(frame(top), r, depth + lift).map_err(err)?),
                },
            }
            // El radio a una profundidad (el cónico se angosta) y la pared a la mitad
            let len = if taper.is_some() { through_len(0.0) } else { depth };
            let r_at = |d: f64| r - d * taper.unwrap_or(0.0);
            probes.push((add(add(c, scale(down, len / 2.0)), scale(x, r_at(len / 2.0))), format!("agujero:{k}:pared")));
            // Punta de broca en los ciegos (si no, fondo plano)
            let blind = matches!(h.depth, HoleDepth::Blind { .. });
            if blind && h.tip_angle > 0.0 && h.tip_angle < 180.0 {
                let tip = r_at(depth) / (h.tip_angle.to_radians() / 2.0).tan();
                parts.push(Shape::cone(frame(add(c, scale(down, depth))), r_at(depth), 0.0, tip).map_err(err)?);
                probes.push((add(add(c, scale(down, depth + tip / 2.0)), scale(x, r_at(depth) / 2.0)), format!("agujero:{k}:punta")));
            } else if blind {
                probes.push((add(add(c, scale(down, depth)), scale(x, r_at(depth) / 2.0)), format!("agujero:{k}:fondo")));
            }
            // Lo más ancho del agujero: con rosca modelada, el diámetro mayor del filete
            let widest = h.modeled.map_or(h.diameter, |t| (t.nominal + t.clearance).max(h.diameter));
            match h.style {
                HoleStyle::Simple | HoleStyle::Tapered { .. } => {}
                HoleStyle::Counterbore { diameter, depth: d } => {
                    if diameter <= widest || d <= 0.0 {
                        return Err("la caja tiene que ser más ancha que el agujero y tener profundidad".into());
                    }
                    if blind && d >= depth {
                        return Err("la caja es más honda que el agujero: más profundidad o menos caja".into());
                    }
                    parts.push(Shape::cylinder(frame(top), diameter / 2.0, d + lift).map_err(err)?);
                    probes.push((add(add(c, scale(down, d / 2.0)), scale(x, diameter / 2.0)), format!("agujero:{k}:caja")));
                    probes.push((add(add(c, scale(down, d)), scale(x, (widest / 2.0 + diameter / 2.0) / 2.0)), format!("agujero:{k}:fondo_caja")));
                }
                HoleStyle::Countersink { diameter, angle } => {
                    if diameter <= widest || angle <= 0.0 || angle >= 180.0 {
                        return Err("el avellanado tiene que ser más ancho que el agujero, con ángulo entre 0 y 180°".into());
                    }
                    // Del borde hasta el taladro (con rosca modelada, el diámetro menor)
                    let height = (diameter / 2.0 - r) / (angle.to_radians() / 2.0).tan();
                    if blind && height >= depth {
                        return Err("el avellanado es más hondo que el agujero: más profundidad o menos avellanado".into());
                    }
                    // Desde un poco más arriba, para que el borde quede justo en la superficie
                    let extra = lift * (angle.to_radians() / 2.0).tan();
                    parts.push(Shape::cone(frame(top), diameter / 2.0 + extra, r, height + lift).map_err(err)?);
                    probes.push((add(add(c, scale(down, height / 2.0)), scale(x, (diameter / 2.0 + r) / 2.0)), format!("agujero:{k}:avellanado")));
                }
            }
        }
        if let Some(t) = src
            && !aligned
        {
            self.miss("link", 0);
            self.warn(format!("ningún centro está en el eje de la rosca {}: se tomó solo la medida", spec_name(&t.spec)));
        }
        let shape = fuse(parts)?;
        let mut tags = vec![Vec::new(); shape.face_count()];
        for (p, name) in probes {
            mark(&shape, &mut tags, p, tag(id, name));
        }
        for (i, slot) in tags.iter_mut().enumerate() {
            if slot.is_empty() {
                slot.push(tag(id, format!("cara:{i}")));
            }
        }
        Ok((Tagged { shape, tags }, threads, centers))
    }

    /// Las holguras de la impresora cuando el diseño compensa todo lo hueco para imprimir
    fn comp_all(&self) -> Option<pinocchio_print3d::FabTolerances> {
        self.doc.fabrication.as_ref().filter(|f| f.compensate_all).map(|f| f.tolerances())
    }

    /// Marco y forma de una primitiva. Un tornillo o una tuerca asociados a
    /// otra rosca van en su eje, desde su boca, con su medida y el filete
    /// girado para calzar; también devuelve el paso y la mano de la rosca.
    fn place_standard(&self, p: &Primitive) -> R<(Frame, PrimitiveShape, Threading)> {
        let frame = Frame { origin: p.origin, z: p.z, x: p.x };
        let fitted;
        let p = if let PrimitiveShape::Gear(g) = &p.shape
            && (g.auto_clearance || self.comp_all().is_some())
        {
            let mut g = g.clone();
            if g.auto_clearance {
                // La holgura de impresión sale de la impresora del documento (ajuste justo: 0,5 de la base)
                match &self.doc.fabrication {
                    Some(fab) => g.print_clearance = fab.tolerances().fit_clearance(pinocchio_print3d::Fit::Tight),
                    None => self.warn("«holgura según la impresora»: elige una impresora en Fabricar o en Diseñar".into()),
                }
            }
            if let Some(t) = self.comp_all() {
                g.hole_comp = t.hole_comp;
            }
            fitted = Primitive { shape: PrimitiveShape::Gear(g), ..p.clone() };
            &fitted
        } else {
            p
        };
        if let PrimitiveShape::Gear(g) = &p.shape
            && let Some(gl) = &g.link
        {
            let src = self.ev.gears.iter().find(|s| s.feature == gl.feature).ok_or_else(|| match self.doc.get(gl.feature) {
                None => "el engrane asociado ya no existe".to_string(),
                Some(f) => format!("{} no es un engrane calculado antes de este: el engrane asociado tiene que ir antes", f.name),
            })?;
            let (frame, part, info) = crate::gear_part::mesh(src, g, gl)?;
            if let Some(note) = info.note {
                self.warn(note);
            }
            if info.interference {
                self.warn("los dientes interfieren al engranar: sube los dientes del piñón o agrega corrección de perfil".into());
            } else if info.contact_ratio != 0.0 && info.contact_ratio < 1.1 {
                self.warn(format!("razón de contacto {:.2}: baja de 1,1 y el engrane se traba al girar", info.contact_ratio));
            }
            self.mesh_distance.set(info.center_distance);
            return Ok((frame, PrimitiveShape::Gear(part), Threading::default()));
        }
        let Some(link) = &p.link else {
            return Ok((frame, p.shape.clone(), Threading::default()));
        };
        let t = self.thread_source(link)?;
        let name = spec_name(&t.spec);
        let m = crate::standard::size_by_nominal(t.spec.nominal).ok_or_else(|| format!("no hay piezas estándar para la rosca {name}"))?;
        let (mouth, out) = t.entry(link.flip);
        let origin = sub(mouth, scale(out, link.offset));
        let mut shape = p.shape.clone();
        let (z, helix) = match &mut shape {
            PrimitiveShape::Bolt { size, length, .. } => {
                if !t.internal {
                    return Err(format!("un tornillo va en una rosca interior (agujero o tuerca), no en {name} exterior"));
                }
                *size = m.name.to_string();
                let f = Frame { origin, z: out, x: default_x(out) };
                (out, crate::standard::bolt_helix(f, *length, None))
            }
            PrimitiveShape::Nut { size, .. } => {
                if t.internal {
                    return Err(format!("una tuerca va en una rosca exterior (tornillo o eje), no en {name} interior"));
                }
                *size = m.name.to_string();
                let z = scale(out, -1.0);
                (z, crate::standard::nut_helix(Frame { origin, z, x: default_x(z) }, t.spec.pitch, None))
            }
            _ => return Err("solo los tornillos y las tuercas se asocian a una rosca".into()),
        };
        let x = t.phase_x(helix[0], helix[1]);
        Ok((Frame { origin, z, x }, shape, Threading { pitch: Some(t.spec.pitch), left: t.spec.left, x: None }))
    }

    /// La rosca a la que apunta un vínculo (tiene que estar antes en el historial).
    fn thread_source(&self, link: &ThreadLink) -> R<ThreadAxis> {
        if let Some(t) = self.ev.threads.iter().find(|t| t.feature == link.feature && t.index == link.index) {
            return Ok(t.clone());
        }
        let Some(f) = self.doc.get(link.feature) else {
            return Err("la rosca asociada ya no existe".into());
        };
        let name = &f.name;
        Err(match self.ev.state(link.feature) {
            None => format!("{name} está después en el historial: la rosca asociada tiene que ir antes"),
            Some(FeatureState::Ok | FeatureState::Warning { .. }) => format!("{name} no tiene esa rosca"),
            Some(_) => format!("{name} no está calculada: sin ella no hay rosca que seguir"),
        })
    }

    /// Lleva cada entidad ligada a su fuente proyectada en el plano del sketch:
    /// arista del sólido, intersección, silueta u otro sketch (si la fuente ya
    /// no está, queda donde estaba y la operación avisa).
    fn project_uses(&self, plane: &Plane, sketch: &mut Sketch) {
        use crate::project;
        use crate::sketch::UseSource;
        let body = self.body().ok().cloned();
        let no_body = || self.warn("lo usado del sólido necesita un sólido antes del sketch".into());
        let (mut lost, mut changed) = (0, 0);
        let (mut section, mut silhouette) = (Vec::new(), Vec::new());
        for (k, u) in sketch.uses.clone().iter().enumerate() {
            let target = match (&u.edge, &u.source) {
                (Some(edge), _) => {
                    let Some(body) = &body else {
                        no_body();
                        continue;
                    };
                    let Ok(i) = self.ev.resolve_edge(edge) else {
                        self.miss("uses", k);
                        lost += 1;
                        continue;
                    };
                    project::edge(body, i, plane)
                }
                (None, Some(UseSource::Sketch { feature, entity })) => match self.ev.sketches.get(feature) {
                    Some(r) => project::sketch_entity(&r.sketch, &r.plane, *entity, plane),
                    None => Err(String::new()),
                },
                (None, Some(UseSource::Section)) => {
                    section.push(u.entity);
                    continue;
                }
                (None, Some(UseSource::Silhouette)) => {
                    silhouette.push(u.entity);
                    continue;
                }
                (None, None) => continue,
            };
            match target {
                Ok(p) if project::fit(sketch, u.entity, &p) => {}
                Ok(_) => {
                    // Sigue estando pero ya no es de la misma clase: se repara eligiendo otra vez
                    self.miss("uses_shape", k);
                    changed += 1;
                }
                Err(_) => {
                    self.miss("uses", k);
                    lost += 1;
                }
            }
        }
        if lost > 0 {
            self.warn(format!("faltan {lost} de {} curvas usadas", sketch.uses.len()));
        }
        if changed > 0 {
            self.warn(format!("{changed} curvas usadas cambiaron de forma (romper el vínculo y volver a usarlas)"));
        }
        for (entities, name, curves) in [
            (&section, "la intersección con el sólido", body.as_ref().map(|b| project::section(b, plane))),
            (&silhouette, "la silueta", body.as_ref().map(|b| project::silhouette(b, plane))),
        ] {
            if entities.is_empty() {
                continue;
            }
            let curves = match curves {
                None => {
                    no_body();
                    continue;
                }
                Some(Err(e)) => {
                    self.warn(format!("no se pudo calcular {name}: {e}"));
                    continue;
                }
                Some(Ok(c)) => c,
            };
            let pairs = project::assign(sketch, entities, &curves);
            for (e, c) in &pairs {
                project::fit(sketch, *e, &curves[*c]);
            }
            for e in entities.iter().filter(|e| !pairs.iter().any(|(x, _)| x == *e)) {
                self.miss("uses", sketch.uses.iter().position(|u| u.entity == *e).unwrap_or(0));
            }
            if pairs.len() < entities.len() {
                self.warn(format!("{name} cambió: {} de sus curvas ya no están", entities.len() - pairs.len()));
            } else if curves.len() > entities.len() {
                self.warn(format!("{name} cambió: tiene {} curvas nuevas (volver a usarla para traerlas)", curves.len() - entities.len()));
            }
        }
    }

    /// Lo del escaneo que pintó el pincel: la piel ∩ la unión de cilindros de
    /// cada toque a lo largo de su normal (el borde queda perpendicular a la
    /// piel); solo el pedazo que ve cada toque desde afuera.
    fn scan_paint(&self, id: FeatureId, skin: Tagged, paint: &ScanPaint, reach: f64) -> R<Tagged> {
        if paint.radius <= 0.0 {
            return Err("el radio del pincel tiene que ser mayor que cero".into());
        }
        let dabs: Vec<&ScanDab> = paint.dabs.iter().filter(|d| norm(d.normal) > 0.5).collect();
        if dabs.is_empty() {
            return Err("el pincel no tiene toques sobre el escaneo".into());
        }
        let span = reach + paint.radius * 0.5 + 1.0;
        let cylinders = dabs
            .iter()
            .map(|d| {
                let n = normalize(d.normal);
                let helper = if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
                let x = normalize(cross(helper, n));
                Shape::cylinder(Frame { origin: sub(d.point, scale(n, span)), z: n, x }, paint.radius, 2.0 * span).map_err(err)
            })
            .collect::<R<Vec<_>>>()?;
        let brush = fuse(cylinders)?;
        let walls = vec![vec![tag(id, "borde")]; brush.face_count()];
        let (cut, h) = with_history(|| skin.shape.intersect(&brush)).map_err(err)?;
        let tags = propagate(&[&skin.tags, &walls], &h, cut.face_count()).0;
        let pieces = cut.solids().map_err(err)?;
        if pieces.is_empty() {
            return Err("lo pintado no cae sobre el escaneo".into());
        }
        let mut keep = vec![false; pieces.len()];
        for d in &dabs {
            let n = normalize(d.normal);
            let from = add(d.point, scale(n, span));
            let first = pieces
                .iter()
                .enumerate()
                .filter_map(|(k, s)| s.ray_hit(from, scale(n, -1.0)).map(|t| (k, t)))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((k, _)) = first {
                keep[k] = true;
            }
        }
        if !keep.contains(&true) {
            return Err("desde lo pintado no se ve el escaneo".into());
        }
        self.keep_scan_pieces(id, cut, tags, pieces, keep)
    }

    /// Lo del escaneo que cae bajo las regiones de un sketch: el prisma de las
    /// regiones (que lo atraviesa entero) ∩ el escaneo, y de los pedazos solo
    /// los primeros que encuentran los rayos desde el sketch hacia cada lado
    /// (con el plano por encima de un brazo, la cara de arriba y no la de abajo).
    fn scan_patch(&self, id: FeatureId, skin: Tagged, r: &ScanRegion) -> R<Tagged> {
        let (faces, _, samples) = self.profile(r.sketch, &r.regions)?;
        let plane = self.ev.sketches.get(&r.sketch).ok_or("el sketch no está calculado")?.plane;
        let n = normalize(plane.normal);
        let m = skin.shape.bbox().map_err(err)?;
        let corners = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { m.bbox_min[a] } else { m.bbox_max[a] }));
        let reach = corners.map(|c| dot(sub(c, plane.origin), n).abs()).fold(0.0, f64::max) * 1.1 + 1.0;
        let prisms = faces
            .iter()
            .map(|fc| fc.translate(scale(n, -reach)).and_then(|fc| fc.prism(scale(n, 2.0 * reach))).map_err(err))
            .collect::<R<Vec<_>>>()?;
        let prism = fuse(prisms)?;
        let walls = vec![vec![tag(id, "borde")]; prism.face_count()];
        let (cut, h) = with_history(|| skin.shape.intersect(&prism)).map_err(err)?;
        let tags = propagate(&[&skin.tags, &walls], &h, cut.face_count()).0;
        let pieces = cut.solids().map_err(err)?;
        if pieces.is_empty() {
            return Err("las regiones del sketch no caen sobre el escaneo".into());
        }
        let mut keep = vec![false; pieces.len()];
        for p in &samples {
            for dir in [n, scale(n, -1.0)] {
                let first = pieces
                    .iter()
                    .enumerate()
                    .filter_map(|(k, s)| s.ray_hit(*p, dir).map(|t| (k, t)))
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((k, _)) = first {
                    keep[k] = true;
                }
            }
        }
        if !keep.contains(&true) {
            return Err("desde las regiones del sketch no se ve el escaneo".into());
        }
        self.keep_scan_pieces(id, cut, tags, pieces, keep)
    }

    /// Relieve o grabado de las regiones de un sketch sobre la piel del escaneo.
    fn relief(&self, id: FeatureId, r: &Relief) -> R<(Tagged, Option<crate::mesh_bool::MeshData>)> {
        if r.height <= 0.0 && r.mode != ReliefMode::FlatTop {
            return Err("la altura tiene que ser mayor que cero".into());
        }
        // La superficie: el escaneo (si hay y no se pidió el sólido) o el sólido del diseño
        let use_scan = match r.target {
            ReliefTarget::Scan => true,
            ReliefTarget::Body => false,
            ReliefTarget::Auto => r.mesh.as_ref().is_some_and(|m| m.error.is_none() && !m.data.1.is_empty()),
        };
        // Sobre un escaneo todo va por su malla (rayos con BVH y booleanas de
        // mallas): el escaneo como sólido OCCT (una cara por triángulo) tardaba
        // segundos en armarse y sus booleanas de 5 a 17 s, y fallaban de a ratos.
        // El sólido solo hace falta para envolver.
        let scan_mesh = if use_scan { Some(scan_data(r.mesh.as_ref())?) } else { None };
        let skin: Option<Shape> = if use_scan {
            if matches!(r.map, ReliefMap::Wrap { .. }) { Some(scan_solid(r.mesh.as_ref())?) } else { None }
        } else {
            // Sin sólido y con un escaneo que no se pudo preparar: el motivo del escaneo
            // (p. ej. «tiene fallas: repáralo»), no un «no hay escaneo» que confunde
            let scan_error = r.mesh.as_ref().and_then(|m| m.error.clone());
            Some(
                self.body()
                    .map_err(|_| scan_error.unwrap_or_else(|| "no hay escaneo ni sólido sobre el que poner el relieve".to_string()))?
                    .clone(),
            )
        };
        // Para envolver sobre el sólido: su teselado hace de malla
        let body_mesh;
        let raw: Option<(&[P3], &[[u32; 3]])> = if use_scan {
            r.skin.as_ref().map(|m| (m.data.0.as_slice(), m.data.1.as_slice()))
        } else if matches!(r.map, ReliefMap::Wrap { .. }) {
            let t = skin.as_ref().ok_or("falta el sólido")?.tessellate(self.diag() * 2e-4, 0.1).map_err(err)?;
            // Las caras se teselan por separado: vértices soldados para que el trozo cruce aristas
            body_mesh = weld_mesh(&t.positions, &t.triangles, self.diag() * 1e-6);
            Some((body_mesh.0.as_slice(), body_mesh.1.as_slice()))
        } else {
            None
        };
        // Rayos contra la piel por su malla (la del escaneo tal cual llega, o el teselado del sólido)
        let rays = match r.mesh.as_ref().filter(|_| use_scan) {
            Some(m) => MeshRay::of_scan(m),
            None => std::sync::Arc::new(MeshRay::of_shape(skin.as_ref().ok_or("falta el sólido")?)?),
        };
        let (mut faces, _, mut samples) = self.profile(r.sketch, &r.regions)?;
        let s = self.ev.sketches.get(&r.sketch).ok_or("el sketch no está calculado")?;
        let plane = s.plane;
        let n = normalize(plane.normal);
        // Puntos de adentro de las regiones (para medir hasta la piel y elegir pedazos)
        let regions = self.selected_regions(s, &r.regions)?;
        let mut probes = relief_probes(&regions);
        let mut world: Vec<P3> = probes.iter().map(|p| plane.to_world(*p)).chain(samples.iter().copied()).collect();
        let first = |dir: P3| world.iter().filter_map(|p| rays.hit(*p, dir)).fold(f64::INFINITY, f64::min);
        let (ahead, behind) = (first(n), first(scale(n, -1.0)));
        let d = match (ahead.is_finite(), behind.is_finite()) {
            (false, false) => return Err("las regiones del sketch no miran a la piel".into()),
            (true, false) => n,
            (false, true) => scale(n, -1.0),
            (true, true) => {
                if ahead <= behind {
                    n
                } else {
                    scale(n, -1.0)
                }
            }
        };
        // Envolver: las regiones apoyadas sobre la piel (medidas sobre ella) y llevadas de
        // vuelta al plano del sketch por `d`: desde ahí todo sigue como al proyectar
        let mut wrapped_note = None;
        let mut wrapped_regions: Option<Vec<Region>> = None;
        if let ReliefMap::Wrap { anchor, angle } = &r.map {
            let (verts, tris) = raw.ok_or("falta el escaneo para envolver (¿hay un escaneo elegido?)")?;
            let (loops, stretch) = wrap_regions(&regions, &plane, d, skin.as_ref().ok_or("falta el escaneo para envolver")?, verts, tris, anchor.as_ref().map(|a| a.at), *angle)?;
            faces = loops
                .iter()
                .map(|(outer, holes)| {
                    let ring = |pts: &[P2]| -> Vec<Curve> {
                        let w: Vec<P3> = pts.iter().map(|p| plane.to_world(*p)).collect();
                        (0..w.len()).map(|k| Curve::Line(w[k], w[(k + 1) % w.len()])).collect()
                    };
                    let mut all = vec![ring(outer)];
                    all.extend(holes.iter().map(|h| ring(h)));
                    Shape::face(&all).map_err(err)
                })
                .collect::<R<Vec<_>>>()?;
            // Los puntos de adentro, ahora de las regiones envueltas
            let fake: Vec<Region> = loops
                .iter()
                .map(|(outer, holes)| {
                    let lp = |poly: &Vec<P2>| Loop { pieces: Vec::new(), polygon: poly.clone(), area: crate::regions::signed_area(poly).abs() };
                    let hs: Vec<Loop> = holes.iter().map(lp).collect();
                    let refs: Vec<&[P2]> = hs.iter().map(|h| h.polygon.as_slice()).collect();
                    let sample = crate::regions::interior_sample(outer, &refs);
                    Region { outer: lp(outer), holes: hs, depth: 0, sample }
                })
                .collect();
            let refs: Vec<&Region> = fake.iter().collect();
            probes = relief_probes(&refs);
            wrapped_regions = Some(fake.clone());
            samples = fake.iter().map(|g| plane.to_world(g.sample)).collect();
            world = probes.iter().map(|p| plane.to_world(*p)).chain(samples.iter().copied()).collect();
            wrapped_note = Some(format!(" · envuelto: estira {:.1} %", (stretch - 1.0).max(0.0) * 100.0).replace('.', ","));
        }
        let (bmin, bmax) = match (&scan_mesh, &skin) {
            (Some(mm), _) => mesh_bounds(&mm.0),
            (None, Some(sk)) => {
                let m = sk.bbox().map_err(err)?;
                (m.bbox_min, m.bbox_max)
            }
            (None, None) => return Err("no hay escaneo ni sólido sobre el que poner el relieve".into()),
        };
        let corners = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { bmin[a] } else { bmax[a] }));
        let reach = corners.map(|c| dot(sub(c, plane.origin), d).abs()).fold(0.0, f64::max) * 1.1 + r.height.abs() + 1.0;
        // Prisma de las regiones desde `a` a lo largo de `d`, de largo `l`
        let prism = |a: f64, l: f64| -> R<Shape> {
            let ps = faces
                .iter()
                .map(|fc| fc.translate(scale(d, a)).and_then(|fc| fc.prism(scale(d, l))).map_err(err))
                .collect::<R<Vec<_>>>()?;
            fuse(ps)
        };
        // Lo que tocan los rayos desde el sketch hacia la piel
        let hits: Vec<Option<f64>> = world.iter().map(|p| rays.hit(*p, d)).collect();
        if hits.iter().any(Option::is_none) {
            self.warn("parte del sketch no queda frente a la piel".into());
        }
        let ts: Vec<f64> = hits.iter().flatten().copied().collect();
        let (near, far) = ts.iter().fold((f64::INFINITY, 0.0f64), |(a, b), t| (a.min(*t), b.max(*t)));
        self.relief_measures(id, &regions, wrapped_regions.as_deref(), &plane, &rays, d);
        if let Some(w) = wrapped_note {
            if let Some(t) = self.measures.borrow_mut().get_mut(&id) {
                t.push_str(&w);
            }
        }
        let h = r.height;
        // Pareja sobre un escaneo grande con poca altura: la carcasa de todo el
        // escaneo no se puede armar (un grabado de 1 mm en un hueso de 12 cm pedía
        // al menos 1,2 mm). Para ese trozo, correr la piel a lo largo de la normal
        // del sketch da casi lo mismo
        let shell_error = (r.mode == ReliefMode::Even && use_scan).then(|| r.shell.as_ref().and_then(|m| m.error.clone())).flatten();
        let mode = match shell_error {
            Some(e) => {
                self.warn(format!("espesor parejo no disponible ({e}): se usó «a lo largo de la normal»"));
                ReliefMode::Along
            }
            None => r.mode,
        };
        let (shape, mesh) = if let Some(scan) = &scan_mesh {
            let size = norm(sub(bmax, bmin)).max(1.0);
            let pmesh = |a: f64, l: f64| -> R<crate::mesh_bool::MeshData> { crate::mesh_bool::shape_mesh(&prism(a, l)?) };
            use crate::mesh_bool::{MeshOp, boolean};
            let mesh = match (mode, r.inward) {
                (ReliefMode::Even, _) => {
                    let band = scan_data(r.shell.as_ref())?;
                    mesh_keep_seen(boolean(&band, &[pmesh(-reach, 2.0 * reach)?], MeshOp::Intersection)?, &world, d)?
                }
                (ReliefMode::FlatTop, false) => mesh_until_scan(&prism(0.0, reach)?, scan, plane.origin, d, n)?,
                (ReliefMode::FlatTop, true) => mesh_keep_starting(boolean(&pmesh(0.0, reach)?, std::slice::from_ref(scan), MeshOp::Intersection)?, plane.origin, n, size)?,
                (ReliefMode::FlatAuto, false) => {
                    let top = near - h;
                    mesh_until_scan(&prism(top, reach)?, scan, add(plane.origin, scale(d, top)), d, n)?
                }
                (ReliefMode::FlatAuto, true) => mesh_keep_seen(boolean(&pmesh(0.0, far + h)?, std::slice::from_ref(scan), MeshOp::Intersection)?, &world, d)?,
                (ReliefMode::Along, inward) => {
                    let piece = merge_meshes(&boolean(scan, &[pmesh(-reach, 2.0 * reach)?], MeshOp::Intersection)?);
                    let moved = translate_mesh(&piece, scale(d, if inward { h } else { -h }));
                    let cut = if inward { boolean(&piece, &[moved], MeshOp::Difference)? } else { boolean(&moved, &[piece], MeshOp::Difference)? };
                    mesh_keep_seen(cut, &world, d)?
                }
            };
            if crate::mesh_bool::mass(&mesh).volume.abs() < 1e-9 {
                return Err("no quedó nada: ¿las regiones caen sobre la piel?".into());
            }
            (crate::mesh_bool::to_shape(&mesh)?, Some(mesh))
        } else {
            let skin = skin.as_ref().ok_or("falta el sólido")?;
            let shape = match (mode, r.inward) {
                // Pareja: la carcasa de la altura, bajo las regiones, lo primero que se ve
                (ReliefMode::Even, inward) => {
                    // La carcasa: la que pone la app (escaneo) o el sólido corrido la altura
                    let band = if use_scan {
                        scan_solid(r.shell.as_ref())?
                    } else if inward {
                        skin.cut(&solid_offset(&skin, -h)?).map_err(err)?
                    } else {
                        solid_offset(&skin, h)?.cut(&skin).map_err(err)?
                    };
                    let cut = band.intersect(&prism(-reach, 2.0 * reach)?).map_err(err)?;
                    keep_seen(cut, &world, d)?
                }
                // Tope plano en el plano del sketch: de ahí hasta la piel
                (ReliefMode::FlatTop, false) => until_scan(&prism(0.0, reach)?, &skin, plane.origin, d, n)?,
                // Fondo plano en el plano del sketch (adentro del material): de ahí a la piel
                (ReliefMode::FlatTop, true) => {
                    let cut = prism(0.0, reach)?.intersect(&skin).map_err(err)?;
                    keep_starting(cut, plane.origin, n)?
                }
                // Tope a `h` del punto más alto
                (ReliefMode::FlatAuto, false) => {
                    let top = near - h;
                    until_scan(&prism(top, reach)?, &skin, add(plane.origin, scale(d, top)), d, n)?
                }
                // Fondo a `h` del punto más hondo
                (ReliefMode::FlatAuto, true) => {
                    let cut = prism(0.0, far + h)?.intersect(&skin).map_err(err)?;
                    keep_seen(cut, &world, d)?
                }
                // La piel corrida `h` a lo largo de `d` (hacia el sketch o hacia adentro): solo el
                // trozo bajo las regiones (la piel entera contra su copia corrida, casi paralelas,
                // tardaba muchísimo). Las paredes del prisma van a lo largo de `d`: al correrlo
                // quedan en el mismo lugar
                (ReliefMode::Along, inward) => {
                    let column = prism(-reach, 2.0 * reach)?;
                    let piece = skin.intersect(&column).map_err(err)?;
                    let moved = piece.translate(scale(d, if inward { h } else { -h })).map_err(err)?;
                    let cut = if inward { piece.cut(&moved) } else { moved.cut(&piece) }.map_err(err)?;
                    keep_seen(cut, &world, d)?
                }
            };
            if shape.mass().map(|m| m.volume.abs() < 1e-9).unwrap_or(true) {
                return Err("no quedó nada: ¿las regiones caen sobre la piel?".into());
            }
            (shape, None)
        };
        let tags = (0..shape.face_count()).map(|k| vec![tag(id, format!("cara:{k}"))]).collect();
        Ok((Tagged { shape, tags }, mesh))
    }

    /// Las medidas de las regiones en el plano y sobre la piel (lo que se ve
    /// en el diálogo): el ancho y el alto del sketch, y los mismos tramos
    /// llevados a la piel.
    fn relief_measures(&self, id: FeatureId, regions: &[&Region], wrapped: Option<&[Region]>, plane: &Plane, skin: &MeshRay, d: P3) {
        let bbox = |polys: &mut dyn Iterator<Item = &P2>| {
            polys.fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])]))
        };
        let (slo, shi) = bbox(&mut regions.iter().flat_map(|r| r.outer.polygon.iter()));
        // Sobre la piel se mide lo que llega a ella (lo envuelto, si se envolvió)
        let (lo, hi) = match wrapped {
            Some(w) => bbox(&mut w.iter().flat_map(|r| r.outer.polygon.iter())),
            None => (slo, shi),
        };
        if !(lo[0].is_finite() && hi[0].is_finite() && slo[0].is_finite()) {
            return;
        }

        // Largo sobre la piel de un tramo del plano (los puntos que no la tocan cortan)
        let on_skin = |a: P2, b: P2| -> Option<f64> {
            const N: usize = 48;
            let mut total = 0.0;
            let mut prev: Option<P3> = None;
            let mut any = false;
            for k in 0..=N {
                let t = k as f64 / N as f64;
                let p = plane.to_world([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
                match skin.hit(p, d) {
                    Some(h) => {
                        let q = add(p, scale(d, h));
                        if let Some(pr) = prev {
                            total += norm(sub(q, pr));
                        }
                        prev = Some(q);
                        any = true;
                    }
                    None => prev = None,
                }
            }
            any.then_some(total)
        };
        let (w, h) = (shi[0] - slo[0], shi[1] - slo[1]);
        let (cx, cy) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
        let mm = |v: f64| format!("{:.1}", v).replace('.', ",");
        let mut text = format!("en el plano {} × {} mm", mm(w), mm(h));
        if let (Some(ws), Some(hs)) = (on_skin([lo[0], cy], [hi[0], cy]), on_skin([cx, lo[1]], [cx, hi[1]])) {
            text.push_str(&format!(" · sobre la piel {} × {} mm", mm(ws), mm(hs)));
        }
        self.measures.borrow_mut().insert(id, text);
    }

    /// Se queda con los pedazos marcados; las caras que sobreviven conservan su nombre (por su centro)
    fn keep_scan_pieces(&self, id: FeatureId, cut: Shape, tags: Vec<Vec<FaceTag>>, pieces: Vec<Shape>, keep: Vec<bool>) -> R<Tagged> {
        if keep.iter().all(|&k| k) {
            return Ok(Tagged { shape: cut, tags });
        }
        // Las caras de los pedazos que quedan son las mismas: por su centro
        let key = |c: P3| c.map(|v| (v * 1e6).round() as i64);
        let mut by_center = HashMap::new();
        for (i, t) in tags.into_iter().enumerate() {
            by_center.insert(key(cut.face_info(i).map_err(err)?.center), t);
        }
        let kept: Vec<Shape> = pieces.into_iter().zip(keep).filter(|(_, k)| *k).map(|(s, _)| s).collect();
        let shape = if kept.len() == 1 { kept.into_iter().next().unwrap() } else { Shape::compound(&kept).map_err(err)? };
        let tags = (0..shape.face_count())
            .map(|i| shape.face_info(i).ok().and_then(|f| by_center.get(&key(f.center)).cloned()).unwrap_or_else(|| vec![tag(id, "piel")]))
            .collect();
        Ok(Tagged { shape, tags })
    }

    /// Pared del nervio: por cada línea del sketch, rayos en el plano hasta el
    /// sólido; el polígono entre la línea y lo que tocan, con espesor centrado.
    /// Con `scan`, las paredes van hasta su piel (sin meterse) en vez del sólido.
    fn rib_tool(&self, id: FeatureId, sketch: FeatureId, thickness: f64, flip: bool, scan: Option<&Shape>) -> R<Tagged> {
        if thickness <= 0.0 {
            return Err("el espesor tiene que ser mayor que cero".into());
        }
        let s = self.ev.sketches.get(&sketch).ok_or("el sketch del nervio no está calculado")?;
        let body = match scan {
            Some(scan) => scan.clone(),
            None => self.body()?.clone(),
        };
        let n = normalize(s.plane.normal);
        // Un poco adentro del sólido, para que la unión no quede apenas
        // tocando; en el escaneo, justo hasta la piel (ya corrida la separación)
        let overlap = if scan.is_some() { 0.0 } else { (self.diag() * 1e-4).max(1e-3) };
        let mut walls = Vec::new();
        // El nervio sigue solo líneas rectas: avisa de las curvas que quedan afuera
        let curves = s
            .sketch
            .entities
            .iter()
            .filter(|e| !e.construction && !matches!(e.geometry, Geometry::Line { .. } | Geometry::Point { .. } | Geometry::Unknown))
            .count();
        if curves > 0 {
            self.warn(format!("el nervio usa solo líneas rectas: {curves} curva(s) del sketch no cuentan"));
        }
        for e in &s.sketch.entities {
            let Geometry::Line { start, end } = e.geometry else { continue };
            if e.construction {
                continue;
            }
            let a = s.plane.to_world(s.sketch.point(start).map_err(err)?);
            let b = s.plane.to_world(s.sketch.point(end).map_err(err)?);
            let len = norm(sub(b, a));
            if len < 1e-9 {
                continue;
            }
            let side = normalize(cross(n, sub(b, a)));
            let sides = if flip { [scale(side, -1.0), side] } else { [side, scale(side, -1.0)] };
            // Muestras a lo largo de la línea (las puntas, apenas adentro)
            const N: usize = 32;
            let inset = (len * 1e-4).max(1e-6);
            let samples: Vec<P3> = (0..=N)
                .map(|k| {
                    let t = inset + (len - 2.0 * inset) * k as f64 / N as f64;
                    add(a, scale(sub(b, a), t / len))
                })
                .collect();
            let hits = sides.iter().find_map(|&dir| {
                let ts: Option<Vec<f64>> = samples.iter().map(|&p| body.ray_hit(p, dir)).collect();
                ts.map(|ts| (dir, ts))
            });
            let Some((dir, ts)) = hits else {
                return Err(if scan.is_some() { "el nervio no llega al escaneo en todo el largo de la línea" } else { "el nervio no llega al sólido en todo el largo de la línea" }.into());
            };
            // El polígono va de punta a punta (los rayos salen apenas adentro)
            let at = |k: usize| add(a, scale(sub(b, a), k as f64 / N as f64));
            let mut poly = vec![a, b];
            poly.extend(ts.iter().enumerate().rev().map(|(k, &t)| add(at(k), scale(dir, t + overlap))));
            let face = Shape::polygon(&poly).map_err(err)?;
            let wall = face
                .translate(scale(n, -thickness / 2.0))
                .and_then(|f| f.prism(scale(n, thickness)))
                .map_err(err)?;
            walls.push(wall);
        }
        if walls.is_empty() {
            return Err("el sketch no tiene líneas para el nervio".into());
        }
        let shape = fuse(walls)?;
        let tags = (0..shape.face_count()).map(|i| vec![tag(id, format!("cara:{i}"))]).collect();
        Ok(Tagged { shape, tags })
    }

    /// Alambre del camino de un barrido: las entidades encadenadas por sus
    /// extremos, empezando por la punta más cercana a `near` (el perfil: el
    /// barrido arranca en el comienzo del alambre).
    fn path_wire(&self, path: &SweepPath, near: Option<P3>) -> R<Shape> {
        let (sketch, entities) = match path {
            SweepPath::Sketch { sketch, entities } => (sketch, entities),
            SweepPath::Curve { feature } => {
                return self.ev.curves.get(feature).cloned().ok_or_else(|| {
                    self.miss("path", 0);
                    "la curva del camino no está calculada".to_string()
                });
            }
        };
        let s = self.ev.sketches.get(sketch).ok_or("el sketch del camino no está calculado")?;
        let ends = |id: u32| -> Option<(u32, u32)> { s.sketch.entity(id).ok()?.geometry.ends() };
        let ids: Vec<u32> = if entities.is_empty() {
            s.sketch.entities.iter().filter(|e| !e.construction && ends(e.id).is_some()).map(|e| e.id).collect()
        } else {
            entities.clone()
        };
        if ids.is_empty() {
            return Err("el camino no tiene líneas, arcos ni splines".into());
        }
        // Una entidad borrada del sketch: referencia perdida (para repararla)
        if let Some(k) = ids.iter().position(|&i| s.sketch.entity(i).is_err()) {
            self.miss("path", k);
            return Err("una entidad del camino ya no existe en el sketch".into());
        }
        let mut left: Vec<(u32, (u32, u32))> = ids.iter().map(|&i| ends(i).map(|e| (i, e)).ok_or_else(|| "el camino tiene que ser de líneas, arcos o splines abiertas".to_string())).collect::<R<_>>()?;
        // Arranque: una entidad con un extremo que no comparte con nadie
        let degree = |p: u32, l: &[(u32, (u32, u32))]| l.iter().filter(|(_, (a, b))| *a == p || *b == p).count();
        // Un camino es una sola cadena: sin puntos donde lleguen tres tramos o más
        if let Some((_, (a, b))) = left.iter().find(|(_, (a, b))| degree(*a, &left) > 2 || degree(*b, &left) > 2) {
            let p = if degree(*a, &left) > 2 { *a } else { *b };
            let at = s.sketch.point(p).map(|q| format!(" en ({:.2}, {:.2})", q[0], q[1])).unwrap_or_default();
            return Err(format!("el camino tiene ramas{at}: llegan {} tramos al mismo punto (elegir solo las entidades del camino)", degree(p, &left)));
        }
        let first = left
            .iter()
            .position(|(_, (a, b))| degree(*a, &left) == 1 || degree(*b, &left) == 1)
            .unwrap_or(0);
        let (id, (a, b)) = left.remove(first);
        let reversed = degree(a, &left) > 0 && degree(b, &left) == 0;
        let mut pieces = vec![LoopPiece { entity: id, reversed, span: None }];
        let mut tip = if reversed { a } else { b };
        while let Some(k) = left.iter().position(|(_, (a, b))| *a == tip || *b == tip) {
            let (id, (a, b)) = left.remove(k);
            let reversed = b == tip;
            pieces.push(LoopPiece { entity: id, reversed, span: None });
            tip = if reversed { a } else { b };
        }
        if !left.is_empty() {
            return Err("el camino no es continuo".into());
        }
        let start = if pieces[0].reversed { ends(pieces[0].entity).unwrap().1 } else { ends(pieces[0].entity).unwrap().0 };
        let world = |p: u32| s.sketch.point(p).ok().map(|q| s.plane.to_world(q));
        if let (Some(near), Some(a), Some(b)) = (near, world(start), world(tip))
            && norm(sub(b, near)) < norm(sub(a, near))
        {
            pieces.reverse();
            for p in &mut pieces {
                p.reversed = !p.reversed;
            }
        }
        let curves = loop_curves(&s.sketch, &s.plane, &Loop { pieces, polygon: Vec::new(), area: 0.0 })?;
        Shape::wire(&curves).map_err(err)
    }

    /// Alambres de las curvas de un sketch (vacío = todas las que no son de
    /// construcción): cada curva cerrada sola, y las abiertas encadenadas por
    /// sus extremos (cada cadena, un alambre).
    fn curve_wires(&self, sketch: FeatureId, entities: &[u32]) -> R<Vec<Shape>> {
        let s = self.ev.sketches.get(&sketch).ok_or("el sketch no está calculado")?;
        let ends = |id: u32| -> Option<(u32, u32)> { s.sketch.entity(id).ok()?.geometry.ends() };
        let closed = |id: u32| s.sketch.entity(id).is_ok_and(|e| e.geometry.is_closed());
        let ids: Vec<u32> = if entities.is_empty() {
            s.sketch.entities.iter().filter(|e| !e.construction && (ends(e.id).is_some() || closed(e.id))).map(|e| e.id).collect()
        } else {
            entities.to_vec()
        };
        if ids.is_empty() {
            return Err("el sketch no tiene curvas".into());
        }
        let mut chains: Vec<Vec<LoopPiece>> = Vec::new();
        let mut left: Vec<(u32, (u32, u32))> = Vec::new();
        for &id in &ids {
            if closed(id) {
                chains.push(vec![LoopPiece { entity: id, reversed: false, span: None }]);
            } else {
                left.push((id, ends(id).ok_or("las curvas tienen que ser líneas, arcos, círculos, elipses o splines")?));
            }
        }
        let degree = |p: u32, l: &[(u32, (u32, u32))]| l.iter().filter(|(_, (a, b))| *a == p || *b == p).count();
        while !left.is_empty() {
            // Desde un extremo suelto si lo hay (si no, la cadena es un lazo)
            let first = left.iter().position(|(_, (a, b))| degree(*a, &left) == 1 || degree(*b, &left) == 1).unwrap_or(0);
            let (id, (a, b)) = left.remove(first);
            let reversed = degree(a, &left) > 0 && degree(b, &left) == 0;
            let mut pieces = vec![LoopPiece { entity: id, reversed, span: None }];
            let mut tip = if reversed { a } else { b };
            while let Some(k) = left.iter().position(|(_, (a, b))| *a == tip || *b == tip) {
                let (id, (a, b)) = left.remove(k);
                let reversed = b == tip;
                pieces.push(LoopPiece { entity: id, reversed, span: None });
                tip = if reversed { a } else { b };
            }
            chains.push(pieces);
        }
        chains
            .into_iter()
            .map(|pieces| {
                let curves = loop_curves(&s.sketch, &s.plane, &Loop { pieces, polygon: Vec::new(), area: 0.0 })?;
                Shape::wire(&curves).map_err(err)
            })
            .collect()
    }

    /// Superficies de una operación, juntas en una pieza, con un origen por cara.
    fn surface_tool(&self, id: FeatureId, mut shapes: Vec<Shape>) -> R<Tagged> {
        let shape = match shapes.len() {
            0 => return Err("no quedó ninguna superficie".into()),
            1 => shapes.pop().unwrap(),
            _ => Shape::compound(&shapes).map_err(err)?,
        };
        let tags = (0..shape.face_count()).map(|k| vec![tag(id, format!("cara:{k}"))]).collect();
        Ok(Tagged { shape, tags })
    }

    fn reference_plane(&self, def: &PlaneDef) -> R<Plane> {
        Ok(match def {
            PlaneDef::Offset { base, distance } => self.plane("base", base)?.offset(*distance),
            PlaneDef::Angle { base, axis, angle } => {
                let p = self.plane("base", base)?;
                let ax = self.axis("axis", axis)?;
                let m = cad_occt::rotation_matrix(ax, angle.to_radians());
                let dir = |v: P3| [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2]);
                let pt = |v: P3| [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2] + m[i][3]);
                Plane { origin: pt(p.origin), normal: normalize(dir(p.normal)), x_dir: normalize(dir(p.x_dir)) }
            }
            PlaneDef::Midplane { a, b } => {
                let (pa, pb) = (self.plane("a", a)?, self.plane("b", b)?);
                if dot(normalize(pa.normal), normalize(pb.normal)).abs() < 1.0 - 1e-6 {
                    return Err("los planos no son paralelos".into());
                }
                // A mitad de camino a lo largo de la normal del primero
                let n = normalize(pa.normal);
                let d = dot(sub(pb.origin, pa.origin), n);
                Plane { origin: add(pa.origin, scale(n, d / 2.0)), ..pa }
            }
            PlaneDef::ThreePoints { points } => {
                let [a, b, c] = [0, 1, 2].map(|k| self.point("points", &points[k]));
                let (a, b, c) = (a?, b?, c?);
                let n = cross(sub(b, a), sub(c, a));
                if norm(n) < 1e-9 * norm(sub(b, a)).max(1.0).powi(2) {
                    return Err("los tres puntos están alineados".into());
                }
                Plane { origin: a, normal: normalize(n), x_dir: normalize(sub(b, a)) }
            }
            PlaneDef::Scan { plane, .. } => *plane,
            PlaneDef::Picked { refs, offset, angle, flip } => self.picked_plane(refs, *offset, *angle, *flip)?.0,
        })
    }

    fn reference_axis(&self, def: &AxisDef) -> R<Axis> {
        Ok(match def {
            AxisDef::TwoPoints { a, b } => {
                let (a, b) = (self.point("a", a)?, self.point("b", b)?);
                if norm(sub(b, a)) < 1e-9 {
                    return Err("los dos puntos coinciden".into());
                }
                Axis { origin: a, dir: normalize(sub(b, a)) }
            }
            AxisDef::Edge { edge } => self.axis("edge", &AxisSpec::Edge { edge: edge.clone() })?,
            AxisDef::Face { face } => {
                let i = self.face("face", face)?;
                let info = self.body()?.face_info(i).map_err(err)?;
                info.axis.ok_or("la cara no es cilíndrica ni cónica")?
            }
            AxisDef::Planes { a, b } => {
                let (pa, pb) = (self.plane("a", a)?, self.plane("b", b)?);
                let (n1, n2) = (normalize(pa.normal), normalize(pb.normal));
                let dir = cross(n1, n2);
                let l2 = dot(dir, dir);
                if l2 < 1e-12 {
                    return Err("los planos son paralelos".into());
                }
                // Un punto de los dos: (d1 (n2 × dir) + d2 (dir × n1)) / |dir|²
                let (d1, d2) = (dot(n1, pa.origin), dot(n2, pb.origin));
                let p = scale(add(scale(cross(n2, dir), d1), scale(cross(dir, n1), d2)), 1.0 / l2);
                Axis { origin: p, dir: normalize(dir) }
            }
            AxisDef::Scan { origin, direction, .. } => {
                if norm(*direction) < 1e-12 {
                    return Err("el eje del escaneo no tiene dirección".into());
                }
                Axis { origin: *origin, dir: normalize(*direction) }
            }
            AxisDef::Picked { refs } => self.picked_axis(refs)?.0,
        })
    }

    fn feature(&mut self, f: &Feature) -> R<()> {
        match &f.kind {
            FeatureKind::Sketch { plane, offset, sketch } => {
                let x = match &sketch.x_axis {
                    Some(a) => Some(self.axis("x_axis", a)?.dir),
                    None => None,
                };
                let base = self.plane("plane", plane)?.offset(*offset);
                let plane = base.oriented(x, sketch.flip_normal);
                let mut solved = sketch.clone();
                if !solved.uses.is_empty() {
                    self.project_uses(&plane, &mut solved);
                }
                self.pierce(&plane, &mut solved);
                // Resolver y buscar regiones solo lee el sketch (ya con lo proyectado)
                let key = {
                    use std::hash::Hasher;
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    serde_json::to_writer(HashSink(&mut h), &solved).ok().map(|_| h.finish())
                };
                let memo = key.and_then(|k| self.sketch_memo.borrow().get(&k).cloned());
                let (solved, report, regions) = match memo {
                    Some(hit) => hit,
                    None => {
                        let report = solved.solve().map_err(err)?;
                        let regions = find_regions(&solved).map_err(err)?;
                        if let Some(k) = key {
                            let mut memo = self.sketch_memo.borrow_mut();
                            if memo.len() >= SKETCH_MEMO_MAX {
                                memo.clear();
                            }
                            memo.insert(k, (solved.clone(), report.clone(), regions.clone()));
                        }
                        (solved, report, regions)
                    }
                };
                self.ev.sketches.insert(f.id, SketchResult { plane, base: Some(base), sketch: solved, report, regions });
                Ok(())
            }
            FeatureKind::Sketch3d { sketch } => self.sketch3d(f.id, sketch),
            FeatureKind::SurfaceSketch { face, sketch } => self.surface_sketch(f.id, face, sketch),
            FeatureKind::Extrude(e) => {
                let tool = self.extrude(f.id, e)?;
                self.ev.tools.insert(f.id, (tool.clone(), e.op));
                self.apply(f.id, tool, e.op)
            }
            FeatureKind::Revolve(r) => {
                let axis = self.axis("axis", &r.axis)?;
                self.check_revolve_profile(r.sketch, &r.regions, axis, r.thin)?;
                let (faces, entities, samples) = self.profile(r.sketch, &r.regions)?;
                let faces = thin_faces(faces, r.thin, |m| self.warn(m))?;
                // Desde dónde (`start`, girando el perfil antes) y cuánto en total
                let angle = r.angle.to_radians();
                let mut sheet = None;
                let (start, angle) = match &r.extent {
                    RevolveExtent::One => (0.0, angle),
                    RevolveExtent::Symmetric => (-angle / 2.0, angle),
                    // `second` va hacia el lado contrario al de `angle`
                    RevolveExtent::TwoAngles { second } => {
                        let s = second.to_radians() * if angle < 0.0 { -1.0 } else { 1.0 };
                        (-s, angle + s)
                    }
                    RevolveExtent::UpToFace { face } => {
                        // Casi una vuelta (que quede tapa al final), partida por la cara extendida
                        let i = self.face("extent", face)?;
                        let fs = self.body()?.face_shape(i).map_err(err)?;
                        sheet = Some(fs.extend_face(self.diag()).map_err(err)?);
                        (0.0, 350f64.to_radians() * if angle < 0.0 { -1.0 } else { 1.0 })
                    }
                };
                if angle.abs() < 1e-9 {
                    return Err("ángulo cero".into());
                }
                if angle.abs() > 2.0 * std::f64::consts::PI + 1e-9 {
                    return Err(match r.extent {
                        RevolveExtent::TwoAngles { .. } => "entre los dos ángulos pasan de 360°",
                        _ => "el ángulo pasa de 360°",
                    }
                    .into());
                }
                let solids = faces
                    .iter()
                    .map(|fc| if start != 0.0 { fc.rotate(axis, start).and_then(|g| g.revolve(axis, angle)) } else { fc.revolve(axis, angle) })
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                let shape = fuse(solids)?;
                let shape = match &sheet {
                    Some(s) => {
                        let plane = self.ev.sketches.get(&r.sketch).ok_or("el sketch no está calculado")?.plane;
                        until_sheet(&shape, s, plane.origin, plane.normal)?
                    }
                    None => shape,
                };
                let mut tags = vec![Vec::new(); shape.face_count()];
                let rot = |p: P3, a: f64| {
                    let m = cad_occt::rotation_matrix(axis, a);
                    [0, 1, 2].map(|i| m[i][0] * p[0] + m[i][1] * p[1] + m[i][2] * p[2] + m[i][3])
                };
                // Lateral de cada entidad: su punto medio girado a la mitad del
                // ángulo (delgada: a cada lado del contorno)
                let half = r.thin.map_or(0.0, |t| t / 2.0);
                let sides: &[f64] = if half > 0.0 { &[half, -half] } else { &[0.0] };
                for (id, p, nrm) in &entities {
                    for &o in sides {
                        mark(&shape, &mut tags, rot(add(*p, scale(*nrm, o)), start + angle / 2.0), tag(f.id, format!("lado:{id}")));
                    }
                }
                if angle.abs() < 2.0 * std::f64::consts::PI - 1e-9 {
                    for p in &samples {
                        mark(&shape, &mut tags, rot(*p, start), tag(f.id, "inicio"));
                        if sheet.is_none() {
                            mark(&shape, &mut tags, rot(*p, start + angle), tag(f.id, "fin"));
                        }
                    }
                }
                // Hasta una cara: la tapa del final es lo que quedó sobre ella
                if let Some(sh) = &sheet {
                    let tol = self.diag() * 1e-6;
                    for (i, slot) in tags.iter_mut().enumerate() {
                        if let Ok(info) = shape.face_info(i)
                            && sh.closest_face(info.point, None, 0.0).is_some_and(|(_, d)| d <= tol)
                            && !slot.iter().any(|t| t.name == "inicio")
                        {
                            slot.push(tag(f.id, "fin"));
                        }
                    }
                }
                // Delgada: las paredes corridas no siempre caen en los puntos de arriba
                for (i, slot) in tags.iter_mut().enumerate() {
                    if slot.is_empty() {
                        slot.push(tag(f.id, format!("cara:{i}")));
                    }
                }
                // Arco del ángulo, a la altura del perfil
                if !entities.is_empty() {
                    let n = entities.len() as f64;
                    let near = entities.iter().fold([0.0; 3], |a, (_, p, _)| add(a, scale(*p, 1.0 / n)));
                    let (tip, kind) = match &r.extent {
                        RevolveExtent::One => (r.angle, HandleKind::Blind),
                        RevolveExtent::Symmetric => (r.angle / 2.0, HandleKind::Symmetric),
                        RevolveExtent::TwoAngles { .. } => (r.angle, HandleKind::TwoSides),
                        RevolveExtent::UpToFace { .. } => (angle.to_degrees(), HandleKind::Fixed),
                    };
                    if let Some(h) = self.arc_handle(axis, near, tip, kind) {
                        self.set_handle(h);
                    }
                }
                let tool = Tagged { shape, tags };
                self.ev.tools.insert(f.id, (tool.clone(), r.op));
                self.apply(f.id, tool, r.op)
            }
            FeatureKind::Primitive(p) => {
                // Apoyada en un eje (la normal de la piel): el marco sale de él
                let placed;
                let p = if let Some(on) = &p.on {
                    let a = self.axis("on", on)?;
                    let z = normalize(a.dir);
                    let x0 = default_x(z);
                    let (sa, ca) = p.origin[0].to_radians().sin_cos();
                    let x = add(scale(x0, ca), scale(cross(z, x0), sa));
                    placed = Primitive { origin: add(a.origin, scale(z, p.origin[2])), z, x, on: None, ..p.clone() };
                    &placed
                } else {
                    p
                };
                let (frame, shape, threading) = self.place_standard(p)?;
                let tool = match &shape {
                    PrimitiveShape::Box { dx, dy, dz, centered, centered_z } => {
                        let (dx, dy, dz, centered, centered_z) = (*dx, *dy, *dz, *centered, *centered_z);
                        let frame = if centered { box_centered(frame, dx, dy) } else { frame };
                        let frame = if centered_z { Frame { origin: sub(frame.origin, scale(normalize(frame.z), dz / 2.0)), ..frame } } else { frame };
                        Shape::make_box(frame, dx, dy, dz)
                    }
                    PrimitiveShape::Cylinder { radius, height } => Shape::cylinder(frame, *radius, *height),
                    PrimitiveShape::Cone { r1, r2, height } => Shape::cone(frame, *r1, *r2, *height),
                    PrimitiveShape::Sphere { radius } => Shape::sphere(p.origin, *radius),
                    PrimitiveShape::Torus { major, minor } => Shape::torus(frame, *major, *minor),
                    PrimitiveShape::Bolt { size, length, head, modeled } => {
                        Ok(crate::standard::bolt_with(frame, size, *length, *head, modeled.then_some(threading))?)
                    }
                    PrimitiveShape::Nut { size, modeled } => match self.comp_all() {
                        Some(t) => Ok(crate::standard::nut_fitted(frame, size, modeled.then_some(threading), t.fit_clearance(pinocchio_print3d::Fit::Normal), t.hole_comp)?),
                        None => Ok(crate::standard::nut_with(frame, size, modeled.then_some(threading))?),
                    },
                    PrimitiveShape::Washer { size } => Ok(crate::standard::washer_fitted(frame, size, self.comp_all().map_or(0.0, |t| t.hole_comp))?),
                    PrimitiveShape::Gear(g) => Ok(crate::gear_part::gear(frame, g)?),
                    PrimitiveShape::Library(l) => Ok(crate::library::build(frame, l)?),
                }
                .map_err(err)?;
                let mut tags = primitive_tags(f.id, p, &tool);
                if let PrimitiveShape::Gear(g) = &shape
                    && let Ok(classes) = tool.face_classes()
                {
                    // Caras con nombre de función (agujero, flanco…) en vez de por índice
                    tags = crate::gear_part::face_roles(frame, g, &classes).into_iter().map(|n| vec![tag(f.id, n)]).collect();
                }
                let tool = Tagged { tags, shape: tool };
                self.ev.tools.insert(f.id, (tool.clone(), p.op));
                self.apply(f.id, tool, p.op)?;
                self.ev.threads.extend(standard_thread(f.id, &shape, frame, threading, p.link));
                if let PrimitiveShape::Gear(g) = &shape {
                    let pitch_radius = g.effective_spec().circles().map(|c| c.pitch).unwrap_or(0.0);
                    let center_distance = if g.link.is_some() { self.mesh_distance.take() } else { 0.0 };
                    self.ev.gears.push(crate::gear_part::GearAxis { feature: f.id, part: g.clone(), origin: frame.origin, z: frame.z, x: frame.x, pitch_radius, center_distance });
                }
                Ok(())
            }
            FeatureKind::Import { format: ImportFormat::Mesh, data, op, .. } => {
                use std::hash::{Hash, Hasher};
                let (vertices, triangles) = crate::feature::read_mesh_import(data)?;
                let mut h = std::collections::hash_map::DefaultHasher::new();
                data.hash(&mut h);
                let mesh = ScanBodyMesh { hash: h.finish(), data: std::sync::Arc::new((vertices, triangles)), error: None };
                let tool = scan_solid(Some(&mesh)).map_err(|_| "la malla importada no cierra como sólido".to_string())?;
                let tags = (0..tool.face_count()).map(|i| vec![tag(f.id, format!("cara:{i}"))]).collect();
                let tool = Tagged { shape: tool, tags };
                self.ev.tools.insert(f.id, (tool.clone(), *op));
                // Sigue como malla: sus booleanas, por triángulos
                self.apply_mesh(f.id, tool, Some(mesh.data.clone()), *op)
            }
            FeatureKind::Import { format, data, op, .. } => {
                let tool = match format {
                    ImportFormat::Mesh => unreachable!("arriba"),
                    ImportFormat::Step => Shape::from_step(data),
                    ImportFormat::Brep => Shape::from_brep(data),
                    ImportFormat::Iges => Shape::from_iges(data).map(|(shape, info)| {
                        if info.solids > 0 && info.open_surfaces > 0 {
                            self.warn(format!("{} superficies abiertas del IGES quedaron fuera", info.open_surfaces));
                        } else if info.solids == 0 && info.free_edges > 0 {
                            self.warn(format!("el IGES no cierra un volumen: {} bordes abiertos", info.free_edges));
                        }
                        shape
                    }),
                }
                .map_err(err)?;
                if tool.face_count() == 0 {
                    return Err("el archivo no tiene caras (es un dibujo: ábrelo en un sketch)".into());
                }
                let tags = (0..tool.face_count()).map(|i| vec![tag(f.id, format!("cara:{i}"))]).collect();
                let tool = Tagged { shape: tool, tags };
                self.ev.tools.insert(f.id, (tool.clone(), *op));
                // Un ensamble (varios sólidos) que no se une a nada: una pieza por sólido
                let alone = match op {
                    BodyOp::New => true,
                    BodyOp::Join => self.targets(&tool.shape)?.is_empty(),
                    _ => false,
                };
                if alone && let Some(pieces) = split_solids(&tool) {
                    for p in pieces {
                        self.new_part(f.id, p);
                    }
                    self.sync();
                    return Ok(());
                }
                self.apply(f.id, tool, *op)
            }
            FeatureKind::Derived(d) => {
                let src = &d.source;
                if let Some(e) = &src.error {
                    return Err(e.clone());
                }
                for &k in &src.missing {
                    self.miss("parts", k);
                }
                if !src.missing.is_empty() {
                    self.warn(format!("el original ya no tiene {} de {} piezas", src.missing.len(), d.parts.len()));
                }
                if src.parts.is_empty() {
                    return Err("el original no tiene piezas".into());
                }
                // Los orígenes de las caras siguen a los del original (con su operación en el nombre)
                let tools: Vec<Tagged> = src
                    .parts
                    .iter()
                    .map(|(_, shape, tags)| {
                        let shape = match d.placement {
                            Some(m) => shape.transform(m).map_err(err)?,
                            None => shape.clone(),
                        };
                        Ok(Tagged { shape, tags: tags.iter().map(|ts| ts.iter().map(|t| tag(f.id, format!("{}/{}", t.feature.0, t.name))).collect()).collect() })
                    })
                    .collect::<R<_>>()?;
                // De contexto: aparte, solo para referencia
                if d.op == BodyOp::New || d.context.is_some() {
                    for t in tools {
                        self.new_part(f.id, t);
                        if d.context.is_some()
                            && let Some(p) = self.ev.parts.last()
                        {
                            self.ev.context.push(p.id);
                        }
                    }
                    self.sync();
                    return Ok(());
                }
                let tool = if tools.len() == 1 {
                    tools.into_iter().next().unwrap()
                } else {
                    let shapes: Vec<Shape> = tools.iter().map(|t| t.shape.clone()).collect();
                    Tagged { shape: Shape::compound(&shapes).map_err(err)?, tags: tools.into_iter().flat_map(|t| t.tags).collect() }
                };
                self.ev.tools.insert(f.id, (tool.clone(), d.op));
                self.apply(f.id, tool, d.op)
            }
            FeatureKind::ScanBody(b) => {
                let tool = scan_solid(b.mesh.as_ref())?;
                // Todas sus caras son piel: entre ellas se elige por cercanía
                let tags = vec![vec![tag(f.id, "piel")]; tool.face_count()];
                let mut tool = Tagged { shape: tool, tags };
                // El escaneo entero va como malla: sus booleanas, por triángulos
                let mut mesh = b.mesh.as_ref().map(|m| m.data.clone());
                if let Some(p) = &b.paint {
                    tool = self.scan_paint(f.id, tool, p, b.offset.abs() + b.thickness.abs())?;
                    mesh = None;
                } else if let Some(r) = &b.region {
                    tool = self.scan_patch(f.id, tool, r)?;
                    mesh = None;
                }
                self.ev.tools.insert(f.id, (tool.clone(), b.op));
                self.apply_mesh(f.id, tool, mesh, b.op)
            }
            FeatureKind::Relief(r) => {
                let (tool, mesh) = self.relief(f.id, r)?;
                self.ev.tools.insert(f.id, (tool.clone(), r.op));
                // Sobre un escaneo sale de booleanas de mallas: sigue como malla
                match mesh {
                    Some(m) => self.apply_mesh(f.id, tool, Some(m), r.op),
                    None => self.apply(f.id, tool, r.op),
                }
            }
            FeatureKind::ScanSurface(sf) => {
                if sf.boundary.len() < 6 {
                    return Err("la superficie libre no tiene borde (¿hay un escaneo y una zona con borde?)".into());
                }
                // Borde: polilínea cerrada (una spline se pasaría en las esquinas)
                let ring = |pts: &[P3]| -> R<Shape> {
                    let n = pts.len();
                    let lines: Vec<Curve> = (0..n).map(|k| Curve::Line(pts[k], pts[(k + 1) % n])).collect();
                    Shape::wire(&lines).map_err(err)
                };
                let wire = ring(&sf.boundary)?;
                // Por la grilla de la piel si la hay; si falla, el relleno
                let face = match &sf.grid {
                    Some(g) => Shape::grid_face(&g.points, g.rows, g.cols, g.tol, &sf.boundary).or_else(|_| Shape::fill(&[(wire.clone(), None)], &sf.interior)),
                    None => Shape::fill(&[(wire.clone(), None)], &sf.interior),
                }
                .map_err(err)?;
                let shape = if let Some(plane) = &sf.close_plane {
                    let n = normalize(plane.normal);
                    let flat: Vec<P3> = sf.boundary.iter().map(|p| sub(*p, scale(n, dot(sub(*p, plane.origin), n)))).collect();
                    let floor = ring(&flat)?;
                    let side = Shape::loft(&[wire.clone(), floor.clone()], false, true).map_err(err)?;
                    let base = Shape::fill(&[(floor, None)], &[]).map_err(err)?;
                    let size = sf.boundary.iter().fold(0.0f64, |m, p| m.max(norm(sub(*p, sf.boundary[0]))));
                    Shape::sew(&[face, side, base], (size * 1e-3).max(0.02), true).map_err(err)?
                } else if sf.thickness != 0.0 {
                    face.thicken(sf.thickness).map_err(err)?
                } else {
                    face
                };
                let tags = (0..shape.face_count()).map(|k| vec![tag(f.id, format!("cara:{k}"))]).collect();
                self.apply(f.id, Tagged { shape, tags }, sf.op)
            }
            FeatureKind::Fillet { edges, radius, radius2, points } => {
                if edges.is_empty() {
                    return Err("elegir al menos una arista".into());
                }
                let idx = self.edges("edges", edges)?;
                self.edge_handle(idx[0], *radius);
                let groups = self.by_part(&idx, true);
                let end = radius2.unwrap_or(*radius);
                if points.is_empty() {
                    return self.per_part(groups, |s, e| s.fillet_variable(e, *radius, end), |k| Some(tag(f.id, format!("redondeo:{k}"))));
                }
                // Por puntos: los extremos y los del medio, en orden a lo largo de la arista
                if points.iter().any(|p| !(p.at > 0.0 && p.at < 1.0) || p.radius <= 0.0) {
                    return Err("cada punto va entre el comienzo y el final de la arista (0 a 1), con radio positivo".into());
                }
                let mut law: Vec<(f64, f64)> = vec![(0.0, *radius)];
                law.extend(points.iter().map(|p| (p.at, p.radius)));
                law.push((1.0, end));
                law.sort_by(|a, b| a.0.total_cmp(&b.0));
                if law.windows(2).any(|w| w[1].0 - w[0].0 < 1e-6) {
                    return Err("dos puntos del redondeo en el mismo lugar".into());
                }
                self.per_part(groups, |s, e| s.fillet_points(e, &law), |k| Some(tag(f.id, format!("redondeo:{k}"))))
            }
            FeatureKind::Chamfer { edges, distance, second } => {
                if edges.is_empty() {
                    return Err("elegir al menos una arista".into());
                }
                let idx = self.edges("edges", edges)?;
                self.edge_handle(idx[0], *distance);
                let groups = self.by_part(&idx, true);
                let second = *second;
                self.per_part(
                    groups,
                    |s, e| match second {
                        None => s.chamfer(e, *distance),
                        Some(ChamferSecond::Distance { distance: d2, flip }) => s.chamfer_two(e, *distance, d2, flip),
                        Some(ChamferSecond::Angle { degrees, flip }) => s.chamfer_angle(e, *distance, degrees, flip),
                    },
                    |k| Some(tag(f.id, format!("chaflan:{k}"))),
                )
            }
            FeatureKind::Shell { faces, thickness, overrides } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara para abrir".into());
                }
                let idx = self.faces("faces", faces)?;
                self.face_handle(idx[0], thickness.abs(), true);
                // Solo las piezas de las caras elegidas
                let groups = self.by_part(&idx, false);
                if overrides.is_empty() {
                    return self.per_part(groups, |s, fs| s.shell(fs, -thickness.abs()), |_| None);
                }
                if overrides.iter().any(|o| o.thickness.abs() < 1e-9) {
                    return Err("cada cara con su espesor necesita uno mayor que cero".into());
                }
                // Las caras con otro espesor, con su índice dentro de su pieza
                let mut special: Vec<(usize, usize, f64)> = Vec::new();
                for (k, o) in overrides.iter().enumerate() {
                    let g = self.ev.resolve_face(&o.face).inspect_err(|_| self.miss("overrides", k))?;
                    for (p, local) in self.by_part(&[g], false) {
                        special.push((p, local[0], -o.thickness.abs()));
                    }
                }
                // Pieza por pieza (de atrás para adelante, como `per_part`), cada una con sus caras especiales
                let mut work = groups;
                work.sort_by(|a, b| b.0.cmp(&a.0));
                for (pi, local) in work {
                    let ov: Vec<(usize, f64)> = special.iter().filter(|x| x.0 == pi).map(|x| (x.1, x.2)).collect();
                    let part = self.ev.parts[pi].shape.clone();
                    let (new, h) = with_history(|| part.shell_faces(&local, -thickness.abs(), &ov)).map_err(err)?;
                    self.replace_part(pi, new, &h, |_| None);
                }
                self.sync();
                Ok(())
            }
            FeatureKind::DeleteFace { faces } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                let idx = self.faces("faces", faces)?;
                let groups = self.by_part(&idx, false);
                self.per_part(groups, |s, fs| s.remove_faces(fs), |_| None)
            }
            FeatureKind::Draft { faces, neutral, angle } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                let idx = self.faces("faces", faces)?;
                let p = self.plane("neutral", neutral)?;
                let groups = self.by_part(&idx, false);
                self.per_part(groups, |s, fs| s.draft(fs, p.normal, angle.to_radians(), p.origin, p.normal), |_| None)
            }
            FeatureKind::Pattern { features, pattern, skip, vary } => {
                // Dónde está lo que se copia: el centro de la primera operación (o del sólido)
                let seed = match features.first() {
                    Some(id) => self.tool(*id)?.0.shape.bbox().map_err(err)?,
                    None => self.body()?.bbox().map_err(err)?,
                };
                let seed = scale(add(seed.bbox_min, seed.bbox_max), 0.5);
                // Flechas de la separación del patrón lineal (y de la segunda
                // dirección) y arco del ángulo del circular, desde lo que se repite
                match pattern {
                    PatternKind::Linear { direction, spacing, second, .. } if norm(*direction) > 1e-12 => {
                        let mut hs = vec![Handle::arrow(seed, normalize(*direction), *spacing, false, HandleKind::Blind)];
                        if let Some(sd) = second.as_ref().filter(|sd| norm(sd.direction) > 1e-12) {
                            hs.push(Handle { slot: 1, ..Handle::arrow(seed, normalize(sd.direction), sd.spacing, false, HandleKind::Blind) });
                        }
                        *self.handles.borrow_mut() = hs;
                    }
                    PatternKind::Circular { axis, angle, .. } => {
                        if let Some(h) = self.axis("axis", axis).ok().and_then(|ax| self.arc_handle(ax, seed, *angle, HandleKind::Blind)) {
                            self.set_handle(h);
                        }
                    }
                    _ => {}
                }
                // Las omitidas no se hacen; las demás conservan su número (y sus nombres)
                let mut transforms: Vec<(usize, ShapeFn)> =
                    self.pattern_transforms(pattern, seed)?.into_iter().enumerate().filter(|(k, _)| !skip.contains(&(*k as u32 + 1))).collect();
                // Variable: antes de moverla, la copia k crece alrededor del centro de la original
                if let Some(v) = vary.filter(|v| v.scale != 0.0) {
                    let dir = v.axis.filter(|a| norm(*a) > 1e-12).map(normalize);
                    for (k, t) in transforms.iter_mut() {
                        let f = 1.0 + v.scale / 100.0 * (*k as f64 + 1.0);
                        if f < 0.01 {
                            return Err(format!("la copia {} quedaría con tamaño {:.0}% o menos: el cambio por copia es demasiado grande", *k + 1, f.max(0.0) * 100.0));
                        }
                        // M = f·I (o f solo a lo largo de `dir`); el centro queda en su lugar
                        let mut m = [[0.0; 4]; 3];
                        for i in 0..3 {
                            for j in 0..3 {
                                let along = dir.map_or(if i == j { 1.0 } else { 0.0 }, |d| d[i] * d[j]);
                                let id = if i == j { 1.0 } else { 0.0 };
                                m[i][j] = if dir.is_some() { id + (f - 1.0) * along } else { f * id };
                            }
                        }
                        for i in 0..3 {
                            m[i][3] = seed[i] - (0..3).map(|j| m[i][j] * seed[j]).sum::<f64>();
                        }
                        let inner = std::mem::replace(t, Box::new(|s: &Shape| Ok(s.clone())));
                        *t = Box::new(move |s: &Shape| inner(&s.transform(m).map_err(err)?));
                    }
                }
                if transforms.is_empty() {
                    return Ok(());
                }
                let copies_of = |src: &Tagged| -> R<Vec<Tagged>> {
                    transforms
                        .iter()
                        .map(|(k, t)| {
                            let (shape, h) = with_history(|| t(&src.shape).map_err(occt_err)).map_err(err)?;
                            let tags = suffixed(&src.tags, &h, shape.face_count(), &format!("#{}", k + 1));
                            Ok(Tagged { shape, tags })
                        })
                        .collect()
                };
                if features.is_empty() {
                    // Todo el sólido: cada pieza con sus copias
                    self.body()?;
                    for i in 0..self.ev.parts.len() {
                        let part = Tagged { shape: self.ev.parts[i].shape.clone(), tags: self.ev.parts[i].tags.clone() };
                        let mut all = vec![part.clone()];
                        all.extend(copies_of(&part)?);
                        let fused = fuse_tagged(all)?;
                        self.ev.parts[i].shape = fused.shape;
                        self.ev.parts[i].mesh = None;
                        self.ev.parts[i].tags = fused.tags;
                    }
                    self.sync();
                    return Ok(());
                }
                // Lo repetido entero (originales y copias) queda como herramienta de este
                // patrón: otro patrón puede repetirlo como un bloque
                let mut block: Vec<Tagged> = Vec::new();
                let mut block_op = None;
                for id in features {
                    let (tool, op) = self.tool(*id)?;
                    let copies = fuse_tagged(copies_of(&tool)?)?;
                    if block_op.is_none_or(|b| b == op) {
                        block_op = Some(op);
                        block.push(tool);
                        block.push(copies.clone());
                    }
                    self.apply(f.id, copies, op)?;
                }
                if let Some(op) = block_op {
                    self.ev.tools.insert(f.id, (fuse_tagged(block)?, op));
                }
                Ok(())
            }
            FeatureKind::Mirror { features, plane, op: mirror_op } => {
                let p = self.plane("plane", plane)?;
                let mirrored = |src: &Tagged| -> R<Tagged> {
                    let (shape, h) = with_history(|| src.shape.mirror(p.origin, p.normal)).map_err(err)?;
                    let tags = suffixed(&src.tags, &h, shape.face_count(), "#espejo");
                    Ok(Tagged { shape, tags })
                };
                if features.is_empty() {
                    // Todo el sólido: cada pieza con su reflejo
                    self.body()?;
                    for i in 0..self.ev.parts.len() {
                        let part = Tagged { shape: self.ev.parts[i].shape.clone(), tags: self.ev.parts[i].tags.clone() };
                        let m = mirrored(&part)?;
                        if *mirror_op == BodyOp::New {
                            self.new_part(f.id, m);
                            continue;
                        }
                        let fused = fuse_tagged(vec![part, m])?;
                        self.ev.parts[i].shape = fused.shape;
                        self.ev.parts[i].mesh = None;
                        self.ev.parts[i].tags = fused.tags;
                    }
                    self.sync();
                    return Ok(());
                }
                for id in features {
                    let (tool, op) = self.tool(*id)?;
                    let m = mirrored(&tool)?;
                    self.apply(f.id, m, if *mirror_op == BodyOp::New { BodyOp::New } else { op })?;
                }
                Ok(())
            }
            FeatureKind::Boolean { op, targets, tools, keep_tools } => self.boolean(f.id, *op, targets, tools, *keep_tools),
            FeatureKind::Sweep(sw) => {
                let (faces, samples, spine) = match sw.circle {
                    // Circular: el círculo al comienzo del camino, perpendicular a él
                    Some(r) => {
                        if r <= 0.0 {
                            return Err("el radio tiene que ser mayor que cero".into());
                        }
                        let spine = self.path_wire(&sw.path, None)?;
                        let (p0, t0) = spine.sample_curve(2).map_err(err)?[0];
                        let face = Shape::face(&[vec![Curve::Circle { center: p0, normal: normalize(t0), radius: r }]]).map_err(err)?;
                        (vec![face], vec![p0], spine)
                    }
                    None => {
                        let (faces, _, samples) = self.profile(sw.sketch, &sw.regions)?;
                        let spine = self.path_wire(&sw.path, samples.first().copied())?;
                        (faces, samples, spine)
                    }
                };
                let faces = thin_faces(faces, sw.thin, |m| self.warn(m))?;
                let mode = sw.orient.code();
                let guide = sw.guide.as_ref().map(|g| self.path_wire(g, None)).transpose()?;
                if guide.is_some() && sw.thin.is_some() {
                    return Err("el barrido con curva guía todavía no va delgado".into());
                }
                let twist = sw.twist.filter(|t| t.abs() > 1e-9);
                if twist.is_some() && guide.is_some() {
                    return Err("con curva guía el giro lo da la guía: sacar la torsión".into());
                }
                if twist.is_some() && mode != 0 {
                    self.warn("con torsión el perfil sigue el camino sin retorcerse: la orientación elegida no cuenta".into());
                }
                // Con guía se siguen contornos sueltos: los huecos se restan aparte
                let holes: Vec<Vec<Shape>> = match (&guide, sw.circle) {
                    (Some(_), None) => self.profile_loops(sw.sketch, &sw.regions)?.into_iter().map(|(_, h)| h).collect(),
                    _ => Vec::new(),
                };
                let solids = faces
                    .iter()
                    .enumerate()
                    .map(|(k, fc)| match &guide {
                        // Con guía: el perfil gira y se escala para seguirla
                        Some(g) => {
                            let mut s = Shape::loft_along(std::slice::from_ref(fc), &spine, Some(g), true)?;
                            for h in holes.get(k).into_iter().flatten() {
                                s = s.cut(&Shape::loft_along(std::slice::from_ref(h), &spine, Some(g), true)?)?;
                            }
                            Ok(s)
                        }
                        // Con torsión: gira parejo alrededor del camino
                        None if twist.is_some() => fc.sweep_twisted(&spine, twist.unwrap_or(0.0).to_radians(), true),
                        None if mode == 0 => fc.sweep(&spine),
                        None => fc.sweep_with(&spine, mode, true),
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                let shape = fuse(solids)?;
                // La tapa del perfil; el resto por su número (no hay más origen estable)
                let mut tags = vec![Vec::new(); shape.face_count()];
                for p in &samples {
                    mark(&shape, &mut tags, *p, tag(f.id, "inicio"));
                }
                // La tapa del final: donde termina el camino (si pasa por el perfil);
                // con el camino cerrado no hay tapas
                if let Ok(ends) = spine.sample_curve(2)
                    && let [(a, _), (b, _)] = ends[..]
                    && norm(sub(a, b)) > self.diag() * 1e-6
                {
                    mark(&shape, &mut tags, b, tag(f.id, "fin"));
                }
                for (i, slot) in tags.iter_mut().enumerate() {
                    if slot.is_empty() {
                        slot.push(tag(f.id, format!("cara:{i}")));
                    }
                }
                let tool = Tagged { shape, tags };
                self.ev.tools.insert(f.id, (tool.clone(), sw.op));
                self.apply(f.id, tool, sw.op)
            }
            FeatureKind::Helix { axis, radius, pitch, turns, left, radius2, flat, pitch2, end_turns, end_pitch } => {
                let ax = self.axis("axis", axis)?;
                let ax = Axis { origin: ax.origin, dir: normalize(ax.dir) };
                let r2 = radius2.unwrap_or(*radius);
                let wire = if *flat {
                    // Espiral plana: spline por puntos de la curva (32 por vuelta)
                    if *turns <= 0.0 {
                        return Err("las vueltas tienen que ser más que cero".into());
                    }
                    if *radius < 0.0 || r2 < 0.0 || radius.max(r2) <= 0.0 {
                        return Err("los radios no pueden ser negativos (y uno tiene que ser mayor que cero)".into());
                    }
                    if (r2 - radius).abs() < 1e-9 {
                        return Err("la espiral plana necesita dos radios distintos".into());
                    }
                    helix_spline(ax, &[(*turns, 0.0)], *radius, r2, *left).map_err(err)?
                } else {
                    let parts = helix_parts(*pitch, *turns, *pitch2, *end_turns, *end_pitch)?;
                    if parts.len() == 1 && (r2 - radius).abs() < 1e-9 {
                        // Hélice simple: exacta, recta sobre el cilindro
                        Shape::helix(ax, *radius, *pitch, *turns, *left).map_err(err)?
                    } else {
                        if *radius < 0.0 || r2 < 0.0 || radius.max(r2) <= 0.0 {
                            return Err("los radios no pueden ser negativos (y uno tiene que ser mayor que cero)".into());
                        }
                        // Cónica, de paso variable o con extremos cerrados: por tramos
                        // con TKHelix (OCCT 8); sin ella (o con un radio 0), spline por puntos
                        let total: f64 = parts.iter().map(|p| p.0).sum();
                        let mut diams = vec![2.0 * radius];
                        let mut done = 0.0;
                        for (t, _) in &parts {
                            done += t;
                            diams.push(2.0 * (radius + (r2 - radius) * done / total));
                        }
                        let pitches: Vec<f64> = parts.iter().map(|p| p.1).collect();
                        let ts: Vec<f64> = parts.iter().map(|p| p.0).collect();
                        match Shape::helix_parts(ax, default_x(ax.dir), &diams, &pitches, &ts, *left) {
                            Ok(w) => w,
                            Err(_) => helix_spline(ax, &parts, *radius, r2, *left).map_err(err)?,
                        }
                    }
                };
                // Polilínea para el visor: la del teselado del alambre mismo
                let points: Vec<P3> = wire.tessellate(0.05, 0.1).map_err(err)?.edges.concat();
                self.ev.references.insert(f.id, RefGeom::Curve { points });
                self.ev.curves.insert(f.id, wire);
                Ok(())
            }
            FeatureKind::RotateFace { faces, axis, angle } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                if angle.abs() < 1e-9 {
                    return Err("ángulo cero".into());
                }
                let ax = self.axis("axis", axis)?;
                let idx = self.faces("faces", faces)?;
                let body = self.body()?.clone();
                let far = self.diag() * 4.0;
                if let Some(h) = body.face_info(idx[0]).ok().and_then(|info| self.arc_handle(ax, info.point, *angle, HandleKind::Blind)) {
                    self.set_handle(h);
                }
                let m = cad_occt::rotation_matrix(ax, angle.to_radians());
                let rot = |v: P3, w: f64| [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2] + w * m[i][3]);
                // Cada cara: la cuña entre su plano y el girado (afuera suma, adentro resta)
                let mut jobs = Vec::new();
                for &i in &idx {
                    let info = body.face_info(i).map_err(err)?;
                    if info.surface != SurfaceKind::Plane {
                        return Err("por ahora solo se giran caras planas".into());
                    }
                    let n = normalize(info.normal);
                    let (o1, n1) = (rot(info.point, 1.0), normalize(rot(n, 0.0)));
                    if dot(n, n1) < 0.2 {
                        return Err("demasiado giro: la cara quedaría casi de canto".into());
                    }
                    let fc = body.face_shape(i).map_err(err)?;
                    let grow = fc.prism(scale(n, far)).and_then(|p| p.split_keep(o1, scale(n1, -1.0))).map_err(err)?;
                    let shrink = fc.prism(scale(n, -far)).and_then(|p| p.split_keep(o1, n1)).map_err(err)?;
                    let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                    jobs.push((part, grow, shrink));
                }
                let saved = std::mem::take(&mut self.scope);
                let mut r = Ok(());
                for (k, (part, grow, shrink)) in jobs.into_iter().enumerate() {
                    self.scope = vec![part];
                    for (tool, op) in [(grow, BodyOp::Join), (shrink, BodyOp::Cut)] {
                        if tool.mass().is_ok_and(|m| m.volume > 1e-9) {
                            let tags = vec![vec![tag(f.id, format!("cara:{k}"))]; tool.face_count()];
                            r = self.apply(f.id, Tagged { shape: tool, tags }, op);
                            if r.is_err() {
                                break;
                            }
                        }
                    }
                    if r.is_err() {
                        break;
                    }
                }
                self.scope = saved;
                r
            }
            FeatureKind::VertexChamfer { vertex, distance } => {
                if *distance <= 0.0 {
                    return Err("la distancia tiene que ser mayor que cero".into());
                }
                let p = self.point("vertex", vertex)?;
                let body = self.body()?.clone();
                let tol = self.diag().max(1.0) * 1e-6;
                // Las aristas que llegan al vértice y, sobre cada una, el punto a `distance`
                let mut pts = Vec::new();
                let mut part = None;
                for (i, e) in body.edges().map_err(err)?.iter().enumerate() {
                    let other = if norm(sub(e.start, p)) < tol {
                        e.end
                    } else if norm(sub(e.end, p)) < tol {
                        e.start
                    } else {
                        continue;
                    };
                    if e.curve != cad_occt::CurveKind::Line {
                        return Err("el chaflán de vértice va con aristas rectas".into());
                    }
                    if norm(sub(other, p)) <= *distance {
                        return Err("la distancia es más larga que una de las aristas".into());
                    }
                    pts.push(add(p, scale(normalize(sub(other, p)), *distance)));
                    if part.is_none() {
                        part = self.ev.part_ranges().into_iter().find(|(_, _, es)| es.contains(&i)).map(|(id, _, _)| id);
                    }
                }
                if pts.len() != 3 {
                    return Err(format!("el vértice tiene {} aristas: el chaflán de vértice va en esquinas de tres", pts.len()));
                }
                let mut n = normalize(cross(sub(pts[1], pts[0]), sub(pts[2], pts[0])));
                if dot(sub(p, pts[0]), n) < 0.0 {
                    n = scale(n, -1.0);
                }
                // La esquina: una esfera alrededor del vértice, del lado del vértice
                let corner = Shape::sphere(p, distance * 1.5).and_then(|s| s.split_keep(pts[0], n)).map_err(err)?;
                let saved = std::mem::take(&mut self.scope);
                self.scope = part.into_iter().collect();
                let tags = vec![vec![tag(f.id, "chaflan")]; corner.face_count()];
                let r = self.apply(f.id, Tagged { shape: corner, tags }, BodyOp::Cut);
                self.scope = saved;
                r
            }
            FeatureKind::FullRound { side_a, middle, side_b } => {
                let (ia, im, ib) = (self.face("side_a", side_a)?, self.face("middle", middle)?, self.face("side_b", side_b)?);
                let body = self.body()?.clone();
                let (a, m, b) = (body.face_info(ia).map_err(err)?, body.face_info(im).map_err(err)?, body.face_info(ib).map_err(err)?);
                if [a.surface, m.surface, b.surface].iter().any(|s| *s != SurfaceKind::Plane) {
                    return Err("por ahora el redondeo completo va con caras planas".into());
                }
                let (na, nm, nb) = (normalize(a.normal), normalize(m.normal), normalize(b.normal));
                if dot(na, nb) > -0.999 {
                    return Err("las caras de los costados tienen que ser paralelas y opuestas".into());
                }
                if dot(na, nm).abs() > 1e-3 {
                    return Err("la cara del medio tiene que ser perpendicular a las de los costados".into());
                }
                let w = dot(sub(b.point, a.point), na).abs();
                let r = w / 2.0;
                // Lo que se saca: la cara del medio hacia adentro el radio; lo que queda: medio cilindro
                let fm = body.face_shape(im).map_err(err)?;
                let slab = fm.prism(scale(nm, -r)).map_err(err)?;
                let dir = normalize(cross(na, nm));
                let mid = scale(add(a.point, b.point), 0.5);
                let c0 = add(m.point, scale(na, dot(sub(mid, m.point), na)));
                let c = sub(c0, scale(nm, r));
                let fmm = fm.bbox().map_err(err)?;
                let along = (0..8).map(|k| [0, 1, 2].map(|q| if k >> q & 1 == 0 { fmm.bbox_min[q] } else { fmm.bbox_max[q] })).map(|v| dot(sub(v, c), dir));
                let (lo, hi) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), x| (l.min(x), h.max(x)));
                let cyl = Shape::cylinder(Frame { origin: add(c, scale(dir, lo)), z: dir, x: nm }, r, hi - lo).map_err(err)?;
                let round = cyl.intersect(&slab).map_err(err)?;
                let part = self.ev.part_of_face(im).ok_or("la cara no es de ninguna pieza")?;
                let saved = std::mem::take(&mut self.scope);
                self.scope = vec![part];
                let tags = |s: &Shape, t: &str| vec![vec![tag(f.id, t.to_string())]; s.face_count()];
                let mut res = self.apply(f.id, Tagged { tags: tags(&slab, "corte"), shape: slab }, BodyOp::Cut);
                if res.is_ok() {
                    res = self.apply(f.id, Tagged { tags: tags(&round, "redondeo"), shape: round }, BodyOp::Join);
                }
                self.scope = saved;
                res
            }
            FeatureKind::FaceBlend { a, b, radius, side } => {
                if a.is_empty() || b.is_empty() {
                    return Err("elegir caras de los dos lados".into());
                }
                if *radius <= 0.0 {
                    return Err("el radio tiene que ser mayor que cero".into());
                }
                let (ia, ib) = (self.faces("a", a)?, self.faces("b", b)?);
                if ia.iter().any(|i| ib.contains(i)) {
                    return Err("una misma cara no puede estar en los dos lados".into());
                }
                let (ga, gb) = (self.by_part(&ia, false), self.by_part(&ib, false));
                let (Some((pa, la)), Some((pb, lb))) = (ga.first(), gb.first()) else {
                    return Err("las caras no son de ninguna pieza".into());
                };
                if ga.len() > 1 || gb.len() > 1 || pa != pb {
                    return Err("las caras de los dos lados tienen que ser de la misma pieza".into());
                }
                let na = la.len();
                let all: Vec<usize> = la.iter().chain(lb).copied().collect();
                let side = match side {
                    BlendSide::Auto => 0,
                    BlendSide::Convex => 1,
                    BlendSide::Concave => 2,
                };
                let r = *radius;
                self.per_part(vec![(*pa, all)], |s, fs| s.face_blend(&fs[..na], &fs[na..], r, side), |_| Some(tag(f.id, "redondeo")))
            }
            FeatureKind::MoveFace { faces, distance } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                if distance.abs() < 1e-9 {
                    return Err("distancia cero".into());
                }
                let idx = self.faces("faces", faces)?;
                self.face_handle(idx[0], *distance, false);
                let body = self.body()?.clone();
                // Cada cara: el prisma que barre al moverse, sumado o restado de su pieza
                let mut jobs = Vec::new();
                for &i in &idx {
                    let info = body.face_info(i).map_err(err)?;
                    let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                    let prism = if info.surface == SurfaceKind::Plane {
                        let n = normalize(info.normal);
                        body.face_shape(i).and_then(|fc| fc.prism(scale(n, *distance))).map_err(err)?
                    } else {
                        // Curva (un agujero, un eje, una cara libre): lo que barre al correrse por su
                        // normal es la cara engrosada esa distancia (afuera suma, adentro resta). Las
                        // vecinas no se estiran: con caras a 90° (agujeros y ejes) queda justo
                        body.face_shape(i).and_then(|fc| fc.thicken(*distance)).map_err(|e| format!("no se pudo correr la cara curva: {e}"))?
                    };
                    jobs.push((part, prism, i));
                }
                let saved = std::mem::take(&mut self.scope);
                for (k, (part, prism, _)) in jobs.into_iter().enumerate() {
                    let tags = vec![vec![tag(f.id, format!("cara:{k}"))]; prism.face_count()];
                    self.scope = vec![part];
                    let op = if *distance > 0.0 { BodyOp::Join } else { BodyOp::Cut };
                    let r = self.apply(f.id, Tagged { shape: prism, tags }, op);
                    if r.is_err() {
                        self.scope = saved;
                        return r;
                    }
                }
                self.scope = saved;
                Ok(())
            }
            FeatureKind::Scale { factor, center } => {
                if factor.iter().any(|v| v.abs() < 1e-12) {
                    return Err("la escala no puede ser cero".into());
                }
                self.body()?;
                let c = self.point("center", center)?;
                let m = [
                    [factor[0], 0.0, 0.0, c[0] - factor[0] * c[0]],
                    [0.0, factor[1], 0.0, c[1] - factor[1] * c[1]],
                    [0.0, 0.0, factor[2], c[2] - factor[2] * c[2]],
                ];
                let which: Vec<usize> = if self.scope.is_empty() {
                    (0..self.ev.parts.len()).collect()
                } else {
                    self.find_parts("scope", &self.scope.clone())?
                };
                for i in which {
                    let part = self.ev.parts[i].shape.clone();
                    let (new, h) = with_history(|| part.transform(m)).map_err(err)?;
                    self.replace_part(i, new, &h, |_| None);
                }
                self.sync();
                Ok(())
            }
            FeatureKind::Transform { parts, motion, copy } => {
                self.body()?;
                let shift = |v: P3| [[1.0, 0.0, 0.0, v[0]], [0.0, 1.0, 0.0, v[1]], [0.0, 0.0, 1.0, v[2]]];
                // Con alinear, la pieza de la cara (si no se eligieron piezas)
                let mut face_part = None;
                let m = match motion {
                    Motion::Translate { vector } => {
                        if norm(*vector) < 1e-12 {
                            return Err("el desplazamiento es cero".into());
                        }
                        shift(*vector)
                    }
                    Motion::Rotate { axis, angle } => {
                        let ax = self.axis("axis", axis)?;
                        if norm(ax.dir) < 1e-12 {
                            return Err("el eje no tiene dirección".into());
                        }
                        cad_occt::rotation_matrix(ax, angle.to_radians())
                    }
                    Motion::Points { from, to } => {
                        let (a, b) = (self.point("a", from)?, self.point("b", to)?);
                        shift(sub(b, a))
                    }
                    Motion::Align { face, to, flip, offset, center } => {
                        let i = self.face("face", face)?;
                        let info = self.body()?.face_info(i).map_err(err)?;
                        if info.surface != SurfaceKind::Plane {
                            return Err("la cara a alinear tiene que ser plana".into());
                        }
                        face_part = self.ev.part_of_face(i);
                        let target = self.plane("plane", to)?;
                        let (n, t) = (normalize(info.normal), normalize(target.normal));
                        let want = if *flip { t } else { scale(t, -1.0) };
                        // Giro que lleva la normal de la cara a la buscada, alrededor del punto de la cara
                        let c = dot(n, want).clamp(-1.0, 1.0);
                        let axis = if norm(cross(n, want)) > 1e-9 {
                            normalize(cross(n, want))
                        } else {
                            // Paralelas: cualquier eje perpendicular (si son opuestas, media vuelta)
                            let a = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
                            normalize(cross(n, a))
                        };
                        let mut m = cad_occt::rotation_matrix(Axis { origin: info.point, dir: axis }, c.acos());
                        // Después, a lo largo de la normal del plano hasta apoyarla
                        let mut v = scale(t, -dot(sub(info.point, target.origin), t) + *offset);
                        // Centrado: lo que queda por mover dentro del plano de contacto
                        if let Some(c) = center {
                            let from = self.point("center", &c[0])?;
                            let to_pt = self.point("center destino", &c[1])?;
                            let moved = [0, 1, 2].map(|r| m[r][0] * from[0] + m[r][1] * from[1] + m[r][2] * from[2] + m[r][3] + v[r]);
                            let mut d = sub(to_pt, moved);
                            d = sub(d, scale(t, dot(d, t)));
                            v = add(v, d);
                        }
                        for k in 0..3 {
                            m[k][3] += v[k];
                        }
                        m
                    }
                };
                let which: Vec<usize> = match (parts.is_empty(), face_part) {
                    (true, Some(id)) => self.find_parts("face", &[id])?,
                    (true, None) => (0..self.ev.parts.len()).collect(),
                    _ => self.find_parts("parts", parts)?,
                };
                // Centro de lo que se mueve (antes de moverlo)
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for &i in &which {
                    if let Ok(m) = self.ev.parts[i].shape.bbox() {
                        for k in 0..3 {
                            lo[k] = lo[k].min(m.bbox_min[k]);
                            hi[k] = hi[k].max(m.bbox_max[k]);
                        }
                    }
                }
                if lo[0].is_finite() {
                    let center = scale(add(lo, hi), 0.5);
                    match motion {
                        Motion::Translate { vector } => {
                            let at = add(center, *vector);
                            let len = self.diag().max(1.0) * 0.2;
                            *self.handles.borrow_mut() = (0..3u8)
                                .map(|k| {
                                    let mut d = [0.0; 3];
                                    d[k as usize] = 1.0;
                                    Handle { slot: k, ..Handle::arrow(at, d, len, false, HandleKind::Move) }
                                })
                                .collect();
                        }
                        Motion::Rotate { axis, angle } => {
                            if let Some(h) = self.axis("axis", axis).ok().and_then(|ax| self.arc_handle(ax, center, *angle, HandleKind::Blind)) {
                                self.set_handle(h);
                            }
                        }
                        _ => {}
                    }
                }
                for i in which {
                    let part = self.ev.parts[i].shape.clone();
                    let (new, h) = with_history(|| part.transform(m)).map_err(err)?;
                    if *copy {
                        let tags = suffixed(&self.ev.parts[i].tags, &h, new.face_count(), "#copia");
                        self.new_part(f.id, Tagged { shape: new, tags });
                    } else {
                        self.replace_part(i, new, &h, |_| None);
                    }
                }
                self.sync();
                Ok(())
            }
            FeatureKind::Thicken { faces, thickness, op } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                let idx = self.faces("faces", faces)?;
                self.face_handle(idx[0], *thickness, false);
                let mut solids = Vec::new();
                // Las caras de una superficie, cosidas antes: así las esquinas se
                // engrosan juntas; las de un sólido, cada una
                for (p, local) in self.by_part(&idx, false) {
                    let part = &self.ev.parts[p].shape;
                    let shapes = local.iter().map(|&i| part.face_shape(i)).collect::<Result<Vec<_>, _>>().map_err(err)?;
                    if self.ev.parts[p].is_surface() && shapes.len() > 1 {
                        let shell = Shape::sew(&shapes, 1e-6, false).map_err(err)?;
                        solids.push(shell.thicken(*thickness).map_err(err)?);
                    } else {
                        for fc in shapes {
                            solids.push(fc.thicken(*thickness).map_err(err)?);
                        }
                    }
                }
                let shape = fuse(solids)?;
                let tags = (0..shape.face_count()).map(|i| vec![tag(f.id, format!("cara:{i}"))]).collect();
                let tool = Tagged { shape, tags };
                self.ev.tools.insert(f.id, (tool.clone(), *op));
                self.apply(f.id, tool, *op)
            }
            FeatureKind::Rib { sketch, thickness, flip, scan } => {
                let target = scan.as_ref().map(|r| scan_solid(r.mesh.as_ref())).transpose()?;
                let tool = self.rib_tool(f.id, *sketch, *thickness, *flip, target.as_ref())?;
                self.ev.tools.insert(f.id, (tool.clone(), BodyOp::Join));
                self.apply(f.id, tool, BodyOp::Join)
            }
            FeatureKind::ReplaceFace { faces, surface, .. } if !surface.is_empty() => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                let idx = self.faces("faces", faces)?;
                let body = self.body()?.clone();
                let far = self.diag() * 4.0;
                // La superficie de llegada: una cara extendida por sus lados (así tapa toda la cara
                // que se mueve) o varias cosidas tal cual
                let to = self.faces("surface", surface)?;
                if to.iter().any(|j| idx.contains(j)) {
                    return Err("la superficie de llegada no puede ser una de las caras que se mueven".into());
                }
                let sheet = if to.len() == 1 {
                    body.face_shape(to[0]).and_then(|fc| fc.extend_face(self.diag())).map_err(err)?
                } else {
                    let fs = to.iter().map(|&j| body.face_shape(j)).collect::<Result<Vec<_>, _>>().map_err(err)?;
                    Shape::sew(&fs, 1e-6, false).map_err(err)?
                };
                let mut jobs = Vec::new();
                for &i in &idx {
                    let info = body.face_info(i).map_err(err)?;
                    if info.surface != SurfaceKind::Plane {
                        return Err("hasta una superficie se llevan caras planas".into());
                    }
                    let n = normalize(info.normal);
                    // Hacia donde está la superficie: afuera (suma) o adentro (resta)
                    let (ahead, behind) = (sheet.ray_hit(info.point, n), sheet.ray_hit(info.point, scale(n, -1.0)));
                    let out = match (ahead, behind) {
                        (Some(a), Some(b)) => a <= b,
                        (Some(_), None) => true,
                        (None, Some(_)) => false,
                        (None, None) => return Err("la superficie no queda frente a la cara: no tiene hasta dónde llegar".into()),
                    };
                    let dir = if out { n } else { scale(n, -1.0) };
                    let prism = body.face_shape(i).and_then(|fc| fc.prism(scale(dir, far))).map_err(err)?;
                    let tool = until_sheet(&prism, &sheet, info.point, n)?;
                    let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                    jobs.push((part, tool, out));
                }
                let saved = std::mem::take(&mut self.scope);
                for (k, (part, tool, out)) in jobs.into_iter().enumerate() {
                    let tags = vec![vec![tag(f.id, format!("cara:{k}"))]; tool.face_count()];
                    self.scope = vec![part];
                    let r = self.apply(f.id, Tagged { shape: tool, tags }, if out { BodyOp::Join } else { BodyOp::Cut });
                    if r.is_err() {
                        self.scope = saved;
                        return r;
                    }
                }
                self.scope = saved;
                Ok(())
            }
            FeatureKind::ReplaceFace { faces, target, .. } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                let idx = self.faces("faces", faces)?;
                let t = self.plane("target", target)?;
                let tn = normalize(t.normal);
                let body = self.body()?.clone();
                let far = self.diag() * 4.0;
                let mut jobs = Vec::new();
                for &i in &idx {
                    let info = body.face_info(i).map_err(err)?;
                    if info.surface != SurfaceKind::Plane {
                        return Err("por ahora solo se reemplazan caras planas".into());
                    }
                    let n = normalize(info.normal);
                    let along = dot(n, tn);
                    if along.abs() < 1e-6 {
                        return Err("el plano es paralelo a la dirección de la cara: no la corta".into());
                    }
                    // Cuánto hay que moverla (en su centro) para llegar al plano
                    let d = dot(sub(t.origin, info.point), tn) / along;
                    if d.abs() < 1e-9 {
                        continue;
                    }
                    // La cara barrida de sobra hacia el plano, recortada en él (del lado de la cara)
                    let keep = if dot(sub(info.point, t.origin), tn) >= 0.0 { tn } else { scale(tn, -1.0) };
                    let prism = body
                        .face_shape(i)
                        .and_then(|fc| fc.prism(scale(n, far.copysign(d))))
                        .and_then(|p| p.split_keep(t.origin, keep))
                        .map_err(err)?;
                    let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                    jobs.push((part, prism, d > 0.0));
                }
                let saved = std::mem::take(&mut self.scope);
                for (k, (part, prism, out)) in jobs.into_iter().enumerate() {
                    let tags = vec![vec![tag(f.id, format!("cara:{k}"))]; prism.face_count()];
                    self.scope = vec![part];
                    let r = self.apply(f.id, Tagged { shape: prism, tags }, if out { BodyOp::Join } else { BodyOp::Cut });
                    if r.is_err() {
                        self.scope = saved;
                        return r;
                    }
                }
                self.scope = saved;
                Ok(())
            }
            FeatureKind::FaceToScan { faces, mesh, .. } => {
                if faces.is_empty() {
                    return Err("elegir al menos una cara".into());
                }
                let scan = scan_solid(mesh.as_ref())?;
                let idx = self.faces("faces", faces)?;
                let body = self.body()?.clone();
                let far = self.diag() * 4.0 + scan.bbox().map(|m| norm(sub(m.bbox_max, m.bbox_min))).unwrap_or(0.0) * 2.0;
                let mut jobs = Vec::new();
                for &i in &idx {
                    let info = body.face_info(i).map_err(err)?;
                    if info.surface != SurfaceKind::Plane {
                        return Err("por ahora solo se llevan caras planas".into());
                    }
                    let n = normalize(info.normal);
                    // Hacia el lado donde está el escaneo: afuera suma, adentro resta
                    let (ahead, behind) = (scan.ray_hit(info.point, n), scan.ray_hit(info.point, scale(n, -1.0)));
                    let out = match (ahead, behind) {
                        (Some(a), Some(b)) => a <= b,
                        (Some(_), None) => true,
                        (None, Some(_)) => false,
                        (None, None) => return Err("la cara no mira al escaneo".into()),
                    };
                    let dir = if out { n } else { scale(n, -1.0) };
                    let prism = body.face_shape(i).and_then(|fc| fc.prism(scale(dir, far))).map_err(err)?;
                    let piece = until_scan(&prism, &scan, info.point, dir, dir)?;
                    let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                    jobs.push((part, piece, out));
                }
                let saved = std::mem::take(&mut self.scope);
                for (k, (part, piece, out)) in jobs.into_iter().enumerate() {
                    let tags = vec![vec![tag(f.id, format!("cara:{k}"))]; piece.face_count()];
                    self.scope = vec![part];
                    let r = self.apply(f.id, Tagged { shape: piece, tags }, if out { BodyOp::Join } else { BodyOp::Cut });
                    if r.is_err() {
                        self.scope = saved;
                        return r;
                    }
                }
                self.scope = saved;
                Ok(())
            }
            FeatureKind::Thread { face, pitch, length, flip, left, clearance, link } => {
                let src = link.as_ref().map(|l| self.thread_source(l)).transpose()?;
                let (pitch, left) = match &src {
                    Some(t) => (&t.spec.pitch, &t.spec.left),
                    None => (pitch, left),
                };
                let i = self.faces("face", std::slice::from_ref(face))?[0];
                let body = self.body()?.clone();
                let info = body.face_info(i).map_err(err)?;
                let (Some(ax), Some(radius)) = (info.axis.filter(|_| info.surface == SurfaceKind::Cylinder), info.radius) else {
                    return Err("la rosca va sobre una cara cilíndrica".into());
                };
                if *pitch <= 0.0 {
                    return Err("el paso tiene que ser mayor que cero".into());
                }
                let dir = normalize(ax.dir);
                // Hasta dónde llega la cara a lo largo del eje
                let along: Vec<f64> = body.face_shape(i).and_then(|fc| fc.vertices()).map_err(err)?.iter().map(|v| dot(sub(*v, ax.origin), dir)).collect();
                let (lo, hi) = along.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &t| (a.min(t), b.max(t)));
                if !(hi > lo) {
                    return Err("no se pudo medir el largo de la cara".into());
                }
                let len = if *length > 0.0 { length.min(hi - lo) } else { hi - lo };
                let (start, dir) = if *flip { (add(ax.origin, scale(dir, hi)), scale(dir, -1.0)) } else { (add(ax.origin, scale(dir, lo)), dir) };
                // ¿Eje o agujero? La normal saliente apunta afuera del eje en un eje
                let foot = add(ax.origin, scale(normalize(ax.dir), dot(sub(info.point, ax.origin), normalize(ax.dir))));
                let outside = dot(info.normal, sub(info.point, foot)) > 0.0;
                // Las roscas interiores llevan la holgura del ajuste normal si el diseño compensa lo hueco
                let clearance = &match self.comp_all() {
                    Some(t) if !outside => clearance.max(t.fit_clearance(pinocchio_print3d::Fit::Normal)),
                    _ => *clearance,
                };
                let h = 1.082_532 * pitch / 2.0;
                let margin = (self.diag() * 1e-4).max(1e-3);
                // Un poco más allá de cada punta: con las tapas justo en el mismo
                // plano que las del cilindro la booleana fallaba sin avisar
                let from = sub(start, scale(dir, margin));
                let span = len + 2.0 * margin;
                // Diámetro nominal: el de la rosca asociada o el que da la cara
                let nominal = match &src {
                    Some(t) => t.spec.nominal,
                    None if outside => 2.0 * radius,
                    None => 2.0 * (radius + h),
                };
                if let Some(t) = &src {
                    let name = spec_name(&t.spec);
                    if !t.coaxial(from, dir) {
                        return Err(format!("la cara no está en el eje de la rosca {name}"));
                    }
                    if outside && radius < (nominal / 2.0 - h) + margin {
                        return Err(format!("el eje (Ø{:.2}) es más fino que el núcleo de la rosca {name}", 2.0 * radius));
                    }
                    if !outside && radius > nominal / 2.0 + clearance / 2.0 - margin {
                        return Err(format!("el agujero (Ø{:.2}) es más ancho que la rosca {name}", 2.0 * radius));
                    }
                }
                // La fase: la de la rosca asociada, para que calcen
                let x = match &src {
                    Some(t) => t.phase_x(from, dir),
                    None => default_x(dir),
                };
                let helix = Frame { origin: from, z: dir, x };
                let tool = if outside {
                    // Eje: se quita todo lo que no es filete. Sin holgura y con la cara
                    // justo en el diámetro mayor, la cresta queda apenas afuera (sobre
                    // la cara misma la booleana no resuelve superficies que coinciden)
                    // y la cara del cilindro hace de cresta
                    let major = nominal / 2.0 - clearance / 2.0;
                    let crest = if radius - major > 2.0 * margin { major } else { radius + margin };
                    let rod = Shape::thread(helix, major - h, crest, *pitch, span, *left).map_err(err)?;
                    let sleeve = Shape::cylinder(Frame { origin: from, z: dir, x }, radius + pitch, span).map_err(err)?;
                    sleeve.cut(&rod).map_err(err)?
                } else {
                    // Agujero: el macho talla desde el diámetro menor (más la holgura)
                    let minor = nominal / 2.0 - h + clearance / 2.0;
                    Shape::thread(helix, minor - margin, minor + h, *pitch, span, *left).map_err(err)?
                };
                let thread = ThreadAxis {
                    feature: f.id,
                    index: 0,
                    spec: ThreadSpec { nominal, pitch: *pitch, clearance: *clearance, left: *left },
                    internal: !outside,
                    modeled: true,
                    origin: from,
                    dir,
                    x,
                    mouth: start,
                    out: scale(dir, -1.0),
                    length: len,
                    blind: false,
                    placed: None,
                    link: *link,
                };
                let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                let tags = (0..tool.face_count()).map(|k| vec![tag(f.id, format!("cara:{k}"))]).collect();
                let tool = Tagged { shape: tool, tags };
                self.ev.tools.insert(f.id, (tool.clone(), BodyOp::Cut));
                let saved = std::mem::replace(&mut self.scope, vec![part]);
                let r = self.apply(f.id, tool, BodyOp::Cut);
                self.scope = saved;
                r?;
                self.ev.threads.push(thread);
                Ok(())
            }
            FeatureKind::SheetMetal { sketch, regions, thickness, radius, k_factor, flip, op } => {
                if *thickness <= 0.0 {
                    return Err("el espesor tiene que ser mayor que cero".into());
                }
                if *radius < 0.0 || !(0.0..=1.0).contains(k_factor) {
                    return Err("el radio no puede ser negativo y el factor K va de 0 a 1".into());
                }
                let e = Extrude {
                    sketch: *sketch,
                    regions: regions.clone(),
                    extent: Extent::Blind { distance: *thickness },
                    reverse: *flip,
                    op: *op,
                    draft: 0.0,
                    thin: None, direction: None, start: 0.0,
                };
                let tool = self.extrude_dir(f.id, &e, *flip)?;
                self.ev.tools.insert(f.id, (tool.clone(), *op));
                self.apply(f.id, tool, *op)
            }
            FeatureKind::FlatSolid { part } => {
                let (t, _, k) = self.sheet_params(f.id).ok_or("hace falta una chapa antes: el espesor y el factor K salen de ella")?;
                self.body()?;
                let source = match part {
                    Some(id) => self.ev.parts.iter().find(|p| p.id == *id).ok_or("esa pieza ya no existe")?,
                    None => self.ev.parts.last().ok_or("todavía no hay piezas")?,
                };
                let flat = crate::sheet::flat_pattern(&source.shape, k, Some(t), None)?;
                let (lo, hi) = source.shape.bounds().map_err(err)?;
                // A un lado del modelo (en X), apoyada en el plano XY
                let shift = [hi[0] + 10.0 - flat.min[0], lo[1] - flat.min[1], 0.0];
                let loops: Vec<Vec<Curve>> = crate::sheet::chain_loops(&flat.outline)
                    .iter()
                    .filter(|l| l.len() > 2)
                    .map(|l| {
                        let mut pts: Vec<P3> = l.iter().map(|q| [q[0] + shift[0], q[1] + shift[1], 0.0]).collect();
                        if pts.first() != pts.last() {
                            pts.push(pts[0]);
                        }
                        pts.windows(2).filter(|w| norm(sub(w[1], w[0])) > 1e-9).map(|w| Curve::Line(w[0], w[1])).collect()
                    })
                    .collect();
                if loops.is_empty() {
                    return Err("el desarrollo no tiene contorno".into());
                }
                // El borde es el lazo que más abarca; los demás son agujeros
                let span = |l: &Vec<Curve>| {
                    let pts: Vec<P3> = l.iter().filter_map(|c| if let Curve::Line(a, _) = c { Some(*a) } else { None }).collect();
                    let (x0, x1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[0]), a.1.max(p[0])));
                    let (y0, y1) = pts.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
                    (x1 - x0) * (y1 - y0)
                };
                let mut loops = loops;
                let big = (0..loops.len()).max_by(|&a, &b| span(&loops[a]).total_cmp(&span(&loops[b]))).unwrap();
                loops.swap(0, big);
                let face = Shape::face(&loops).map_err(err)?;
                let shape = face.prism([0.0, 0.0, t]).map_err(err)?;
                let record = FlatRecord { source: source.id, folded: source.shape.clone(), original: shape.clone(), shift, k_factor: k, thickness: t };
                self.ev.flats.insert(f.id, record);
                let tags = (0..shape.face_count()).map(|k| vec![tag(f.id, format!("plano:{k}"))]).collect();
                self.new_part(f.id, Tagged { shape, tags });
                Ok(())
            }
            FeatureKind::Refold { flat, keep } => self.refold(f.id, *flat, *keep),
            FeatureKind::Dimension { measure, parameter } => {
                let geom = dimension_geom(measure, &|field, p| self.point(field, p))?;
                if parameter.as_deref().is_some_and(|n| !n.trim().is_empty()) && dimension_geom(measure, &|_, p| fixed_point(self.doc, p)).is_err() {
                    self.warn("para dar su medida a un parámetro, la cota tiene que ir entre puntos sueltos o del escaneo".into());
                }
                if let RefGeom::Dimension { value, unit, .. } = &geom {
                    self.measures.borrow_mut().insert(f.id, format!("{value:.2} {unit}"));
                }
                self.ev.references.insert(f.id, geom);
                Ok(())
            }
            FeatureKind::Flange { edge, length, angle, flip, radius, relief, relief_width, corner_relief, corner_size, closed_corner, corner_gap } => {
                let edge = edge.as_ref().ok_or("elegir la arista del borde de la chapa")?;
                let (tool, part, g) = self.flange_tool(f.id, edge, *length, *angle, *flip, *radius)?;
                if g.curved {
                    // Sobre un arco: la pestaña sola (sin alivios ni esquinas), y no entra en el desarrollo
                    if *closed_corner || *corner_relief != CornerRelief::None {
                        self.warn("una pestaña sobre una arista curva no lleva alivios de esquina ni esquina cerrada".into());
                    }
                    self.measures.borrow_mut().insert(f.id, "Sobre una arista curva: la chapa se estira al doblarse, no entra en el desarrollo".into());
                    self.ev.tools.insert(f.id, (tool.clone(), BodyOp::Join));
                    let saved = std::mem::replace(&mut self.scope, vec![part]);
                    let r = self.apply(f.id, tool, BodyOp::Join);
                    self.scope = saved;
                    return r;
                }
                // Esquinas cerradas: las extensiones de las paredes van con la pestaña
                let tool = if *closed_corner {
                    let extra = self.closed_corners(part, &g, corner_gap.unwrap_or(0.2))?;
                    if extra.is_empty() {
                        tool
                    } else {
                        let mut all = vec![tool.shape.clone()];
                        all.extend(extra);
                        let shape = Shape::fuse_all(&all).map_err(err)?;
                        let tags = (0..shape.face_count()).map(|k| vec![tag(f.id, format!("pestaña:{k}"))]).collect();
                        Tagged { shape, tags }
                    }
                } else {
                    tool
                };
                // Con la chapa de antes: dónde sigue el material al lado del doblez
                let cut = self.flange_reliefs(f.id, part, &g, *relief, *relief_width, *corner_relief, *corner_size)?;
                // El alivio se resta antes de unir, de la chapa y de la pestaña: unidas
                // primero, dos dobleces que se tocan en una línea dan un sólido roto
                let tool = match &cut {
                    Some(c) => {
                        let (shape, h) = with_history(|| tool.shape.cut(&c.shape)).map_err(err)?;
                        let tags = propagate(&[tool.tags.as_slice(), c.tags.as_slice()], &h, shape.face_count()).0;
                        Tagged { shape, tags }
                    }
                    None => tool,
                };
                self.ev.tools.insert(f.id, (tool.clone(), BodyOp::Join));
                let saved = std::mem::replace(&mut self.scope, vec![part]);
                let mut r = Ok(());
                if let Some(cut) = cut {
                    r = self.apply(f.id, cut, BodyOp::Cut);
                }
                if r.is_ok() {
                    r = self.apply(f.id, tool, BodyOp::Join);
                }
                self.scope = saved;
                r?;
                self.ev.bends.push(BendInfo {
                    feature: f.id,
                    part,
                    start: g.start,
                    end: g.end,
                    normal: g.n,
                    thickness: g.t,
                    bend: g.b,
                    outward: g.m,
                    radius: g.r,
                    angle: g.angle,
                    length: g.length,
                });
                Ok(())
            }
            FeatureKind::SurfaceExtrude { sketch, entities, extent, reverse } => {
                let plane = self.ev.sketches.get(sketch).ok_or("el sketch no está calculado")?.plane;
                let n = if *reverse { scale(plane.normal, -1.0) } else { plane.normal };
                let (from, len) = match extent {
                    Extent::Blind { distance } => (0.0, *distance),
                    Extent::Symmetric { distance } => (-distance / 2.0, *distance),
                    Extent::TwoSides { distance, second } => (-second, distance + second),
                    _ => return Err("una superficie se extruye ciega, simétrica o a los dos lados".into()),
                };
                if len.abs() < 1e-9 {
                    return Err("la distancia tiene que ser mayor que cero".into());
                }
                let mut shapes = Vec::new();
                for w in self.curve_wires(*sketch, entities)? {
                    let w = if from.abs() > 0.0 { w.translate(scale(n, from)).map_err(err)? } else { w };
                    shapes.push(w.prism(scale(n, len)).map_err(err)?);
                }
                let tool = self.surface_tool(f.id, shapes)?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::SurfaceLoft { sections, ruled } => {
                if sections.len() < 2 {
                    return Err("hacen falta al menos dos secciones".into());
                }
                let mut wires = Vec::new();
                for (i, sec) in sections.iter().enumerate() {
                    let mut w = self.curve_wires(sec.sketch, &sec.entities)?;
                    if w.len() != 1 {
                        return Err(format!("la sección {} tiene {} cadenas de curvas: cada sección tiene que ser una", i + 1, w.len()));
                    }
                    wires.push(w.pop().unwrap());
                }
                let shape = Shape::loft(&wires, false, *ruled).map_err(err)?;
                let tool = self.surface_tool(f.id, vec![shape])?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::SurfaceSweep { sketch, entities, path, orient } => {
                let spine = self.path_wire(path, None)?;
                let shapes = self
                    .curve_wires(*sketch, entities)?
                    .iter()
                    .map(|w| w.sweep_with(&spine, orient.code(), false))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                let tool = self.surface_tool(f.id, shapes)?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::Wrap { sketch, depth, emboss } => {
                if *depth <= 0.0 {
                    return Err("la profundidad tiene que ser mayor que cero".into());
                }
                let Some(FeatureKind::SurfaceSketch { face, .. }) = self.doc.get(*sketch).map(|x| &x.kind) else {
                    return Err("elegir un sketch envuelto (dibujado sobre una cara)".into());
                };
                let i = self.face("face", face)?;
                let (_, [u0, v0, su, sv, flip]) = self.wrap_frame(i)?;
                let res = self.ev.sketches.get(sketch).ok_or("el sketch envuelto no está calculado")?;
                let regions = self.selected_regions(res, &RegionSelection::All)?;
                if regions.is_empty() {
                    return Err("el sketch envuelto no tiene regiones cerradas".into());
                }
                let to_uv = |p: &P2| [u0 + p[0] / su, v0 + flip * p[1] / sv];
                let area = |l: &[[f64; 2]]| (0..l.len()).map(|k| l[k][0] * l[(k + 1) % l.len()][1] - l[(k + 1) % l.len()][0] * l[k][1]).sum::<f64>();
                let fs = self.body()?.face_shape(i).map_err(err)?;
                let mut solids = Vec::new();
                for r in &regions {
                    // El contorno de afuera antihorario en (u, v) y los agujeros al revés
                    let mut outer: Vec<[f64; 2]> = r.outer.polygon.iter().map(to_uv).collect();
                    if area(&outer) < 0.0 {
                        outer.reverse();
                    }
                    let mut loops = vec![outer];
                    for h in &r.holes {
                        let mut l: Vec<[f64; 2]> = h.polygon.iter().map(to_uv).collect();
                        if area(&l) > 0.0 {
                            l.reverse();
                        }
                        loops.push(l);
                    }
                    let patch = fs.face_patch(&loops).map_err(err)?;
                    solids.push(patch.thicken(if *emboss { *depth } else { -*depth }).map_err(err)?);
                }
                let shape = fuse(solids)?;
                let part = self.ev.part_of_face(i).ok_or("la cara no es de ninguna pieza")?;
                let tags = (0..shape.face_count()).map(|k| vec![tag(f.id, format!("cara:{k}"))]).collect();
                let saved = std::mem::take(&mut self.scope);
                self.scope = vec![part];
                let r = self.apply(f.id, Tagged { shape, tags }, if *emboss { BodyOp::Join } else { BodyOp::Cut });
                self.scope = saved;
                r
            }
            FeatureKind::SplitFaces { faces, tool } => {
                if faces.is_empty() {
                    return Err("elegir las caras a partir".into());
                }
                let idx = self.faces("faces", faces)?;
                if let PartingTool::Silhouette { direction } = tool {
                    let d = self.axis("tool", direction)?.dir;
                    let groups = self.by_part(&idx, false);
                    return self.per_part(groups, |s, fs| s.split_silhouette(fs, d), |_| None);
                }
                let cutter = match tool {
                    PartingTool::Plane { plane } => {
                        // Un cuadrado grande del plano
                        let p = self.plane("plane", plane)?;
                        let (x, y, l) = (normalize(p.x_dir), normalize(p.y_dir()), self.diag() * 4.0 + 1.0);
                        let corner = |a: f64, b: f64| add(p.origin, add(scale(x, a * l), scale(y, b * l)));
                        Shape::polygon(&[corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)]).map_err(err)?
                    }
                    PartingTool::Curve { feature } => self.ev.curves.get(feature).cloned().ok_or_else(|| {
                        self.miss("tool", 0);
                        "la curva no está calculada".to_string()
                    })?,
                    PartingTool::Silhouette { .. } => unreachable!(),
                };
                let groups = self.by_part(&idx, false);
                self.per_part(groups, |s, fs| s.split_faces(fs, &cutter), |_| None)
            }
            FeatureKind::Curve { def } => {
                let wire = self.curve_feature(def)?;
                let lines = wire.tessellate(0.05, 0.1).map_err(err)?.edges;
                if lines.is_empty() {
                    return Err("la curva quedó vacía".into());
                }
                self.ev.references.insert(f.id, RefGeom::Curves { lines });
                self.ev.curves.insert(f.id, wire);
                Ok(())
            }
            FeatureKind::SurfaceExtend { edges, distance } => {
                if edges.is_empty() {
                    return Err("elegir al menos un borde de una superficie".into());
                }
                if *distance <= 0.0 {
                    return Err("la distancia tiene que ser mayor que cero".into());
                }
                let idx = self.edges("edges", edges)?;
                let groups = self.by_part(&idx, true);
                if groups.iter().any(|(p, _)| !self.ev.parts[*p].is_surface()) {
                    return Err("solo se extienden superficies (no bordes de sólidos)".into());
                }
                self.per_part(groups, |s, e| s.extend_surface(e, *distance), |_| None)
            }
            FeatureKind::SurfacePlanar { sketch, regions } => {
                let (faces, _, _) = self.profile(*sketch, regions)?;
                let tool = self.surface_tool(f.id, faces)?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::SurfaceOffset { parts, distance } => {
                if parts.is_empty() {
                    return Err("elegir al menos una pieza".into());
                }
                if distance.abs() < 1e-9 {
                    return Err("distancia cero".into());
                }
                let idx = self.find_parts("parts", parts)?;
                let shapes = idx.iter().map(|&i| self.ev.parts[i].shape.offset_shape(*distance)).collect::<Result<Vec<_>, _>>().map_err(err)?;
                let tool = self.surface_tool(f.id, shapes)?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::SurfaceRevolve { sketch, entities, axis, angle } => {
                let axis = self.axis("axis", axis)?;
                let a = angle.to_radians();
                if a.abs() < 1e-9 {
                    return Err("ángulo cero".into());
                }
                let shapes = self
                    .curve_wires(*sketch, entities)?
                    .iter()
                    .map(|w| w.revolve(axis, a))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(err)?;
                let tool = self.surface_tool(f.id, shapes)?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::Fill { edges, tangent } => {
                if edges.is_empty() {
                    return Err("elegir las aristas del borde".into());
                }
                let idx = self.edges("edges", edges)?;
                let body = self.body()?.clone();
                let mut boundary = Vec::new();
                for &i in &idx {
                    let e = body.edge_shape(i).map_err(err)?;
                    // Tangente solo al borde de una superficie (una cara); en un
                    // sólido la arista tiene dos y no se sabe a cuál
                    let face = match body.edge_faces(i).map_err(err)?.as_slice() {
                        [only] if *tangent => Some(body.face_shape(*only).map_err(err)?),
                        _ => None,
                    };
                    boundary.push((e, face));
                }
                let shape = Shape::fill(&boundary, &[]).map_err(err)?;
                let tool = self.surface_tool(f.id, vec![shape])?;
                self.apply(f.id, tool, BodyOp::New)
            }
            FeatureKind::SplitBy { parts, tool } => {
                self.body()?;
                // La herramienta: el plano como una cara grande que cruza todo, o la otra pieza
                let (tool_shape, tool_index) = match tool {
                    SplitTool::Plane { plane } => {
                        let p = self.plane("plane", plane)?;
                        let m = self.body()?.bbox().map_err(err)?;
                        let c = scale(add(m.bbox_min, m.bbox_max), 0.5);
                        let size = 2.0 * norm(sub(m.bbox_max, m.bbox_min)) + 1.0;
                        let n = normalize(p.normal);
                        let o = sub(c, scale(n, dot(sub(c, p.origin), n)));
                        let (x, y) = (normalize(p.x_dir), normalize(p.y_dir()));
                        let at = |a: f64, b: f64| add(add(o, scale(x, a)), scale(y, b));
                        (Shape::polygon(&[at(-size, -size), at(size, -size), at(size, size), at(-size, size)]).map_err(err)?, None)
                    }
                    SplitTool::Part { part } => {
                        let i = self.find_parts("tool", std::slice::from_ref(part))?[0];
                        (self.ev.parts[i].shape.clone(), Some(i))
                    }
                };
                let which: Vec<usize> = if parts.is_empty() {
                    (0..self.ev.parts.len()).filter(|&i| Some(i) != tool_index && !self.ev.parts[i].is_surface()).collect()
                } else {
                    self.find_parts("parts", parts)?
                };
                let mut added = 0u32;
                for &i in which.iter().rev() {
                    if self.ev.parts[i].is_surface() {
                        self.warn("las superficies se recortan con Cortar o con una booleana".into());
                        continue;
                    }
                    let whole = self.ev.parts[i].shape.clone();
                    let (split, h) = with_history(|| whole.split_by(std::slice::from_ref(&tool_shape))).map_err(err)?;
                    let cut_tags: Vec<Vec<FaceTag>> = (0..tool_shape.face_count()).map(|_| vec![tag(f.id, "corte")]).collect();
                    let tags = propagate(&[&self.ev.parts[i].tags, &cut_tags], &h, split.face_count()).0;
                    let solids = split.solids().map_err(err)?;
                    if solids.len() < 2 {
                        continue;
                    }
                    let pieces: Vec<Tagged> = solids
                        .iter()
                        .map(|s| {
                            let idx = split.face_indices_of(s).map_err(err)?;
                            Ok(Tagged { tags: idx.iter().map(|k| k.and_then(|k| tags.get(k).cloned()).unwrap_or_default()).collect(), shape: s.clone() })
                        })
                        .collect::<R<_>>()?;
                    let mut it = pieces.into_iter();
                    let first = it.next().unwrap();
                    self.ev.parts[i].shape = first.shape;
                    self.ev.parts[i].mesh = None;
                    self.ev.parts[i].tags = first.tags;
                    for t in it {
                        self.ev.parts.push(Part { id: PartId { feature: f.id, index: added }, shape: t.shape, tags: t.tags, mesh: None });
                        added += 1;
                    }
                }
                if added == 0 {
                    self.warn("no partió ninguna pieza: la herramienta no la cruza".into());
                }
                self.sync();
                Ok(())
            }
            FeatureKind::Sew { parts, solid, tolerance } => {
                if parts.len() < 2 && !*solid {
                    return Err("elegir al menos dos superficies".into());
                }
                let mut which = self.find_parts("parts", parts)?;
                let shapes: Vec<Shape> = which.iter().map(|&i| self.ev.parts[i].shape.clone()).collect();
                let shape = Shape::sew(&shapes, tolerance.max(1e-7), *solid).map_err(err)?;
                which.sort_unstable();
                for &i in which.iter().rev() {
                    self.ev.parts.remove(i);
                }
                let tags = (0..shape.face_count()).map(|k| vec![tag(f.id, format!("cara:{k}"))]).collect();
                self.new_part(f.id, Tagged { shape, tags });
                self.sync();
                Ok(())
            }
            FeatureKind::Hole(h) => {
                // Asociado a otra rosca: su medida (la holgura es la propia)
                let src = h.link.as_ref().map(|l| self.thread_source(l)).transpose()?;
                let mut h = h.clone();
                if let Some(t) = &src {
                    let spec = ThreadSpec { clearance: h.modeled.map_or(0.0, |m| m.clearance), ..t.spec };
                    if h.modeled.is_some() {
                        h.modeled = Some(spec);
                    } else {
                        // Cosmética: la broca para roscar
                        h.thread = Some(spec_name(&spec));
                        h.diameter = spec.nominal - spec.pitch;
                    }
                }
                if h.compensate || self.comp_all().is_some() {
                    match &self.doc.fabrication {
                        Some(fab) => {
                            let t = fab.tolerances();
                            h.diameter = t.compensated_hole(h.diameter);
                            h.style = match h.style {
                                HoleStyle::Counterbore { diameter, depth } => HoleStyle::Counterbore { diameter: t.compensated_hole(diameter), depth },
                                HoleStyle::Countersink { diameter, angle } => HoleStyle::Countersink { diameter: t.compensated_hole(diameter), angle },
                                other => other,
                            };
                            // La rosca modelada de un agujero es interior: lleva la holgura del ajuste normal
                            if let Some(m) = h.modeled.as_mut() {
                                m.clearance = m.clearance.max(t.fit_clearance(pinocchio_print3d::Fit::Normal));
                            }
                        }
                        None => self.warn("«compensar para imprimir»: elige una impresora en Fabricar o en Diseñar".into()),
                    }
                }
                let (tool, threads, centers) = self.hole_tool(f.id, &h, src.as_ref())?;
                self.ev.tools.insert(f.id, (tool.clone(), BodyOp::Cut));
                // Hacia afuera del material no se aplica: rasparía lo que sobresale del plano
                if self.warnings.borrow().iter().any(|w| w == NOTHING_CUT) {
                    return Ok(());
                }
                // Sin alcance elegido: solo la pieza más cercana a cada centro
                let saved = self.scope.clone();
                if self.scope.is_empty() {
                    self.scope = self.nearest_parts(&tool.shape, &centers);
                    self.auto_scope = self.scope.clone();
                }
                let r = self.apply(f.id, tool, BodyOp::Cut);
                self.scope = saved;
                r?;
                self.ev.threads.extend(threads);
                Ok(())
            }
            FeatureKind::Loft(l) => {
                let start = l.start_point.as_ref().map(|p| self.point("start_point", p)).transpose()?;
                let end = l.end_point.as_ref().map(|p| self.point("end_point", p)).transpose()?;
                let ends = start.is_some() as usize + end.is_some() as usize;
                if l.sections.len() + ends < 2 || l.sections.is_empty() {
                    return Err("hacen falta al menos dos secciones (o una y un punto)".into());
                }
                if l.closed && (ends > 0 || l.sections.len() < 3) {
                    return Err("una transición cerrada necesita al menos tres secciones y no termina en un punto".into());
                }
                if (l.path.is_some() || l.guide.is_some()) && (ends > 0 || l.closed) {
                    return Err("con línea central o curva guía no va a un punto ni cerrada".into());
                }
                let weight = |w: Option<f64>| -> R<f64> {
                    match w {
                        Some(w) if w <= 0.0 => Err("el peso de la tangencia tiene que ser mayor que cero".into()),
                        Some(w) => Ok(w),
                        None => Ok(0.0),
                    }
                };
                let (tan0, tan1) = (weight(l.start_tangent)?, weight(l.end_tangent)?);
                let tangent = tan0 > 0.0 || tan1 > 0.0;
                if tangent && (ends > 0 || l.closed || l.ruled || l.path.is_some() || l.guide.is_some()) {
                    return Err("la tangencia en las puntas no va con punta, cerrada, reglada, línea central ni guía".into());
                }
                let mut faces = Vec::new();
                let mut samples = Vec::new();
                for (i, s) in l.sections.iter().enumerate() {
                    let (fs, _, sm) = self.profile(s.sketch, &s.regions)?;
                    if fs.len() != 1 {
                        return Err(format!("la sección {} tiene {} regiones: cada sección tiene que ser una sola (elegir cuál)", i + 1, fs.len()));
                    }
                    faces.extend(fs);
                    samples.push(sm);
                }
                // Caras vecinas que sigue la tangencia de cada punta (un compuesto de caras del sólido)
                let neighbors = |field: &str, refs: &[FaceRef]| -> R<Option<Shape>> {
                    if refs.is_empty() {
                        return Ok(None);
                    }
                    let body = self.body()?;
                    let fs = self.faces(field, refs)?.into_iter().map(|i| body.face_shape(i)).collect::<Result<Vec<_>, _>>().map_err(err)?;
                    Ok(Some(Shape::compound(&fs).map_err(err)?))
                };
                if (!l.start_faces.is_empty() && tan0 <= 0.0) || (!l.end_faces.is_empty() && tan1 <= 0.0) {
                    self.warn("las caras vecinas solo cuentan con tangencia en esa punta".into());
                }
                let (faces0, faces1) = (neighbors("start_faces", &l.start_faces)?, neighbors("end_faces", &l.end_faces)?);
                let spine = l.path.as_ref().map(|p| self.path_wire(p, samples[0].first().copied())).transpose()?;
                let guide = l.guide.as_ref().map(|p| self.path_wire(p, None)).transpose()?;
                if guide.is_some() && spine.is_none() {
                    return Err("la curva guía va con una línea central".into());
                }
                let build = |faces: &[Shape]| -> R<Shape> {
                    match &spine {
                        Some(sp) => Shape::loft_along(faces, sp, guide.as_ref(), true).map_err(err),
                        None if tangent && (faces0.is_some() || faces1.is_some()) => {
                            Shape::loft_tangent_faces(faces, tan0, tan1, faces0.as_ref(), faces1.as_ref(), true).map_err(err)
                        }
                        None if tangent => Shape::loft_tangent(faces, tan0, tan1, true).map_err(err),
                        None if ends == 0 && !l.closed => Shape::loft(faces, true, l.ruled).map_err(err),
                        None => Shape::loft_ex(faces, true, l.ruled, start, end, l.closed).map_err(err),
                    }
                };
                // Secciones con huecos: la transición de los contornos menos la
                // de cada hueco (cada uno con el de las otras secciones que le
                // corresponde: el de posición más parecida respecto del contorno)
                let loops = l.sections.iter().map(|s| self.profile_loops(s.sketch, &s.regions)).collect::<R<Vec<_>>>()?;
                let n_holes = loops.first().and_then(|v| v.first()).map_or(0, |(_, h)| h.len());
                let holed = loops.iter().any(|v| v.iter().any(|(_, h)| !h.is_empty()));
                if holed {
                    if loops.iter().any(|v| v.first().map_or(0, |(_, h)| h.len()) != n_holes) {
                        return Err("todas las secciones tienen que tener la misma cantidad de huecos".into());
                    }
                    if ends > 0 {
                        return Err("una transición con huecos no termina en un punto".into());
                    }
                    if l.thin.is_some() {
                        return Err("la transición delgada todavía no va con secciones con huecos".into());
                    }
                }
                let center = |f: &Shape| f.bbox().map(|m| scale(add(m.bbox_min, m.bbox_max), 0.5)).map_err(err);
                let shape = match l.thin {
                    _ if holed => {
                        let outers: Vec<Shape> = loops.iter().map(|v| v[0].0.clone()).collect();
                        let mut shape = build(&outers)?;
                        // Posición de cada hueco respecto del centro de su contorno
                        let rel = |v: &(Shape, Vec<Shape>)| -> R<Vec<P3>> {
                            let c = center(&v.0)?;
                            v.1.iter().map(|h| Ok(sub(center(h)?, c))).collect()
                        };
                        let first = rel(&loops[0][0])?;
                        let mut chains: Vec<Vec<Shape>> = loops[0][0].1.iter().map(|h| vec![h.clone()]).collect();
                        for v in &loops[1..] {
                            let here = rel(&v[0])?;
                            let mut used = vec![false; here.len()];
                            for (k, want) in first.iter().enumerate() {
                                let j = (0..here.len())
                                    .filter(|&j| !used[j])
                                    .min_by(|&a, &b| norm(sub(here[a], *want)).total_cmp(&norm(sub(here[b], *want))))
                                    .ok_or("los huecos de las secciones no se corresponden")?;
                                used[j] = true;
                                chains[k].push(v[0].1[j].clone());
                            }
                        }
                        for c in &chains {
                            shape = shape.cut(&build(c)?).map_err(err)?;
                        }
                        shape
                    }
                    // Delgada: la transición del contorno corrido afuera menos la del corrido adentro
                    Some(t) if t > 0.0 => {
                        let off = |d: f64| faces.iter().map(|f| f.offset_face(d)).collect::<Result<Vec<_>, _>>().map_err(err);
                        let (outer, inner) = (off(t / 2.0)?, off(-t / 2.0)?);
                        build(&outer)?.cut(&build(&inner)?).map_err(err)?
                    }
                    Some(_) => return Err("el espesor tiene que ser mayor que cero".into()),
                    None => build(&faces)?,
                };
                let mut tags = vec![Vec::new(); shape.face_count()];
                for p in &samples[0] {
                    mark(&shape, &mut tags, *p, tag(f.id, "inicio"));
                }
                for p in samples.last().unwrap() {
                    mark(&shape, &mut tags, *p, tag(f.id, "fin"));
                }
                for (i, slot) in tags.iter_mut().enumerate() {
                    if slot.is_empty() {
                        slot.push(tag(f.id, format!("cara:{i}")));
                    }
                }
                let tool = Tagged { shape, tags };
                self.ev.tools.insert(f.id, (tool.clone(), l.op));
                self.apply(f.id, tool, l.op)
            }
            FeatureKind::Plane { def } => {
                if let PlaneDef::Picked { refs, offset, angle, flip } = def {
                    let how = self.picked_plane(refs, *offset, *angle, *flip)?.1;
                    self.ev.ref_kinds.insert(f.id, how.to_string());
                }
                let plane = self.reference_plane(def)?;
                self.ev.references.insert(f.id, RefGeom::Plane { plane });
                Ok(())
            }
            FeatureKind::Axis { def } => {
                if let AxisDef::Picked { refs } = def {
                    let how = self.picked_axis(refs)?.1;
                    self.ev.ref_kinds.insert(f.id, how.to_string());
                }
                let a = self.reference_axis(def)?;
                self.ev.references.insert(f.id, RefGeom::Axis { origin: a.origin, dir: a.dir });
                Ok(())
            }
            FeatureKind::Point { def } => {
                if let PointSpec::Picked { refs } = def {
                    let how = self.picked_point(refs)?.1;
                    self.ev.ref_kinds.insert(f.id, how.to_string());
                }
                let point = self.point("def", def)?;
                self.ev.references.insert(f.id, RefGeom::Point { point });
                Ok(())
            }
            FeatureKind::Frame { origin, z, x, flip_z, flip_x } => {
                let o = self.point("origin", origin)?;
                let raw = self.axis("z", z)?.dir;
                if norm(raw) < 1e-12 {
                    return Err("el eje Z no tiene dirección".into());
                }
                let mut zd = normalize(raw);
                if *flip_z {
                    zd = scale(zd, -1.0);
                }
                // X: la dirección pedida (o la X del mundo) sin la parte a lo largo de Z
                let want = match x {
                    Some(a) => normalize(self.axis("x", a)?.dir),
                    None if zd[0].abs() < 0.9 => [1.0, 0.0, 0.0],
                    None => [0.0, 1.0, 0.0],
                };
                let mut xd = sub(want, scale(zd, dot(want, zd)));
                if norm(xd) < 1e-6 {
                    return Err("el eje X va a lo largo del eje Z".into());
                }
                xd = normalize(xd);
                if *flip_x {
                    xd = scale(xd, -1.0);
                }
                let yd = cross(zd, xd);
                self.ev.references.insert(f.id, RefGeom::Frame { origin: o, x: xd, y: yd, z: zd });
                Ok(())
            }
            FeatureKind::SplitParts { parts } => {
                self.body()?;
                let which = if parts.is_empty() { (0..self.ev.parts.len()).collect() } else { self.find_parts("parts", parts)? };
                // De atrás para adelante: las piezas nuevas van al final
                let mut added = 0u32;
                for &i in which.iter().rev() {
                    let whole = self.ev.parts[i].shape.clone();
                    let solids = whole.solids().map_err(err)?;
                    if solids.len() < 2 {
                        continue;
                    }
                    let tags_of = |s: &Shape| -> R<Vec<Vec<FaceTag>>> {
                        let idx = whole.face_indices_of(s).map_err(err)?;
                        Ok(idx.iter().map(|k| k.and_then(|k| self.ev.parts[i].tags.get(k).cloned()).unwrap_or_default()).collect())
                    };
                    let pieces: Vec<Tagged> = solids.iter().map(|s| Ok(Tagged { tags: tags_of(s)?, shape: s.clone() })).collect::<R<_>>()?;
                    let mut it = pieces.into_iter();
                    let first = it.next().unwrap();
                    self.ev.parts[i].shape = first.shape;
                    self.ev.parts[i].mesh = None;
                    self.ev.parts[i].tags = first.tags;
                    for t in it {
                        self.ev.parts.push(Part { id: PartId { feature: f.id, index: added }, shape: t.shape, tags: t.tags, mesh: None });
                        added += 1;
                    }
                }
                if added == 0 {
                    self.warn("no había sólidos sueltos para separar".into());
                }
                self.sync();
                Ok(())
            }
            FeatureKind::DeleteParts { parts } => {
                if parts.is_empty() {
                    return Err("elegir al menos una pieza".into());
                }
                let mut which = self.find_parts("parts", parts)?;
                which.sort_unstable();
                for i in which.into_iter().rev() {
                    self.ev.parts.remove(i);
                }
                self.sync();
                Ok(())
            }
            FeatureKind::Split { plane, flip } => {
                let p = self.plane("plane", plane)?;
                let n = if *flip { scale(p.normal, -1.0) } else { p.normal };
                self.body()?;
                // Después de las caras de la pieza vienen las del semiespacio: el corte.
                // Con alcance, solo esas piezas (así se recorta una superficie sola)
                let groups = if self.scope.is_empty() {
                    self.all_parts()
                } else {
                    self.find_parts("scope", &self.scope.clone())?.into_iter().map(|i| (i, vec![])).collect()
                };
                self.per_part(groups, |s, _| s.split_keep(p.origin, n), |_| Some(tag(f.id, "corte")))
            }
        }
    }

    fn tool(&self, id: FeatureId) -> R<(Tagged, BodyOp)> {
        self.ev
            .tools
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("{} no se calculó o no genera un sólido", self.name(id)))
    }

    fn name(&self, id: FeatureId) -> String {
        self.doc.get(id).map_or_else(|| format!("{id:?}"), |f| format!("«{}»", f.name))
    }

    fn pattern_transforms(&self, p: &PatternKind, seed: P3) -> R<Vec<ShapeFn>> {
        let mut out: Vec<ShapeFn> = Vec::new();
        match p {
            PatternKind::Linear { direction, count, spacing, second } => {
                // Copia k = j·count + i (0 es el original): por filas de la primera dirección
                let (d2, count2, spacing2) = match second {
                    Some(s) => (normalize(s.direction), s.count.max(1), s.spacing),
                    None => ([0.0; 3], 1, 0.0),
                };
                if *count * count2 < 2 {
                    return Err("se necesitan al menos 2 instancias".into());
                }
                let d = normalize(*direction);
                for j in 0..count2 {
                    for i in 0..*count {
                        if i == 0 && j == 0 {
                            continue;
                        }
                        let v = add(scale(d, spacing * i as f64), scale(d2, spacing2 * j as f64));
                        out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)));
                    }
                }
            }
            PatternKind::AtPoints { points } => {
                let pts = points.iter().map(|p| self.point("pattern", p)).collect::<R<Vec<P3>>>()?;
                if pts.len() < 2 {
                    return Err("hacen falta al menos 2 puntos (en uno queda el original)".into());
                }
                // Desde el punto más cercano a lo que se copia: ahí está el original
                let from = pts.iter().copied().min_by(|a, b| norm(sub(*a, seed)).total_cmp(&norm(sub(*b, seed)))).unwrap();
                for p in pts {
                    let v = sub(p, from);
                    if norm(v) > 1e-9 {
                        out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)));
                    }
                }
            }
            PatternKind::Points { sketch, points } => {
                let s = self.ev.sketches.get(sketch).ok_or("el sketch de los puntos no está calculado")?;
                let ids: Vec<u32> = if points.is_empty() {
                    s.sketch
                        .entities
                        .iter()
                        .filter_map(|e| match e.geometry {
                            Geometry::Point { point } if !e.construction => Some(point),
                            _ => None,
                        })
                        .collect()
                } else {
                    points.clone()
                };
                let pts = ids.iter().map(|id| s.sketch.point(*id).map(|p| s.plane.to_world(p))).collect::<Result<Vec<P3>, _>>().map_err(err)?;
                if pts.len() < 2 {
                    return Err("el sketch necesita al menos 2 puntos sueltos".into());
                }
                // Desde el punto más cercano a lo que se copia: ahí está el original
                let from = pts.iter().copied().min_by(|a, b| norm(sub(*a, seed)).total_cmp(&norm(sub(*b, seed)))).unwrap();
                for p in pts {
                    let v = sub(p, from);
                    if norm(v) > 1e-9 {
                        out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)));
                    }
                }
            }
            PatternKind::Curve { path, count } => {
                if *count < 2 {
                    return Err("se necesitan al menos 2 instancias".into());
                }
                let wire = self.path_wire(path, None)?;
                let pts = wire.sample_curve(*count as usize).map_err(err)?;
                let p0 = pts[0].0;
                for (p, _) in pts.into_iter().skip(1) {
                    let v = sub(p, p0);
                    out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)));
                }
            }
            PatternKind::Spiral { axis, count, angle, step } => {
                if *count < 2 {
                    return Err("se necesitan al menos 2 instancias".into());
                }
                let ax = self.axis("axis", axis)?;
                let dir = normalize(ax.dir);
                let v = sub(seed, ax.origin);
                let r = sub(v, scale(dir, dot(v, dir)));
                if *step != 0.0 && norm(r) < 1e-9 {
                    return Err("lo que se copia está sobre el eje: no hay hacia dónde abrir la espiral".into());
                }
                let radial = if norm(r) < 1e-9 { [0.0; 3] } else { normalize(r) };
                for k in 1..*count {
                    let v = scale(radial, step * k as f64);
                    let a = (angle * k as f64).to_radians();
                    out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)?.rotate(ax, a).map_err(err)));
                }
            }
            PatternKind::Surface { face, count_u, count_v } => {
                if *count_u < 1 || *count_v < 1 || count_u * count_v < 2 {
                    return Err("se necesitan al menos 2 instancias".into());
                }
                let f = self.faces("face", std::slice::from_ref(face))?[0];
                let body = self.body()?;
                // La grilla parte de donde está lo que se copia y da la vuelta (una cara
                // cerrada, como un cilindro, queda repartida pareja); en una plana se
                // repite al otro lado de su borde
                let (uv0, sp0, [u0, u1, v0, v1]) = self.face_uv_near(f, seed)?;
                let (ru, rv) = (u1 - u0, v1 - v0);
                let wrap = |x: f64, lo: f64, r: f64| lo + (x - lo).rem_euclid(r.max(1e-12));
                let cells: Vec<[f64; 2]> = (0..*count_v)
                    .flat_map(|j| {
                        (0..*count_u).map(move |i| [wrap(uv0[0] + ru * i as f64 / *count_u as f64, u0, ru), wrap(uv0[1] + rv * j as f64 / *count_v as f64, v0, rv)])
                    })
                    .collect();
                let (_, pts) = body.face_eval(f, &cells).map_err(err)?;
                let frame = |sp: &SurfacePoint| -> R<[P3; 3]> {
                    let n = normalize(sp.normal);
                    for d in [sp.du, sp.dv] {
                        let t = sub(d, scale(n, dot(d, n)));
                        if norm(t) > 1e-9 {
                            let t = normalize(t);
                            return Ok([t, cross(n, t), n]);
                        }
                    }
                    Err("la superficie se degenera en un punto de la grilla".to_string())
                };
                let f0 = frame(&sp0)?;
                let p0 = sp0.point;
                // La primera celda es la original
                for sp in pts.iter().skip(1) {
                    let fk = frame(sp)?;
                    // R = Fk · F0ᵀ; x' = R (x − p0) + pk
                    let mut m = [[0.0; 4]; 3];
                    for i in 0..3 {
                        for j in 0..3 {
                            m[i][j] = (0..3).map(|c| fk[c][i] * f0[c][j]).sum();
                        }
                        m[i][3] = sp.point[i] - (0..3).map(|j| m[i][j] * p0[j]).sum::<f64>();
                    }
                    out.push(Box::new(move |s: &Shape| s.transform(m).map_err(err)));
                }
            }
            PatternKind::Chain { path, spacing, count } => {
                if *spacing <= 1e-9 {
                    return Err("la separación tiene que ser mayor que cero".into());
                }
                let wire = self.path_wire(path, None)?;
                // Muestreo fino a distancias iguales: de ahí se leen las posiciones por distancia recorrida
                const N: usize = 2001;
                let pts = wire.sample_curve(N).map_err(err)?;
                let length: f64 = pts.windows(2).map(|w| norm(sub(w[1].0, w[0].0))).sum();
                let step = length / (N - 1) as f64;
                if step < 1e-12 {
                    return Err("el camino no tiene largo".into());
                }
                let fit = (length / spacing + 1e-9).floor() as u32 + 1;
                let links = if *count == 0 { fit } else { (*count).min(fit) };
                if links < 2 {
                    return Err("el camino es más corto que la separación: no entra ni una copia".into());
                }
                let at = |d: f64| -> (P3, P3) {
                    let f = (d / step).clamp(0.0, (N - 1) as f64);
                    let i = (f.floor() as usize).min(N - 2);
                    let u = f - i as f64;
                    let (a, b) = (pts[i], pts[i + 1]);
                    (add(scale(a.0, 1.0 - u), scale(b.0, u)), normalize(add(scale(normalize(a.1), 1.0 - u), scale(normalize(b.1), u))))
                };
                let (p0, t0) = at(0.0);
                for k in 1..links {
                    let (pk, tk) = at(*spacing * k as f64);
                    let c = dot(t0, tk).clamp(-1.0, 1.0);
                    let angle = c.acos();
                    let mut dir = cross(t0, tk);
                    if norm(dir) < 1e-9 {
                        // Misma dirección: no gira; al revés: media vuelta sobre cualquier perpendicular
                        dir = if c > 0.0 {
                            [0.0, 0.0, 1.0]
                        } else if t0[0].abs() < 0.9 {
                            cross(t0, [1.0, 0.0, 0.0])
                        } else {
                            cross(t0, [0.0, 1.0, 0.0])
                        };
                    }
                    let ax = Axis { origin: p0, dir };
                    let v = sub(pk, p0);
                    out.push(Box::new(move |s: &Shape| s.rotate(ax, angle).map_err(err)?.translate(v).map_err(err)));
                }
            }
            PatternKind::Table { offsets } => {
                if offsets.is_empty() {
                    return Err("la tabla no tiene filas".into());
                }
                for &v in offsets {
                    out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)));
                }
            }
            PatternKind::Fill { sketch, regions, spacing, hex, margin } => {
                if *spacing <= 0.0 {
                    return Err("la separación tiene que ser mayor que cero".into());
                }
                let s = self.ev.sketches.get(sketch).ok_or("el sketch no está calculado")?;
                let regions = self.selected_regions(s, regions)?;
                if regions.is_empty() {
                    return Err("el sketch no tiene regiones cerradas".into());
                }
                let c = s.plane.to_local(seed);
                // Distancia al borde (contorno y agujeros) de la región que lo contiene
                let seg = |p: P2, a: P2, b: P2| {
                    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                    let l2 = dx * dx + dy * dy;
                    let t = if l2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2).clamp(0.0, 1.0) } else { 0.0 };
                    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt()
                };
                let inside = |p: P2| {
                    regions.iter().any(|r| {
                        r.contains(p)
                            && std::iter::once(&r.outer).chain(&r.holes).all(|l| {
                                let n = l.polygon.len();
                                (0..n).all(|i| seg(p, l.polygon[i], l.polygon[(i + 1) % n]) >= *margin)
                            })
                    })
                };
                let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
                for r in &regions {
                    for q in &r.outer.polygon {
                        for k in 0..2 {
                            lo[k] = lo[k].min(q[k]);
                            hi[k] = hi[k].max(q[k]);
                        }
                    }
                }
                let row = if *hex { spacing * 3f64.sqrt() / 2.0 } else { *spacing };
                let (j0, j1) = (((lo[1] - c[1]) / row).floor() as i64, ((hi[1] - c[1]) / row).ceil() as i64);
                let (i0, i1) = (((lo[0] - c[0]) / spacing).floor() as i64 - 1, ((hi[0] - c[0]) / spacing).ceil() as i64 + 1);
                if ((j1 - j0 + 1) * (i1 - i0 + 1)) > 200_000 {
                    return Err("demasiadas copias: subir la separación".into());
                }
                let at = s.plane.to_world(c);
                for j in j0..=j1 {
                    let shift = if *hex && j.rem_euclid(2) == 1 { spacing / 2.0 } else { 0.0 };
                    for i in i0..=i1 {
                        if i == 0 && j == 0 {
                            continue;
                        }
                        let p = [c[0] + i as f64 * spacing + shift, c[1] + j as f64 * row];
                        if inside(p) {
                            let v = sub(s.plane.to_world(p), at);
                            out.push(Box::new(move |s: &Shape| s.translate(v).map_err(err)));
                        }
                    }
                }
                if out.len() > 2000 {
                    return Err(format!("demasiadas copias ({}): subir la separación", out.len()));
                }
                if out.is_empty() {
                    self.warn("no entra ninguna copia en la región".into());
                }
            }
            PatternKind::Circular { axis, count, angle, rings } => {
                let (rings, ring_spacing) = rings.map_or((1, 0.0), |r| (r.count.max(1), r.spacing));
                if *count < 2 && rings < 2 {
                    return Err("se necesitan al menos 2 instancias".into());
                }
                let count = (*count).max(1);
                let ax = self.axis("axis", axis)?;
                let full = (angle.abs() - 360.0).abs() < 1e-9;
                let step = if count < 2 {
                    0.0
                } else if full {
                    angle / count as f64
                } else {
                    angle / (count - 1) as f64
                };
                // Hacia afuera: de lo que se copia al eje, sin la parte a lo largo del eje
                let radial = if rings > 1 {
                    let dir = normalize(ax.dir);
                    let v = sub(seed, ax.origin);
                    let r = sub(v, scale(dir, dot(v, dir)));
                    if norm(r) < 1e-9 {
                        return Err("lo que se copia está sobre el eje: no hay hacia dónde sacar los anillos".into());
                    }
                    normalize(r)
                } else {
                    [0.0; 3]
                };
                for j in 0..rings {
                    let v = scale(radial, ring_spacing * j as f64);
                    for i in 0..count {
                        if i == 0 && j == 0 {
                            continue;
                        }
                        let a = (step * i as f64).to_radians();
                        out.push(Box::new(move |s: &Shape| {
                            let moved = if j > 0 { s.translate(v).map_err(err)? } else { s.clone() };
                            if i > 0 { moved.rotate(ax, a).map_err(err) } else { Ok(moved) }
                        }));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Extrusión. Si resta o interseca y hacia ese lado no toca el sólido (un
    /// bolsillo dibujado sobre una cara apunta hacia afuera), se da vuelta sola.
    /// Chapa de la que sale una operación: la última antes de `id`.
    fn sheet_params(&self, id: FeatureId) -> Option<(f64, f64, f64)> {
        let end = self.doc.index_of(id)?;
        self.doc.features[..end].iter().rev().find_map(|f| match &f.kind {
            FeatureKind::SheetMetal { thickness, radius, k_factor, .. } if !f.suppressed => Some((*thickness, *radius, *k_factor)),
            _ => None,
        })
    }

    /// Volver a doblar: lo que se le cortó al desarrollo (una pieza de «Desarrollo plano»)
    /// se lleva a la pieza doblada y se le resta ahí; los cortes que cruzan un doblez lo
    /// siguen. Cuenta la huella de cada corte en el plano (se toma de lado a lado). Sin
    /// `keep`, la pieza plana deja de estar.
    fn refold(&mut self, id: FeatureId, flat: Option<FeatureId>, keep: bool) -> R<()> {
        let fid = match flat {
            Some(x) => x,
            None => self
                .doc
                .features
                .iter()
                .take_while(|g| g.id != id)
                .filter(|g| matches!(g.kind, FeatureKind::FlatSolid { .. }) && self.ev.flats.contains_key(&g.id))
                .last()
                .map(|g| g.id)
                .ok_or("hace falta un «Desarrollo plano» antes")?,
        };
        let rec = self.ev.flats.get(&fid).cloned().ok_or("ese desarrollo no está calculado")?;
        let flat_part = self.ev.parts.iter().find(|p| p.id.feature == fid).ok_or("la pieza del desarrollo ya no está")?.shape.clone();
        if !self.ev.parts.iter().any(|p| p.id == rec.source) {
            return Err("la pieza doblada ya no está".into());
        }
        let t = rec.thickness;
        let removed = rec.original.cut(&flat_part).map_err(err)?.solids().map_err(err)?;
        // Cada corte: su huella (las caras que miran abajo), en el plano del desarrollo
        let mut tools = Vec::new();
        let step = t.clamp(0.2, 1.0);
        for piece in &removed {
            let faces = piece.faces().map_err(err)?;
            for (j, fi) in faces.iter().enumerate() {
                if fi.surface != SurfaceKind::Plane || fi.normal[2] > -0.999 {
                    continue;
                }
                let fs = piece.face_shape(j).map_err(err)?;
                let mut pieces2 = Vec::new();
                for (k, ed) in fs.edges().map_err(err)?.iter().enumerate() {
                    let pts: Vec<P3> = if ed.curve == cad_occt::CurveKind::Line {
                        vec![ed.start, ed.end]
                    } else {
                        fs.edge_shape(k).and_then(|e| e.sample_curve(33)).map_err(err)?.into_iter().map(|(p, _)| p).collect()
                    };
                    pieces2.push(pts.into_iter().map(|p| [p[0] - rec.shift[0], p[1] - rec.shift[1]]).collect::<Vec<P2>>());
                }
                let loops: Vec<Vec<P2>> = crate::sheet::chain_loops(&pieces2).into_iter().filter(|l| l.len() > 3).collect();
                if loops.is_empty() {
                    continue;
                }
                let area = |l: &Vec<P2>| l.windows(2).map(|w| w[0][0] * w[1][1] - w[1][0] * w[0][1]).sum::<f64>().abs() / 2.0;
                let outer = (0..loops.len()).max_by(|&a, &b| area(&loops[a]).total_cmp(&area(&loops[b]))).unwrap();
                let mut tool: Option<Shape> = None;
                for (li, l) in loops.iter().enumerate() {
                    // Puntos seguidos (a lo sumo `step`), así el corte sigue la curva de los dobleces
                    let mut dense: Vec<P2> = Vec::new();
                    for w in l.windows(2) {
                        let d = ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
                        let n = (d / step).ceil().max(1.0) as usize;
                        for s in 0..n {
                            let a = s as f64 / n as f64;
                            dense.push([w[0][0] + (w[1][0] - w[0][0]) * a, w[0][1] + (w[1][1] - w[0][1]) * a]);
                        }
                    }
                    if dense.len() < 3 {
                        continue;
                    }
                    let both = crate::sheet::refold_points(&rec.folded, rec.k_factor, Some(t), None, &dense)?;
                    // De un poco afuera de un lado a un poco afuera del otro: el corte queda limpio
                    let ring = |side: f64| -> R<Shape> {
                        let pts: Vec<P3> = both.iter().map(|(a, b)| add(if side > 0.0 { *a } else { *b }, scale(sub(*a, *b), 0.1 * side))).collect();
                        let lines: Vec<Curve> = (0..pts.len())
                            .map(|k| (pts[k], pts[(k + 1) % pts.len()]))
                            .filter(|(a, b)| norm(sub(*b, *a)) > 1e-9)
                            .map(|(a, b)| Curve::Line(a, b))
                            .collect();
                        Shape::wire(&lines).map_err(err)
                    };
                    let solid = Shape::loft(&[ring(1.0)?, ring(-1.0)?], true, true).map_err(err)?;
                    tool = Some(match (tool, li == outer) {
                        (None, _) => solid,
                        (Some(acc), true) => solid.cut(&acc).map_err(err)?,
                        (Some(acc), false) => acc.cut(&solid).map_err(err)?,
                    });
                }
                tools.extend(tool);
            }
        }
        if tools.is_empty() {
            self.warn("al desarrollo no se le cortó nada: no hay qué volver a doblar".into());
        } else {
            let shape = if tools.len() == 1 { tools.pop().unwrap() } else { fuse(tools)? };
            let tags = (0..shape.face_count()).map(|k| vec![tag(id, format!("corte:{k}"))]).collect();
            let tool = Tagged { shape, tags };
            self.ev.tools.insert(id, (tool.clone(), BodyOp::Cut));
            let saved = std::mem::replace(&mut self.scope, vec![rec.source]);
            let r = self.apply(id, tool, BodyOp::Cut);
            self.scope = saved;
            r?;
        }
        if !keep && let Some(i) = self.ev.parts.iter().position(|p| p.id.feature == fid) {
            self.ev.parts.remove(i);
            self.sync();
        }
        Ok(())
    }

    /// Doblez y pared de una pestaña desde la arista `edge` (recta, entre la
    /// cara grande de la chapa y su canto). Devuelve la herramienta y la pieza.
    fn flange_tool(&self, id: FeatureId, edge: &EdgeRef, length: f64, angle: f64, flip: bool, radius: Option<f64>) -> R<(Tagged, PartId, FlangeGeom)> {
        if !(angle > 0.0 && angle <= 180.0) {
            return Err("el ángulo va entre 0 y 180° (180° es un dobladillo)".into());
        }
        if length < 0.0 {
            return Err("el largo no puede ser negativo".into());
        }
        let i = self.edge("edge", edge)?;
        let body = self.body()?;
        let info = body.edge_info(i).map_err(err)?;
        if info.curve == cad_occt::CurveKind::Circle {
            return self.flange_tool_curved(id, i, &info, length, angle, flip, radius);
        }
        if info.curve != cad_occt::CurveKind::Line {
            return Err("la pestaña sale de una arista recta o de un arco de círculo".into());
        }
        let dir = normalize(sub(info.end, info.start));
        let faces: Vec<(usize, cad_occt::FaceInfo)> =
            body.edge_faces(i).map_err(err)?.into_iter().filter_map(|k| body.face_info(k).ok().map(|x| (k, x))).collect();
        if faces.len() != 2 || faces.iter().any(|(_, x)| x.surface != cad_occt::SurfaceKind::Plane) {
            return Err("la arista tiene que estar entre dos caras planas de la chapa".into());
        }
        // El canto es la cara angosta (su ancho es el espesor)
        let width = |x: &cad_occt::FaceInfo| x.area / info.length.max(1e-9);
        let (side, top) = if width(&faces[0].1) <= width(&faces[1].1) { (&faces[0], &faces[1]) } else { (&faces[1], &faces[0]) };
        let t = self.sheet_params(id).map(|p| p.0).unwrap_or_else(|| width(&side.1));
        let r = radius.or(self.sheet_params(id).map(|p| p.1)).unwrap_or(t);
        if r < 0.0 {
            return Err("el radio no puede ser negativo".into());
        }
        let r = closed_hem(r, t, angle);
        let n = normalize(top.1.normal);
        let m = normalize(side.1.normal);
        if dot(n, m).abs() > 1e-3 || dot(n, dir).abs() > 1e-3 || dot(m, dir).abs() > 1e-3 {
            return Err("la arista tiene que ser de un canto recto de la chapa".into());
        }
        // Hacia dónde dobla: el lado de la cara de la arista, o el otro
        let b = if flip { scale(n, -1.0) } else { n };
        // El eje queda a un radio del borde del canto de ese lado
        let edge_on_b = if flip { sub(info.start, scale(n, t)) } else { info.start };
        let axis = Axis { origin: add(edge_on_b, scale(b, r)), dir };
        // Girar el canto del lado del material (−b) hacia afuera (m)
        let sign = if dot(cross(dir, scale(b, -1.0)), m) >= 0.0 { 1.0 } else { -1.0 };
        let a = sign * angle.to_radians();
        // El canto a lo largo de la arista y a través del espesor. No la cara del
        // cuerpo: junto a otra pestaña se funde con la tapa de su doblez (son
        // coplanares) y se revolucionaría todo eso
        let below = scale(n, -t);
        let face = Shape::polygon(&[info.start, info.end, add(info.end, below), add(info.start, below)]).map_err(err)?;
        let bend = face.revolve(axis, a).map_err(err)?;
        let shape = if length > 0.0 {
            let rot = cad_occt::rotation_matrix(axis, a);
            let d = [0, 1, 2].map(|k| rot[k][0] * m[0] + rot[k][1] * m[1] + rot[k][2] * m[2]);
            let wall = face.rotate(axis, a).map_err(err)?.prism(scale(d, length)).map_err(err)?;
            bend.union(&wall).map_err(err)?
        } else {
            bend
        };
        let part = self.ev.part_of_face(side.0).ok_or("la arista no es de ninguna pieza")?;
        let tags = (0..shape.face_count()).map(|k| vec![tag(id, format!("pestaña:{k}"))]).collect();
        let g = FlangeGeom { start: info.start, end: info.end, dir, n, m, t, r, b, angle, length, curved: false };
        Ok((Tagged { shape, tags }, part, g))
    }

    /// Pestaña desde una arista circular (el borde de un disco o de un agujero): el corte de la
    /// pestaña (doblez y pared, en el plano que pasa por el eje del círculo) girado a lo largo
    /// de la arista. La pared queda cónica (cilíndrica a 90°). Esa chapa se estira al doblarse:
    /// no entra en el desarrollo.
    #[allow(clippy::too_many_arguments)]
    fn flange_tool_curved(&self, id: FeatureId, i: usize, info: &cad_occt::EdgeInfo, length: f64, angle: f64, flip: bool, radius: Option<f64>) -> R<(Tagged, PartId, FlangeGeom)> {
        let body = self.body()?;
        let (center, axis_c, _) = info.circle.ok_or("la arista curva tiene que ser un arco de círculo")?;
        let ac = normalize(axis_c);
        let faces: Vec<(usize, cad_occt::FaceInfo)> =
            body.edge_faces(i).map_err(err)?.into_iter().filter_map(|k| body.face_info(k).ok().map(|x| (k, x))).collect();
        let top = faces.iter().find(|(_, x)| x.surface == cad_occt::SurfaceKind::Plane);
        let side = faces.iter().find(|(k, x)| top.is_none_or(|t| t.0 != *k) && x.surface == cad_occt::SurfaceKind::Cylinder);
        let (Some(top), Some(side)) = (top, side) else {
            return Err("la arista curva tiene que estar entre la cara plana de la chapa y su canto".into());
        };
        let n = normalize(top.1.normal);
        if dot(n, ac).abs() < 0.999 {
            return Err("el círculo de la arista tiene que estar en el plano de la chapa".into());
        }
        let t = self.sheet_params(id).map(|p| p.0).unwrap_or(side.1.area / info.length.max(1e-9));
        let r = radius.or(self.sheet_params(id).map(|p| p.1)).unwrap_or(t);
        if r < 0.0 {
            return Err("el radio no puede ser negativo".into());
        }
        // Con radio cero un borde del corte caería sobre el eje del doblez (un arco sin radio)
        let r = closed_hem(r, t, angle).max(t * 1e-3);
        let flat = |v: P3| sub(v, scale(ac, dot(v, ac)));
        let p0 = info.start;
        let radial = normalize(flat(sub(p0, center)));
        // Hacia afuera del canto: lejos del eje (borde de un disco) o hacia él (borde de un agujero)
        let away = dot(side.1.normal, flat(sub(side.1.point, center))) > 0.0;
        let m = if away { radial } else { scale(radial, -1.0) };
        let dir = normalize(cross(ac, radial));
        let b = if flip { scale(n, -1.0) } else { n };
        let edge_on_b = if flip { sub(p0, scale(n, t)) } else { p0 };
        let bend_axis = Axis { origin: add(edge_on_b, scale(b, r)), dir };
        let sign = if dot(cross(dir, scale(b, -1.0)), m) >= 0.0 { 1.0 } else { -1.0 };
        let a = sign * angle.to_radians();
        let turn = |p: P3, th: f64| {
            let k = cad_occt::rotation_matrix(bend_axis, th);
            [0, 1, 2].map(|j| k[j][0] * p[0] + k[j][1] * p[1] + k[j][2] * p[2] + k[j][3])
        };
        // El corte: del borde (A arriba, B abajo) doblado `a` y la pared a lo largo de `d`
        let (pa, pb) = (p0, add(p0, scale(n, -t)));
        let (pa2, pb2) = (turn(pa, a), turn(pb, a));
        let mut ring = vec![Curve::Arc(pa, turn(pa, a / 2.0), pa2)];
        if length > 0.0 {
            let rot = cad_occt::rotation_matrix(bend_axis, a);
            let d = [0, 1, 2].map(|k| rot[k][0] * m[0] + rot[k][1] * m[1] + rot[k][2] * m[2]);
            let (qa, qb) = (add(pa2, scale(d, length)), add(pb2, scale(d, length)));
            ring.extend([Curve::Line(pa2, qa), Curve::Line(qa, qb), Curve::Line(qb, pb2)]);
        } else {
            ring.push(Curve::Line(pa2, pb2));
        }
        ring.extend([Curve::Arc(pb2, turn(pb, a / 2.0), pb), Curve::Line(pb, pa)]);
        let section = Shape::face(&[ring]).map_err(err)?;
        // A lo largo de toda la arista, desde su comienzo hacia donde sigue
        let ang = |u: P3, v: P3| dot(cross(u, v), ac).atan2(dot(u, v));
        let sweep = if info.closed {
            2.0 * std::f64::consts::PI
        } else {
            let (u, w, v) = (flat(sub(info.start, center)), flat(sub(info.mid, center)), flat(sub(info.end, center)));
            ang(u, w) + ang(w, v)
        };
        if sweep.abs() < 1e-9 {
            return Err("la arista curva no tiene largo".into());
        }
        let around = if sweep > 0.0 { Axis { origin: center, dir: ac } } else { Axis { origin: center, dir: scale(ac, -1.0) } };
        let shape = section.revolve(around, sweep.abs()).map_err(err)?;
        let part = self.ev.part_of_face(side.0).ok_or("la arista no es de ninguna pieza")?;
        let tags = (0..shape.face_count()).map(|k| vec![tag(id, format!("pestaña:{k}"))]).collect();
        let g = FlangeGeom { start: info.start, end: info.end, dir, n, m, t, r, b, angle, length, curved: true };
        Ok((Tagged { shape, tags }, part, g))
    }

    /// Esquinas cerradas: en cada extremo que se junta con otra pestaña de la
    /// misma pieza (las dos a 90°, hacia el mismo lado, mismo espesor y radio),
    /// la extensión de esta pared hasta tapar el canto de la otra y la de la
    /// otra hasta quedar a `gap` de esta. Con otras pestañas, aviso.
    fn closed_corners(&self, part: PartId, g: &FlangeGeom, gap: f64) -> R<Vec<Shape>> {
        let tol = 1e-6 * (1.0 + norm(sub(g.end, g.start)));
        let right = |a: f64| (a - 90.0).abs() < 1e-6;
        let mut out = Vec::new();
        // La pared ocupa, desde la arista del lado del doblez, [R, R + t] hacia
        // afuera del canto y [R, R + largo] hacia donde dobla
        let base = |e: P3, b: P3, n: P3, t: f64| if dot(b, n) > 0.0 { e } else { sub(e, scale(n, t)) };
        let slab = |p0: P3, a: P3, a0: f64, a1: f64, c: P3, c0: f64, c1: f64, h: P3, h0: f64, h1: f64| -> R<Shape> {
            let at = |x: f64, y: f64| add(add(add(p0, scale(a, x)), scale(c, y)), scale(h, h0));
            Shape::polygon(&[at(a0, c0), at(a1, c0), at(a1, c1), at(a0, c1)]).map_err(err)?.prism(scale(h, h1 - h0)).map_err(err)
        };
        for (e, sigma) in [(g.start, -1.0), (g.end, 1.0)] {
            let u = scale(g.dir, sigma);
            for other in self.ev.bends.iter().filter(|b| b.part == part) {
                let Some(ue) = [(other.start, -1.0), (other.end, 1.0)]
                    .iter()
                    .find(|(p, _)| norm(sub(*p, e)) < tol)
                    .map(|(_, s)| scale(normalize(sub(other.end, other.start)), *s))
                else {
                    continue;
                };
                // Pestañas en ángulo recto entre sí: el extremo de cada una apunta afuera de la otra
                if dot(u, other.outward) < 0.99 || dot(ue, g.m) < 0.99 {
                    continue;
                }
                if !right(g.angle) || !right(other.angle) || dot(g.b, other.bend) < 0.999 || (g.t - other.thickness).abs() > tol || (g.r - other.radius).abs() > tol {
                    self.warn("la esquina cerrada sale solo con dos pestañas a 90° hacia el mismo lado, del mismo espesor y radio".into());
                    continue;
                }
                let (r, t) = (g.r, g.t);
                let p0 = base(e, g.b, g.n, t);
                // Esta: hasta tapar el canto de la otra
                out.push(slab(p0, g.m, r, r + t, u, 0.0, r + t, g.b, r, r + g.length)?);
                // La otra: hasta quedar a la holgura de esta
                if r - gap > 1e-6 {
                    out.push(slab(p0, other.outward, r, r + t, ue, 0.0, r - gap, g.b, r, r + other.length)?);
                }
            }
        }
        Ok(out)
    }

    /// Alivios de una pestaña, para restar después de unirla: en cada extremo,
    /// si se junta con el doblez de otra pestaña, el alivio de esquina
    /// (centrado en el vértice, a través del espesor); si no, y la chapa sigue
    /// al lado del doblez (esquina hacia adentro), una ranura desde el canto
    /// hasta pasado el doblez. Sin alivios que hacer, `None`.
    #[allow(clippy::too_many_arguments)]
    fn flange_reliefs(
        &self,
        id: FeatureId,
        part: PartId,
        g: &FlangeGeom,
        relief: BendRelief,
        relief_width: Option<f64>,
        corner: CornerRelief,
        corner_size: Option<f64>,
    ) -> R<Option<Tagged>> {
        let plate = &self.ev.parts.iter().find(|p| p.id == part).ok_or("la pieza de la chapa no está")?.shape;
        let scale_len = norm(sub(g.end, g.start)).max(g.t);
        let tol = 1e-6 * (1.0 + scale_len);
        let eps = (g.t * 0.05).max(1e-3);
        // Prisma a través del espesor (de un poco arriba de la cara de la arista
        // a un poco abajo de la otra) desde un contorno en el plano de la cara
        let through = |pts: &[P3]| -> R<Shape> {
            let lifted: Vec<P3> = pts.iter().map(|p| add(*p, scale(g.n, eps))).collect();
            Shape::polygon(&lifted).map_err(err)?.prism(scale(g.n, -(g.t + 2.0 * eps))).map_err(err)
        };
        // `seam`: hacia dónde queda la costura del cilindro (en un plano de una
        // cara, la booleana da un sólido al revés)
        let disk = |c: P3, radius: f64, seam: P3| -> R<Shape> {
            let frame = Frame { origin: add(c, scale(g.n, eps)), z: scale(g.n, -1.0), x: seam };
            Shape::cylinder(frame, radius, g.t + 2.0 * eps).map_err(err)
        };
        let mut cuts: Vec<Shape> = Vec::new();
        for (e, sigma) in [(g.start, -1.0), (g.end, 1.0)] {
            let u = scale(g.dir, sigma);
            // ¿Termina en el doblez de otra pestaña (no paralela) de la misma pieza?
            let meets = self.ev.bends.iter().any(|b| {
                b.part == part
                    && b.feature != id
                    && dot(normalize(sub(b.end, b.start)), g.dir).abs() < 0.99
                    && [b.start, b.end].iter().any(|p| {
                        let d = sub(*p, e);
                        let along = dot(d, g.n);
                        norm(sub(d, scale(g.n, along))) < tol && along.abs() <= g.t + tol
                    })
            });
            if meets {
                let rho = corner_size.unwrap_or(g.t);
                if rho <= 0.0 && corner != CornerRelief::None {
                    return Err("el alivio de esquina tiene que ser mayor que cero".into());
                }
                match corner {
                    CornerRelief::None => {}
                    // Costura hacia el hueco de la esquina (pasado el extremo, afuera del canto)
                    CornerRelief::Round => cuts.push(disk(e, rho, normalize(add(u, g.m)))?),
                    CornerRelief::Square => {
                        let (a, b) = (scale(g.dir, rho), scale(g.m, rho));
                        cuts.push(through(&[sub(sub(e, a), b), sub(add(e, a), b), add(add(e, a), b), add(sub(e, a), b)])?);
                    }
                }
                continue;
            }
            if relief == BendRelief::None {
                continue;
            }
            let w = relief_width.unwrap_or(g.t);
            if w <= 0.0 {
                return Err("el ancho del alivio tiene que ser mayor que cero".into());
            }
            // Material al lado del doblez: un cubito pasado el extremo, afuera del canto
            let d = (g.t.min(w) * 0.25).max(1e-4);
            let probe = add(add(add(e, scale(g.n, -g.t / 2.0)), scale(u, d)), scale(g.m, d));
            let frame = Frame { origin: sub(probe, [d / 4.0; 3]), ..Frame::WORLD };
            let cube = Shape::make_box(frame, d / 2.0, d / 2.0, d / 2.0).map_err(err)?;
            let touches = plate.intersect(&cube).ok().and_then(|s| s.mass().ok()).is_some_and(|m| m.volume > 1e-12);
            if !touches {
                continue;
            }
            // Desde un poco adentro del canto hasta pasado el doblez (R + t)
            let (inner, outer) = (-w / 2.0, g.r + g.t + w / 2.0);
            let at = |a: f64, b: f64| add(add(e, scale(u, a)), scale(g.m, b));
            match relief {
                BendRelief::Rectangle => cuts.push(through(&[at(0.0, inner), at(w, inner), at(w, outer), at(0.0, outer)])?),
                BendRelief::Obround => {
                    let end = outer - w / 2.0;
                    let slot = through(&[at(0.0, inner), at(w, inner), at(w, end), at(0.0, end)])?;
                    cuts.push(slot.union(&disk(at(w / 2.0, end), w / 2.0, g.m)?).map_err(err)?);
                }
                BendRelief::None => {}
            }
        }
        if cuts.is_empty() {
            return Ok(None);
        }
        let shape = if cuts.len() == 1 { cuts.pop().unwrap() } else { Shape::fuse_all(&cuts).map_err(err)? };
        let tags = (0..shape.face_count()).map(|k| vec![tag(id, format!("alivio:{k}"))]).collect();
        Ok(Some(Tagged { shape, tags }))
    }

    fn extrude(&self, id: FeatureId, e: &Extrude) -> R<Tagged> {
        let tool = self.extrude_dir(id, e, e.reverse)?;
        let auto_flip = matches!(e.op, BodyOp::Cut | BodyOp::Intersect)
            && matches!(e.extent, Extent::Blind { .. } | Extent::ThroughAll);
        // Si no toca el sólido, prueba hacia el otro lado; si la prueba falla
        // (la booleana no sale) no se sabe: queda como se pidió
        let misses = |t: &Tagged| -> Option<bool> {
            let body = self.ev.body.as_ref()?;
            let m = body.intersect(&t.shape).ok()?.mass().ok()?;
            Some(m.volume.abs() < 1e-9)
        };
        if auto_flip && misses(&tool) == Some(true) {
            let handles = self.handles.borrow().clone();
            if let Ok(other) = self.extrude_dir(id, e, !e.reverse)
                && misses(&other) == Some(false)
            {
                return Ok(other);
            }
            // Tampoco toca hacia el otro lado: queda el sentido pedido (y su flecha)
            *self.handles.borrow_mut() = handles;
        }
        Ok(tool)
    }

    fn extrude_dir(&self, id: FeatureId, e: &Extrude, reverse: bool) -> R<Tagged> {
        let plane = self.ev.sketches.get(&e.sketch).ok_or("el sketch no está calculado")?.plane;
        let (faces, entities, samples) = self.profile(e.sketch, &e.regions)?;
        let faces = thin_faces(faces, e.thin, |m| self.warn(m))?;
        // La dirección: la normal del plano o la propia (que no puede ir a lo largo del plano)
        let dir = match &e.direction {
            None => plane.normal,
            Some(a) => {
                let d = normalize(self.axis("direction", a)?.dir);
                if dot(d, plane.normal).abs() < 1e-3 {
                    return Err("la dirección no puede ir a lo largo del plano del sketch".into());
                }
                // Hacia el lado de la normal (el sentido lo da «hacia el otro lado»)
                if dot(d, plane.normal) < 0.0 { scale(d, -1.0) } else { d }
            }
        };
        let mut n = if reverse { scale(dir, -1.0) } else { dir };
        let drafted = e.draft.abs() > 1e-9;
        if drafted && e.direction.is_some() {
            return Err("el desmolde va con la dirección normal al plano".into());
        }
        // Hasta el escaneo: su sólido y la distancia al primer choque
        let mut up_to_scan: Option<(Shape, f64)> = None;
        // Hasta una cara curva: la cara extendida, que corta el prisma
        let mut up_to_sheet: Option<Shape> = None;
        // Hasta una cara plana inclinada: su plano (punto y normal), para nombrar la tapa
        let mut up_to_plane: Option<(P3, P3)> = None;
        // Tramos (desde, largo) a lo largo de `n`; con desmolde, cada lado aparte
        // (las paredes se angostan a partir del plano del sketch)
        let segments: Vec<(f64, f64)> = match &e.extent {
            Extent::Blind { distance } => vec![(0.0, *distance)],
            Extent::Symmetric { distance } if drafted => vec![(0.0, distance / 2.0), (0.0, -distance / 2.0)],
            Extent::Symmetric { distance } => vec![(-distance / 2.0, *distance)],
            Extent::TwoSides { distance, second } if drafted => vec![(0.0, *distance), (0.0, -second)],
            Extent::TwoSides { distance, second } => vec![(-second, distance + second)],
            Extent::ThroughAll => {
                let body = self.body()?;
                let m = body.bbox().map_err(err)?;
                let center = scale(add(m.bbox_min, m.bbox_max), 0.5);
                vec![(0.0, self.diag() * 2.0 + 2.0 * norm(sub(center, plane.origin)))]
            }
            Extent::UpToFace { face, offset } => {
                let i = self.face("extent", face)?;
                let body = self.body()?;
                let info = body.face_info(i).map_err(err)?;
                if info.surface == SurfaceKind::Plane && dot(info.normal, plane.normal).abs() > 0.999 {
                    // Paralela al sketch: tapa plana, a lo que se avanza por `n` hasta ella
                    let d = dot(sub(info.point, plane.origin), plane.normal) / dot(n, plane.normal);
                    if d.abs() < 1e-9 {
                        return Err("la cara está sobre el plano del sketch".into());
                    }
                    if d < 0.0 {
                        n = scale(n, -1.0);
                    }
                    if d.abs() - offset <= 1e-9 {
                        return Err("con esa separación la extrusión no llega a empezar".into());
                    }
                    vec![(0.0, d.abs() - offset)]
                } else {
                    // Inclinada o curva: un prisma que la pasa entera, partido
                    // por la cara extendida (corrida `offset` hacia atrás)
                    if info.surface == SurfaceKind::Plane && dot(info.normal, n).abs() < 1e-3 {
                        return Err("la cara va a lo largo de la dirección de la extrusión: no la tapa".into());
                    }
                    if dot(sub(info.point, plane.origin), n) < 0.0 {
                        n = scale(n, -1.0);
                    }
                    let fm = body.face_shape(i).and_then(|s| s.bbox()).map_err(err)?;
                    let corners = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { fm.bbox_min[a] } else { fm.bbox_max[a] }));
                    let mut reach = corners.map(|c| dot(sub(c, plane.origin), n)).fold(0.0, f64::max);
                    // El perfil entero: hasta dónde lo alcanza el plano extendido
                    let boxes: Vec<_> = faces.iter().filter_map(|f| f.bbox().ok()).collect();
                    let mut size = 0.0f64;
                    if !boxes.is_empty() {
                        let lo = boxes.iter().fold([f64::INFINITY; 3], |a, m| [0, 1, 2].map(|k| a[k].min(m.bbox_min[k])));
                        let hi = boxes.iter().fold([f64::NEG_INFINITY; 3], |a, m| [0, 1, 2].map(|k| a[k].max(m.bbox_max[k])));
                        size = norm(sub(hi, lo)) + norm(sub(scale(add(lo, hi), 0.5), info.point));
                        if info.surface == SurfaceKind::Plane {
                            for k in 0..8 {
                                let c = [0, 1, 2].map(|a| if k >> a & 1 == 0 { lo[a] } else { hi[a] });
                                reach = reach.max(dot(sub(info.point, c), info.normal) / dot(n, info.normal));
                            }
                        }
                    }
                    reach += (-offset).max(0.0);
                    let ext = self.diag().max(norm(sub(fm.bbox_max, fm.bbox_min))).max(size * 2.0);
                    let mut sheet = body.face_shape(i).and_then(|s| s.extend_face(ext)).map_err(err)?;
                    if offset.abs() > 1e-12 {
                        sheet = sheet.translate(scale(n, -offset)).map_err(err)?;
                    }
                    if info.surface == SurfaceKind::Plane {
                        up_to_plane = Some((sub(info.point, scale(n, *offset)), info.normal));
                    }
                    up_to_sheet = Some(sheet);
                    vec![(0.0, reach * 1.05 + self.diag() * 1e-3 + 1.0)]
                }
            }
            Extent::UpToVertex { point } => {
                let p = self.point("extent", point)?;
                let d = dot(sub(p, plane.origin), n);
                if d.abs() < 1e-9 {
                    return Err("el punto está sobre el plano del sketch".into());
                }
                if d < 0.0 {
                    n = scale(n, -1.0);
                }
                vec![(0.0, d.abs())]
            }
            Extent::UpToScan { mesh, .. } => {
                // Hacia donde los rayos desde el perfil encuentran el escaneo;
                // un prisma que lo pasa entero, menos el escaneo (ya corrido
                // la separación), y queda lo que arranca en el perfil
                let solid = scan_solid(mesh.as_ref())?;
                // Los rayos salen del plano de arranque (corrido `start`)
                let shift = scale(plane.normal, e.start);
                let from: Vec<P3> = samples.iter().chain(entities.iter().map(|(_, p, _)| p)).map(|p| add(*p, shift)).collect();
                let first = |dir: P3| from.iter().filter_map(|p| solid.ray_hit(*p, dir)).fold(f64::INFINITY, f64::min);
                let (ahead, behind) = (first(n), first(scale(n, -1.0)));
                let hit = if !ahead.is_finite() && behind.is_finite() {
                    n = scale(n, -1.0);
                    behind
                } else if !ahead.is_finite() {
                    return Err("el perfil no apunta al escaneo".into());
                } else {
                    ahead
                };
                let m = solid.bbox().map_err(err)?;
                let corners = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { m.bbox_min[a] } else { m.bbox_max[a] }));
                let reach = corners.map(|c| dot(sub(c, add(plane.origin, shift)), n)).fold(0.0, f64::max);
                // El choque, medido desde el plano del sketch
                up_to_scan = Some((solid, e.start / dot(n, plane.normal) + hit));
                vec![(0.0, reach * 1.05 + self.diag() * 1e-3 + 1.0)]
            }
            Extent::UpToNext => {
                // La primera cara que cruzan los rayos desde el perfil
                // (desde el plano de arranque: lo que queda detrás no cuenta)
                let body = self.body()?;
                let shift = scale(plane.normal, e.start);
                let from = samples.iter().chain(entities.iter().map(|(_, p, _)| p)).map(|p| add(*p, shift));
                let t = from.filter_map(|p| body.ray_hit(p, n)).fold(f64::INFINITY, f64::min);
                if !t.is_finite() {
                    return Err("no hay ninguna cara del sólido hacia ese lado".into());
                }
                // Medido desde el plano del sketch (abajo se descuenta el arranque)
                vec![(0.0, e.start / dot(n, plane.normal) + t)]
            }
        };
        // Desde un plano corrido: lo ciego se corre entero; lo que va «hasta» algo se acorta
        let segments: Vec<(f64, f64)> = if e.start.abs() < 1e-12 {
            segments
        } else {
            // El corrimiento es sobre la normal del plano: medido a lo largo de `n`
            let s = e.start / dot(n, plane.normal);
            let up_to = matches!(e.extent, Extent::UpToFace { .. } | Extent::UpToVertex { .. } | Extent::UpToNext);
            let v: Vec<(f64, f64)> = segments.into_iter().map(|(a, l)| if up_to { (a + s, l - s) } else { (a + s, l) }).collect();
            if up_to && v.iter().any(|(_, l)| *l <= 1e-9) {
                return Err("arranca más allá de donde tiene que llegar: achicar «desde el plano a»".into());
            }
            v
        };
        if segments.iter().all(|(_, l)| l.abs() < 1e-9) {
            return Err("distancia cero".into());
        }
        // La flecha, desde el centro del perfil (de la caja que lo envuelve)
        let boxes: Vec<_> = faces.iter().filter_map(|f| f.bbox().ok()).collect();
        let origin = if boxes.is_empty() {
            plane.origin
        } else {
            let lo = boxes.iter().fold([f64::INFINITY; 3], |a, m| [0, 1, 2].map(|k| a[k].min(m.bbox_min[k])));
            let hi = boxes.iter().fold([f64::NEG_INFINITY; 3], |a, m| [0, 1, 2].map(|k| a[k].max(m.bbox_max[k])));
            scale(add(lo, hi), 0.5)
        };
        let (length, kind) = match &e.extent {
            Extent::Blind { distance } => (*distance, HandleKind::Blind),
            Extent::Symmetric { distance } => (distance / 2.0, HandleKind::Symmetric),
            Extent::TwoSides { distance, .. } => (*distance, HandleKind::TwoSides),
            _ => (segments.iter().map(|(s, l)| s + l).fold(0.0, f64::max), HandleKind::Fixed),
        };
        self.set_handle(Handle::arrow(origin, n, length, reverse, kind));
        let mut solids = Vec::new();
        if drafted {
            // El desmolde de OCCT no sabe de agujeros: cada contorno aparte. El
            // de afuera se angosta y los agujeros se agrandan (el material se
            // angosta igual); delgada: la pared de cada contorno, pareja, se
            // inclina con él. Cada tramo de la extrusión sobre caras sin
            // agujeros y unidos antes de restar (los anillos no se unían).
            let along = |f: &Shape, angle: f64| -> R<Shape> {
                let mut parts = Vec::new();
                for &(start, length) in &segments {
                    if length.abs() < 1e-9 {
                        continue;
                    }
                    let f = if start != 0.0 { f.translate(scale(n, start)).map_err(err)? } else { f.clone() };
                    // La cara mira hacia la normal del plano: la altura lleva el signo del lado
                    let height = if dot(n, plane.normal) > 0.0 { length } else { -length };
                    parts.push(f.draft_prism(height, angle).map_err(err)?);
                }
                fuse(parts)
            };
            let a = e.draft.to_radians();
            for (outer, holes) in self.profile_loops(e.sketch, &e.regions)? {
                let contours = std::iter::once((outer, a)).chain(holes.into_iter().map(|h| (h, -a)));
                match e.thin.filter(|t| *t > 0.0) {
                    None => {
                        let mut contours = contours;
                        let (outer, a) = contours.next().ok_or("región sin contorno")?;
                        let mut solid = along(&outer, a)?;
                        for (hole, a) in contours {
                            solid = solid.cut(&along(&hole, a)?).map_err(err)?;
                        }
                        solids.push(solid);
                    }
                    Some(t) => {
                        for (c, a) in contours {
                            let mut wall = along(&c.offset_face(t / 2.0).map_err(err)?, a)?;
                            match c.offset_face(-t / 2.0) {
                                Ok(inner) => wall = wall.cut(&along(&inner, a)?).map_err(err)?,
                                Err(_) => self.warn(format!("una región es más angosta que la pared de {t} mm: quedó llena")),
                            }
                            solids.push(wall);
                        }
                    }
                }
            }
        } else {
            for f in &faces {
                for &(start, length) in &segments {
                    if length.abs() < 1e-9 {
                        continue;
                    }
                    let f = if start != 0.0 { f.translate(scale(n, start)).map_err(err)? } else { f.clone() };
                    solids.push(f.prism(scale(n, length)).map_err(err)?);
                }
            }
        }
        let mut shape = fuse(solids)?;
        let lo = segments.iter().map(|(s, l)| s.min(s + l)).fold(f64::INFINITY, f64::min);
        let mut hi = segments.iter().map(|(s, l)| s.max(s + l)).fold(f64::NEG_INFINITY, f64::max);
        if let Some(sheet) = &up_to_sheet {
            let s0 = segments.iter().map(|(s, _)| *s).fold(f64::INFINITY, f64::min);
            shape = until_sheet(&shape, sheet, add(plane.origin, scale(n, s0)), plane.normal)?;
        }
        if let Some((scan, hit)) = &up_to_scan {
            let s0 = segments.iter().map(|(s, _)| *s).fold(f64::INFINITY, f64::min);
            shape = until_scan(&shape, scan, add(plane.origin, scale(n, s0)), n, plane.normal)?;
            // Los laterales se marcan antes del escaneo
            hi = hit.max(1e-6);
        }
        // Tapas por su posición a lo largo de la dirección; laterales por la
        // entidad del sketch que barren (su punto medio, a media altura)
        let mut tags = vec![Vec::new(); shape.face_count()];
        let scale_tol = self.diag().max(hi - lo) * 1e-6;
        // Las tapas son paralelas al plano; su posición, medida a lo largo de `n`
        let along = dot(n, plane.normal);
        // «inicio» es la tapa de donde arranca la extrusión: con la distancia
        // negativa queda del otro lado
        let (first, last) = if segments.first().is_some_and(|(_, l)| *l < 0.0) { ("fin", "inicio") } else { ("inicio", "fin") };
        for (i, slot) in tags.iter_mut().enumerate() {
            let info = shape.face_info(i).map_err(err)?;
            if info.surface == SurfaceKind::Plane && dot(info.normal, plane.normal).abs() > 0.999 {
                let d = dot(sub(info.point, plane.origin), plane.normal) / along;
                if (d - lo).abs() <= scale_tol {
                    slot.push(tag(id, first));
                } else if (d - hi).abs() <= scale_tol {
                    slot.push(tag(id, last));
                }
            } else if let Some((p, m)) = up_to_plane
                && info.surface == SurfaceKind::Plane
                && dot(info.normal, m).abs() > 0.999
                && dot(sub(info.point, p), m).abs() <= scale_tol
            {
                // La tapa sobre la cara inclinada
                slot.push(tag(id, last));
            }
        }
        // Laterales: a media altura y, con pared delgada, a cada lado del
        // contorno; con desmolde, la pared se corrió hacia algún lado
        let half = e.thin.map_or(0.0, |t| t / 2.0);
        let sides: &[f64] = if half > 0.0 { &[half, -half] } else { &[0.0] };
        let tan = if drafted { e.draft.to_radians().tan().abs() } else { 0.0 };
        for (eid, p, nrm) in &entities {
            let heights: Vec<(f64, f64)> = if drafted {
                segments.iter().filter(|(_, l)| l.abs() > 1e-9).map(|(a, l)| (a + l / 2.0, (l / 2.0).abs() * tan)).collect()
            } else if let Some(sheet) = &up_to_sheet {
                // Hasta la cara: la mitad de lo que hay hasta ella desde este punto
                let from = add(*p, scale(n, lo));
                let t = sheet.ray_hit(from, n).unwrap_or(hi - lo);
                vec![(lo + t / 2.0, 0.0)]
            } else {
                vec![((lo + hi) / 2.0, 0.0)]
            };
            for &(h, d) in &heights {
                for &o in sides {
                    for o in if d > 0.0 { vec![o + d, o - d] } else { vec![o] } {
                        let probe = add(add(*p, scale(n, h)), scale(*nrm, o));
                        mark(&shape, &mut tags, probe, tag(id, format!("lado:{eid}")));
                    }
                }
            }
        }
        if up_to_scan.is_some() {
            // Lo que copia la piel del escaneo
            for slot in tags.iter_mut().filter(|t| t.is_empty()) {
                slot.push(tag(id, "escaneo"));
            }
        }
        Ok(Tagged { shape, tags })
    }

    /// Caras B-Rep de las regiones elegidas, el punto medio (en el mundo) de
    /// cada entidad que las borde y un punto interior de cada región.
    #[allow(clippy::type_complexity)]
    /// La revolución no puede tener perfil a los dos lados del eje: el sólido
    /// se cortaría a sí mismo. Tocarlo o estar sobre él está bien.
    fn check_revolve_profile(&self, sketch: FeatureId, sel: &RegionSelection, axis: Axis, thin: Option<f64>) -> R<()> {
        let s = self.ev.sketches.get(&sketch).ok_or("el sketch no está calculado")?;
        let n = s.plane.normal;
        let dir = normalize(axis.dir);
        // Eje perpendicular al plano del sketch: no hay lados
        if norm(cross(dir, n)) < 1e-9 {
            return Ok(());
        }
        let regions = self.selected_regions(s, sel)?;
        let size = regions.iter().flat_map(|r| r.outer.polygon.iter()).fold(1.0f64, |m, p| m.max(p[0].abs()).max(p[1].abs()));
        let tol = 1e-6 * size;
        let (mut lo, mut hi) = (0.0f64, 0.0f64);
        // Lo más cerca del eje que llega el perfil
        let mut near = f64::INFINITY;
        for r in &regions {
            for p in &r.outer.polygon {
                let w = s.plane.to_world(*p);
                let side = dot(cross(dir, sub(w, axis.origin)), n);
                lo = lo.min(side);
                hi = hi.max(side);
                near = near.min(side.abs());
            }
        }
        if lo < -tol && hi > tol {
            return Err("el perfil cruza el eje de revolución: el sólido se cortaría a sí mismo (dejar el perfil de un solo lado del eje)".into());
        }
        // Delgada: la pared crece medio espesor hacia cada lado del contorno
        let half = thin.map_or(0.0, |t| t / 2.0);
        if half > 0.0 && near < half - tol {
            return Err("con la pared delgada el perfil cruza el eje de revolución (alejarlo del eje o achicar el espesor)".into());
        }
        Ok(())
    }

    fn profile(&self, sketch: FeatureId, sel: &RegionSelection) -> R<(Vec<Shape>, Vec<(u32, P3, P3)>, Vec<P3>)> {
        let s = self.ev.sketches.get(&sketch).ok_or("el sketch no está calculado")?;
        let regions = self.selected_regions(s, sel)?;
        let faces = regions
            .iter()
            .map(|r| {
                let mut loops = vec![loop_curves(&s.sketch, &s.plane, &r.outer)?];
                for h in &r.holes {
                    loops.push(loop_curves(&s.sketch, &s.plane, h)?);
                }
                Shape::face(&loops).map_err(err)
            })
            .collect::<R<Vec<_>>>()?;
        // Un punto por tramo (una entidad partida por cruces deja varias caras)
        // con la normal de la curva ahí, en el plano
        let mut entities: Vec<(u32, P3, P3)> = Vec::new();
        for r in &regions {
            for l in std::iter::once(&r.outer).chain(&r.holes) {
                for piece in &l.pieces {
                    let Some((p, t)) = piece_probe(&s.sketch, piece) else { continue };
                    let w = s.plane.to_world(p);
                    if entities.iter().any(|(e, q, _)| *e == piece.entity && norm(sub(*q, w)) < 1e-9) {
                        continue;
                    }
                    let nrm = sub(s.plane.to_world([p[0] - t[1], p[1] + t[0]]), w);
                    entities.push((piece.entity, w, nrm));
                }
            }
        }
        let samples = regions.iter().map(|r| s.plane.to_world(r.sample)).collect();
        Ok((faces, entities, samples))
    }

    /// Por región: la cara del contorno exterior sola y una cara por cada
    /// hueco (la transición y el barrido con guía siguen contornos sueltos).
    fn profile_loops(&self, sketch: FeatureId, sel: &RegionSelection) -> R<Vec<(Shape, Vec<Shape>)>> {
        let s = self.ev.sketches.get(&sketch).ok_or("el sketch no está calculado")?;
        self.selected_regions(s, sel)?
            .iter()
            .map(|r| {
                let outer = Shape::face(&[loop_curves(&s.sketch, &s.plane, &r.outer)?]).map_err(err)?;
                let holes = r.holes.iter().map(|h| Shape::face(&[loop_curves(&s.sketch, &s.plane, h)?]).map_err(err)).collect::<R<Vec<_>>>()?;
                Ok((outer, holes))
            })
            .collect()
    }

    /// Regiones elegidas de un sketch; las que ya no están se anotan como
    /// referencias perdidas y se sigue con el resto.
    fn selected_regions<'s>(&self, s: &'s SketchResult, sel: &RegionSelection) -> R<Vec<&'s Region>> {
        let regions: Vec<&Region> = match sel {
            RegionSelection::All => s.regions.iter().filter(|r| r.depth % 2 == 0).collect(),
            RegionSelection::Points { points } => {
                let mut v = Vec::new();
                let mut lost = 0;
                for (i, p) in points.iter().enumerate() {
                    // La región más interna que contiene el punto
                    match s.regions.iter().filter(|r| r.contains(*p)).max_by_key(|r| r.depth) {
                        Some(r) if !v.contains(&r) => v.push(r),
                        Some(_) => {}
                        None => {
                            self.miss("regions", i);
                            lost += 1;
                        }
                    }
                }
                if lost > 0 && !v.is_empty() {
                    self.warn(format!("faltan {lost} de {} regiones", points.len()));
                }
                if v.is_empty() && lost > 0 {
                    return Err("no se encontró ninguna de las regiones elegidas".into());
                }
                v
            }
        };
        if regions.is_empty() {
            return Err("el sketch no tiene regiones cerradas".into());
        }
        Ok(regions)
    }
}

/// Puntos de adentro de las regiones (en el sketch): una grilla de ~10 por lado
/// y unos 24 del borde apenas corridos hacia adentro. Cada uno es un rayo
/// contra la piel (miles de caras): con 40 por lado el relieve tardaba minutos.
fn relief_probes(regions: &[&Region]) -> Vec<P2> {
    use crate::regions::point_in_polygon;
    let mut out = Vec::new();
    for r in regions {
        let poly = &r.outer.polygon;
        let (lo, hi) = poly.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| {
            ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])
        });
        let inside = |p: P2| point_in_polygon(p, poly) && !r.holes.iter().any(|h| point_in_polygon(p, &h.polygon));
        let step = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 10.0).max(1e-6);
        let mut y = lo[1] + step / 2.0;
        while y < hi[1] {
            let mut x = lo[0] + step / 2.0;
            while x < hi[0] {
                if inside([x, y]) {
                    out.push([x, y]);
                }
                x += step;
            }
            y += step;
        }
        // El borde, corrido una pizca hacia el centro de la región
        let c = r.sample;
        for p in poly.iter().step_by((poly.len() / 24).max(1)) {
            let q = [p[0] + (c[0] - p[0]) * 1e-3, p[1] + (c[1] - p[1]) * 1e-3];
            if inside(q) {
                out.push(q);
            }
        }
    }
    out
}

/// Lleva las regiones del sketch sobre la piel como una calcomanía y las trae
/// de vuelta al plano del sketch por `d`: el trozo de piel alrededor del ancla
/// se aplana cuidando las medidas (uv-core), el centro del sketch va en el
/// ancla con su X hacia la X del plano (más `angle`), y cada punto vuelve a la
/// piel desde el aplanado. Devuelve los lazos (exterior y agujeros) en
/// coordenadas del sketch y el estiramiento medio del aplanado.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn wrap_regions(
    regions: &[&Region],
    plane: &Plane,
    d: P3,
    skin: &Shape,
    verts: &[P3],
    tris: &[[u32; 3]],
    anchor: Option<P3>,
    angle: f64,
) -> R<(Vec<(Vec<P2>, Vec<Vec<P2>>)>, f64)> {
    if tris.is_empty() {
        return Err("el escaneo está vacío".into());
    }
    let n = normalize(plane.normal);
    let ydir = cross(n, normalize(plane.x_dir));
    let xdir = normalize(plane.x_dir);
    // Centro y tamaño de lo que se envuelve (en el sketch)
    let (lo, hi) = regions.iter().flat_map(|r| r.outer.polygon.iter()).fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), p| {
        ([lo[0].min(p[0]), lo[1].min(p[1])], [hi[0].max(p[0]), hi[1].max(p[1])])
    });
    let c = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0];
    let half = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2)).sqrt();
    // El ancla: la elegida o donde la normal del sketch lleva el centro
    let a = match anchor {
        Some(p) => p,
        None => {
            let from = plane.to_world(c);
            let t = skin.ray_hit(from, d).ok_or("el centro del sketch no mira a la piel: elegir dónde va")?;
            add(from, scale(d, t))
        }
    };
    let tri_pts = |t: usize| tris[t].map(|v| verts[v as usize]);
    let centroid = |t: usize| {
        let [p, q, r] = tri_pts(t);
        scale(add(add(p, q), r), 1.0 / 3.0)
    };
    // El triángulo del ancla: el más cercano con área (los teselados dejan
    // triángulos degenerados, p. ej. en los polos, y con ellos la orientación da NaN)
    let area = |t: usize| {
        let [p, q, r] = tri_pts(t);
        norm(cross(sub(q, p), sub(r, p)))
    };
    let min_area = (half * half * 1e-10).max(1e-18);
    let ta = (0..tris.len())
        .filter(|&t| area(t) > min_area)
        .min_by(|&x, &y| norm(sub(centroid(x), a)).total_cmp(&norm(sub(centroid(y), a))))
        .ok_or("la piel no tiene triángulos con área")?;
    // El trozo: triángulos conectados con el del ancla, con sus vértices a menos de `reach`
    let reach = half * 1.6 + 1.0;
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (t, tri) in tris.iter().enumerate() {
        for k in 0..3 {
            let (u, v) = (tri[k], tri[(k + 1) % 3]);
            by_edge.entry((u.min(v), u.max(v))).or_default().push(t);
        }
    }
    let near = |t: usize| tri_pts(t).iter().all(|p| norm(sub(*p, a)) <= reach);
    let mut inside = vec![false; tris.len()];
    let mut stack = vec![ta];
    inside[ta] = true;
    let mut patch = Vec::new();
    while let Some(t) = stack.pop() {
        patch.push(t);
        for k in 0..3 {
            let (u, v) = (tris[t][k], tris[t][(k + 1) % 3]);
            for &o in &by_edge[&(u.min(v), u.max(v))] {
                if !inside[o] && near(o) {
                    inside[o] = true;
                    stack.push(o);
                }
            }
        }
    }
    if patch.len() < 4 {
        return Err("muy poca piel alrededor del ancla para envolver".into());
    }
    // Vértices del trozo, renumerados
    let mut index: HashMap<u32, usize> = HashMap::new();
    let mut pos: Vec<[f64; 3]> = Vec::new();
    let local: Vec<[usize; 3]> = patch
        .iter()
        .map(|&t| {
            tris[t].map(|v| {
                *index.entry(v).or_insert_with(|| {
                    pos.push(verts[v as usize]);
                    pos.len() - 1
                })
            })
        })
        .collect();
    let mut flat = uv_core::flatten_patch(&pos, &local, 20);
    // La escala, de la zona que cubre el sketch (alrededor del ancla): el aplanado
    // iguala el área del trozo entero y en una piel curva eso achica todo unos %
    {
        let (mut a3, mut a2) = (0.0, 0.0);
        for t in &local {
            let p = t.map(|v| pos[v]);
            let c = scale(add(add(p[0], p[1]), p[2]), 1.0 / 3.0);
            if norm(sub(c, a)) > half {
                continue;
            }
            let (Some(q0), Some(q1), Some(q2)) = (flat.uv[t[0]], flat.uv[t[1]], flat.uv[t[2]]) else { continue };
            a3 += norm(cross(sub(p[1], p[0]), sub(p[2], p[0])));
            a2 += ((q1[0] - q0[0]) * (q2[1] - q0[1]) - (q2[0] - q0[0]) * (q1[1] - q0[1])).abs();
        }
        if a2 > 0.0 && a3 > 0.0 {
            let k = (a3 / a2).sqrt();
            for q in flat.uv.iter_mut().flatten() {
                *q = [q[0] * k, q[1] * k];
            }
        }
    }
    let uv = |v: usize| flat.uv[v].ok_or("el aplanado de la piel quedó incompleto");
    // El ancla en el aplanado, y hacia dónde van la X y la Y del sketch
    let t0 = local[0];
    let [p0, p1, p2] = t0.map(|v| pos[v]);
    let [q0, q1, q2] = [uv(t0[0])?, uv(t0[1])?, uv(t0[2])?];
    let (e1, e2) = (sub(p1, p0), sub(p2, p0));
    // Lleva un vector del plano del triángulo al aplanado
    let to_uv = |x: P3| -> P2 {
        let (a11, a12, a22) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
        let (b1, b2) = (dot(x, e1), dot(x, e2));
        let det = a11 * a22 - a12 * a12;
        let (s, t) = ((b1 * a22 - b2 * a12) / det, (a11 * b2 - a12 * b1) / det);
        [s * (q1[0] - q0[0]) + t * (q2[0] - q0[0]), s * (q1[1] - q0[1]) + t * (q2[1] - q0[1])]
    };
    let bary0 = {
        // El ancla en ese triángulo (proyectada a su plano)
        let x = sub(a, p0);
        to_uv(x)
    };
    let u0 = [q0[0] + bary0[0], q0[1] + bary0[1]];
    let unit = |v: P2| {
        let l = (v[0] * v[0] + v[1] * v[1]).sqrt().max(1e-12);
        [v[0] / l, v[1] / l]
    };
    let mut ux = unit(to_uv(xdir));
    let uy0 = to_uv(ydir);
    let dp = uy0[0] * ux[0] + uy0[1] * ux[1];
    let mut uy = unit([uy0[0] - dp * ux[0], uy0[1] - dp * ux[1]]);
    let (sa, ca) = angle.to_radians().sin_cos();
    (ux, uy) = ([ca * ux[0] + sa * uy[0], ca * ux[1] + sa * uy[1]], [-sa * ux[0] + ca * uy[0], -sa * ux[1] + ca * uy[1]]);
    // Triángulos del aplanado en una grilla, para encontrar en cuál cae cada punto
    let tri_uv: Vec<[P2; 3]> = local.iter().map(|t| Ok([uv(t[0])?, uv(t[1])?, uv(t[2])?])).collect::<R<Vec<_>>>()?;
    let cell = (reach / 40.0).max(1e-6);
    let key = |p: P2| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (k, t) in tri_uv.iter().enumerate() {
        let (mn, mx) = t.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(mn, mx), p| ([mn[0].min(p[0]), mn[1].min(p[1])], [mx[0].max(p[0]), mx[1].max(p[1])]));
        let (a0, b0) = key(mn);
        let (a1, b1) = key(mx);
        for i in a0..=a1 {
            for j in b0..=b1 {
                grid.entry((i, j)).or_default().push(k);
            }
        }
    }
    let lift = |p: P2| -> R<P2> {
        let r = [p[0] - c[0], p[1] - c[1]];
        let q = [u0[0] + r[0] * ux[0] + r[1] * uy[0], u0[1] + r[0] * ux[1] + r[1] * uy[1]];
        for &k in grid.get(&key(q)).map(Vec::as_slice).unwrap_or(&[]) {
            let [a, b, cc] = tri_uv[k];
            let det = (b[0] - a[0]) * (cc[1] - a[1]) - (cc[0] - a[0]) * (b[1] - a[1]);
            if det.abs() < 1e-18 {
                continue;
            }
            let l1 = ((q[0] - a[0]) * (cc[1] - a[1]) - (cc[0] - a[0]) * (q[1] - a[1])) / det;
            let l2 = ((b[0] - a[0]) * (q[1] - a[1]) - (q[0] - a[0]) * (b[1] - a[1])) / det;
            let l0 = 1.0 - l1 - l2;
            if l0 >= -1e-9 && l1 >= -1e-9 && l2 >= -1e-9 {
                let [pa, pb, pc] = local[k].map(|v| pos[v]);
                let w = add(add(scale(pa, l0), scale(pb, l1)), scale(pc, l2));
                // De vuelta al plano del sketch, por `d`
                let back = dot(sub(w, plane.origin), n) / dot(d, n);
                let on = sub(w, scale(d, back));
                let rel = sub(on, plane.origin);
                return Ok([dot(rel, xdir), dot(rel, ydir)]);
            }
        }
        Err("el sketch es más grande que la piel que hay alrededor del ancla".into())
    };
    // Bordes más finos (las rectas largas tienen que seguir la curva de la piel)
    let step = (half / 60.0).max(1e-3);
    let dense = |poly: &[P2]| -> Vec<P2> {
        let mut out = Vec::new();
        for k in 0..poly.len() {
            let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
            let l = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt();
            let m = (l / step).ceil().max(1.0) as usize;
            for i in 0..m {
                let t = i as f64 / m as f64;
                out.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
        out
    };
    let mut loops = Vec::new();
    for r in regions {
        let outer = dense(&r.outer.polygon).into_iter().map(lift).collect::<R<Vec<_>>>()?;
        let holes = r.holes.iter().map(|h| dense(&h.polygon).into_iter().map(lift).collect::<R<Vec<_>>>()).collect::<R<Vec<_>>>()?;
        loops.push((outer, holes));
    }
    Ok((loops, flat.stretch))
}

/// Cada sólido de la forma con los nombres de sus caras (los mismos que en la
/// forma entera, así las referencias siguen valiendo). `None` con un solo
/// sólido o si quedan caras fuera de los sólidos (superficies sueltas).
fn split_solids(tool: &Tagged) -> Option<Vec<Tagged>> {
    let solids = tool.shape.solids().ok()?;
    if solids.len() < 2 || solids.iter().map(|s| s.face_count()).sum::<usize>() != tool.shape.face_count() {
        return None;
    }
    solids
        .into_iter()
        .map(|shape| {
            let tags = tool.shape.face_indices_of(&shape).ok()?.into_iter().map(|i| i.and_then(|i| tool.tags.get(i).cloned())).collect::<Option<Vec<_>>>()?;
            Some(Tagged { shape, tags })
        })
        .collect()
}

/// El sólido corrido `d` (afuera; negativo, adentro). El desfase de OCCT entrega
/// la cáscara sin cerrar: se cosen sus caras en un sólido (si no, las booleanas
/// la toman como una superficie y no restan).
fn solid_offset(shape: &Shape, d: f64) -> R<Shape> {
    let o = shape.offset_shape(d).map_err(err)?;
    if o.solids().map(|v| !v.is_empty()).unwrap_or(false) {
        return Ok(o);
    }
    let faces: Vec<Shape> = (0..o.face_count()).filter_map(|i| o.face_shape(i).ok()).collect();
    let size = o.bbox().map(|m| norm(sub(m.bbox_max, m.bbox_min))).unwrap_or(1.0).max(1.0);
    Shape::sew(&faces, size * 1e-5, true).map_err(err)
}

/// Rayos contra una malla de triángulos, sin OpenCASCADE: con miles de caras
/// cada `Shape::ray_hit` cuesta décimas de segundo y el relieve tira cientos.
/// Rayos contra una malla, con un árbol de cajas (BVH): cada rayo prueba solo
/// los triángulos de su zona (antes, todos: con un cráneo de cientos de miles
/// de triángulos y cientos de rayos, segundos en cada recálculo).
struct MeshRay {
    bvh: pinocchio_spatial::Bvh,
}

impl MeshRay {
    fn new(verts: &[P3], tris: &[[u32; 3]]) -> Self {
        let v = |i: u32| {
            let p = verts[i as usize];
            pinocchio_math::Vector3::new(p[0], p[1], p[2])
        };
        let triangles = tris.iter().map(|t| pinocchio_spatial::Triangle::new(v(t[0]), v(t[1]), v(t[2]))).collect();
        MeshRay { bvh: pinocchio_spatial::Bvh::build(triangles) }
    }

    /// El teselado de un sólido (fino según su tamaño)
    fn of_shape(shape: &Shape) -> R<Self> {
        let size = shape.bbox().map(|m| norm(sub(m.bbox_max, m.bbox_min))).unwrap_or(1.0).max(1.0);
        let t = shape.tessellate(size * 2e-4, 0.1).map_err(err)?;
        Ok(MeshRay::new(&t.positions, &t.triangles))
    }

    /// Los rayos de la malla de un escaneo, armados una vez por huella (el
    /// escaneo no cambia entre recálculos)
    fn of_scan(mesh: &ScanBodyMesh) -> std::sync::Arc<Self> {
        static CACHE: std::sync::Mutex<Vec<(u64, usize, std::sync::Arc<MeshRay>)>> = std::sync::Mutex::new(Vec::new());
        let key = (mesh.hash, mesh.data.1.len());
        if let Some((_, _, r)) = CACHE.lock().unwrap().iter().find(|(h, n, _)| (*h, *n) == key) {
            return r.clone();
        }
        let r = std::sync::Arc::new(MeshRay::new(&mesh.data.0, &mesh.data.1));
        let mut cache = CACHE.lock().unwrap();
        cache.push((key.0, key.1, r.clone()));
        if cache.len() > 4 {
            cache.remove(0);
        }
        r
    }

    /// Distancia al primer triángulo a lo largo de `dir` (unitario), o `None`
    fn hit(&self, o: P3, dir: P3) -> Option<f64> {
        let v = |p: P3| pinocchio_math::Vector3::new(p[0], p[1], p[2]);
        self.bvh.ray_distance(&v(o), &v(dir), 1e-9, f64::INFINITY)
    }
}

/// Junta los vértices a menos de `tol` (una malla teselada por caras sueltas).
fn weld_mesh(positions: &[P3], triangles: &[[u32; 3]], tol: f64) -> (Vec<P3>, Vec<[u32; 3]>) {
    let tol = tol.max(1e-9);
    let key = |p: P3| p.map(|v| (v / tol).round() as i64);
    let mut index: HashMap<[i64; 3], u32> = HashMap::new();
    let mut verts = Vec::new();
    let map: Vec<u32> = positions
        .iter()
        .map(|p| {
            *index.entry(key(*p)).or_insert_with(|| {
                verts.push(*p);
                (verts.len() - 1) as u32
            })
        })
        .collect();
    let tris = triangles
        .iter()
        .map(|t| t.map(|v| map[v as usize]))
        .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
        .collect();
    (verts, tris)
}

/// Los pedazos de `cut` que se ven primero desde `from` mirando hacia `dir`.
fn keep_seen(cut: Shape, from: &[P3], dir: P3) -> R<Shape> {
    let pieces = cut.solids().map_err(err)?;
    if pieces.is_empty() {
        return Err("no quedó nada: ¿las regiones caen sobre la piel?".into());
    }
    let mut keep = vec![false; pieces.len()];
    let rays = pieces.iter().map(MeshRay::of_shape).collect::<R<Vec<_>>>()?;
    for p in from {
        if let Some((k, _)) = rays.iter().enumerate().filter_map(|(k, m)| m.hit(*p, dir).map(|t| (k, t))).min_by(|a, b| a.1.total_cmp(&b.1)) {
            keep[k] = true;
        }
    }
    let kept: Vec<Shape> = pieces.into_iter().zip(keep).filter(|(_, k)| *k).map(|(s, _)| s).collect();
    match kept.len() {
        0 => Err("desde el sketch no se ve la piel".into()),
        1 => Ok(kept.into_iter().next().unwrap()),
        _ => fuse(kept),
    }
}

/// Los pedazos de `cut` que tienen una cara plana en el plano (`origin`, normal `n`).
fn keep_starting(cut: Shape, origin: P3, n: P3) -> R<Shape> {
    let size = cut.bbox().map(|m| norm(sub(m.bbox_max, m.bbox_min))).unwrap_or(1.0).max(1.0);
    let kept: Vec<Shape> = cut
        .solids()
        .map_err(err)?
        .into_iter()
        .filter(|s| {
            (0..s.face_count()).any(|i| {
                s.face_info(i).is_ok_and(|f| f.surface == SurfaceKind::Plane && dot(f.normal, n).abs() > 0.999 && dot(sub(f.point, origin), n).abs() < size * 1e-6)
            })
        })
        .collect();
    match kept.len() {
        0 => Err("el plano del sketch no queda adentro del material".into()),
        1 => Ok(kept.into_iter().next().unwrap()),
        _ => fuse(kept),
    }
}

/// Agrega `t` a la cara de `shape` que pasa por `p` (si alguna pasa).
fn mark(shape: &Shape, tags: &mut [Vec<FaceTag>], p: P3, t: FaceTag) {
    if let Some(m) = shape.bbox().ok()
        && let Some((f, d)) = shape.closest_face(p, None, 0.0)
        && d <= norm(sub(m.bbox_max, m.bbox_min)).max(1.0) * 1e-6
        && let Some(slot) = tags.get_mut(f)
        && !slot.contains(&t)
    {
        slot.push(t);
    }
}

/// Punto sobre el tramo de una entidad que usa un lazo (su medio) y la
/// dirección de la curva ahí (unitaria).
fn piece_probe(s: &Sketch, piece: &crate::regions::LoopPiece) -> Option<(P2, P2)> {
    let pts = crate::regions::piece_points(s, piece).ok()?;
    let p = match piece.span {
        None => entity_midpoint(s, piece.entity)?,
        Some(_) => {
            let p = crate::regions::half_way(&pts);
            // El muestreo va por cuerdas: el punto vuelve a la curva exacta
            let e = s.entity(piece.entity).ok()?;
            match &e.geometry {
                Geometry::Circle { center, .. } | Geometry::Arc { center, .. } => {
                    let c = s.point(*center).ok()?;
                    let r = match &e.geometry {
                        Geometry::Circle { radius, .. } => *radius,
                        Geometry::Arc { start, .. } => dist2(c, s.point(*start).ok()?),
                        _ => unreachable!(),
                    };
                    let d = dist2(c, p);
                    if d < 1e-12 {
                        p
                    } else {
                        [c[0] + (p[0] - c[0]) * r / d, c[1] + (p[1] - c[1]) * r / d]
                    }
                }
                _ => p,
            }
        }
    };
    let t = crate::regions::tangent_near(&pts, p)?;
    Some((p, t))
}

/// Punto medio de una entidad del sketch (sobre la curva).
fn entity_midpoint(s: &Sketch, id: u32) -> Option<P2> {
    let e = s.entity(id).ok()?;
    let p = |i: u32| s.point(i).ok();
    Some(match &e.geometry {
        Geometry::Line { start, end } => {
            let (a, b) = (p(*start)?, p(*end)?);
            [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
        }
        Geometry::Circle { center, radius } => {
            let c = p(*center)?;
            [c[0] + radius, c[1]]
        }
        Geometry::Arc { center, start, end } => {
            let (c, a, b) = (p(*center)?, p(*start)?, p(*end)?);
            let r = dist2(c, a);
            let t = (a[1] - c[1]).atan2(a[0] - c[0]) + arc_sweep(c, a, b) / 2.0;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        }
        // La spline pasa por sus puntos: el del medio está sobre la curva
        Geometry::Spline { points, .. } => p(points[points.len() / 2])?,
        Geometry::EllipseArc { start, .. } => p(*start)?,
        Geometry::BSpline { .. } => {
            let pts = crate::regions::sample_entity(s, e.id).ok()?;
            pts[pts.len() / 2]
        }
        Geometry::Point { point } => p(*point)?,
        Geometry::Ellipse { major, .. } => p(*major)?,
        Geometry::Unknown => return None,
    })
}

/// Marco de una caja centrada en X e Y: la esquina queda en −dx/2, −dy/2.
fn box_centered(f: Frame, dx: f64, dy: f64) -> Frame {
    let z = normalize(f.z);
    let x = normalize(sub(f.x, scale(z, dot(f.x, z))));
    let y = cross(z, x);
    let origin = sub(sub(f.origin, scale(x, dx / 2.0)), scale(y, dy / 2.0));
    Frame { origin, ..f }
}

/// Origen de las caras de una primitiva según su posición en el marco propio.
fn primitive_tags(id: FeatureId, p: &Primitive, shape: &Shape) -> Vec<Vec<FaceTag>> {
    let z = normalize(p.z);
    let x = normalize(sub(p.x, scale(z, dot(p.x, z))));
    let y = cross(z, x);
    // Las piezas estándar se nombran por índice: sin medir cada cara (el área
    // de las caras de una rosca se integra y tardaba segundos)
    if matches!(p.shape, PrimitiveShape::Bolt { .. } | PrimitiveShape::Nut { .. } | PrimitiveShape::Washer { .. } | PrimitiveShape::Gear(_) | PrimitiveShape::Library(_)) {
        return (0..shape.face_count()).map(|i| vec![tag(id, format!("cara:{i}"))]).collect();
    }
    (0..shape.face_count())
        .map(|i| {
            let Ok(info) = shape.face_info(i) else { return vec![] };
            let name = match p.shape {
                PrimitiveShape::Box { .. } => {
                    let axes = [("x", x), ("y", y), ("z", z)];
                    axes.iter().find_map(|(a, v)| {
                        let d = dot(info.normal, *v);
                        (d.abs() > 0.9).then(|| format!("{}{a}", if d > 0.0 { "+" } else { "-" }))
                    })
                }
                PrimitiveShape::Cylinder { .. } | PrimitiveShape::Cone { .. } => Some(
                    if info.surface == SurfaceKind::Plane {
                        if dot(info.normal, z) > 0.0 { "arriba" } else { "abajo" }
                    } else {
                        "lado"
                    }
                    .to_string(),
                ),
                PrimitiveShape::Sphere { .. } | PrimitiveShape::Torus { .. } => Some("lado".to_string()),
                PrimitiveShape::Bolt { .. } | PrimitiveShape::Nut { .. } | PrimitiveShape::Washer { .. } | PrimitiveShape::Gear(_) | PrimitiveShape::Library(_) => unreachable!(),
            };
            name.map(|n| vec![tag(id, n)]).unwrap_or_default()
        })
        .collect()
}

/// Rosca de un tornillo o una tuerca ya ubicados (`None` para las demás primitivas).
fn standard_thread(id: FeatureId, shape: &PrimitiveShape, frame: Frame, t: Threading, link: Option<ThreadLink>) -> Option<ThreadAxis> {
    let (size, modeled) = match shape {
        PrimitiveShape::Bolt { size, modeled, .. } | PrimitiveShape::Nut { size, modeled } => (size, *modeled),
        _ => return None,
    };
    let m = crate::standard::size(size)?;
    let spec = ThreadSpec { nominal: m.d, pitch: t.pitch.unwrap_or(m.pitch), clearance: 0.0, left: t.left };
    let z = normalize(frame.z);
    let ([origin, dir, x], internal, out, length) = match shape {
        PrimitiveShape::Bolt { length, .. } => (crate::standard::bolt_helix(frame, *length, None), false, z, *length),
        _ => (crate::standard::nut_helix(frame, spec.pitch, None), true, scale(z, -1.0), m.nut_m),
    };
    Some(ThreadAxis {
        feature: id,
        index: 0,
        spec,
        internal,
        modeled,
        origin,
        dir,
        x,
        mouth: frame.origin,
        out,
        length,
        blind: false,
        placed: Some([frame.origin, z, x]),
        link,
    })
}

/// Une sólidos etiquetados en uno, propagando los orígenes.
fn fuse_tagged(mut parts: Vec<Tagged>) -> R<Tagged> {
    if parts.len() == 1 {
        return Ok(parts.pop().unwrap());
    }
    let shapes: Vec<Shape> = parts.iter().map(|p| p.shape.clone()).collect();
    let (shape, h) = with_history(|| Shape::fuse_all(&shapes)).map_err(err)?;
    let inputs: Vec<&[Vec<FaceTag>]> = parts.iter().map(|p| p.tags.as_slice()).collect();
    let tags = propagate(&inputs, &h, shape.face_count()).0;
    Ok(Tagged { shape, tags })
}

/// Unir las polilíneas de las aristas de una cadena en una sola, dándolas vuelta si hace falta
fn chain_polylines(edges: Vec<Vec<P3>>) -> Vec<P3> {
    let mut out: Vec<P3> = Vec::new();
    for mut e in edges.into_iter().filter(|e| e.len() >= 2) {
        if let Some(&last) = out.last()
            && norm(sub(last, e[0])) > norm(sub(last, e[e.len() - 1]))
        {
            e.reverse();
        }
        let skip = usize::from(out.last().is_some_and(|&l| norm(sub(l, e[0])) < 1e-9));
        out.extend(e.into_iter().skip(skip));
    }
    out
}

fn fuse(mut shapes: Vec<Shape>) -> R<Shape> {
    match shapes.len() {
        0 => Err("nada que unir".into()),
        1 => Ok(shapes.pop().unwrap()),
        _ => Shape::fuse_all(&shapes).map_err(err),
    }
}

/// Curvas 3D de un lazo, en el sentido del lazo.
fn loop_curves(s: &Sketch, plane: &Plane, l: &Loop) -> R<Vec<Curve>> {
    let w = |id: u32| s.point(id).map(|p| plane.to_world(p)).map_err(err);
    let mut out = Vec::new();
    for piece in &l.pieces {
        let e = s.entity(piece.entity).map_err(err)?;
        // Tramo de una entidad partida por un cruce
        if let Some(span) = piece.span {
            let [from, to] = if piece.reversed { [span[1], span[0]] } else { span };
            let c = match &e.geometry {
                Geometry::Line { .. } => Curve::Line(plane.to_world(from), plane.to_world(to)),
                Geometry::Arc { center, .. } | Geometry::Circle { center, .. } => {
                    // El punto medio del tramo en el sentido natural (antihorario)
                    let c = s.point(*center).map_err(err)?;
                    let r = dist2(c, span[0]);
                    let mid_ang = (span[0][1] - c[1]).atan2(span[0][0] - c[0]) + arc_sweep(c, span[0], span[1]) / 2.0;
                    Curve::Arc(plane.to_world(from), plane.to_world([c[0] + r * mid_ang.cos(), c[1] + r * mid_ang.sin()]), plane.to_world(to))
                }
                _ => {
                    let mut pts: Vec<P3> = crate::regions::piece_points(s, piece).map_err(err)?.into_iter().map(|p| plane.to_world(p)).collect();
                    if piece.reversed {
                        pts.reverse();
                    }
                    Curve::Spline(pts)
                }
            };
            out.push(c);
            continue;
        }
        let c = match &e.geometry {
            Geometry::Line { start, end } => {
                let (a, b) = (w(*start)?, w(*end)?);
                if piece.reversed { Curve::Line(b, a) } else { Curve::Line(a, b) }
            }
            Geometry::Circle { center, radius } => {
                let n = if piece.reversed { scale(plane.normal, -1.0) } else { plane.normal };
                Curve::Circle { center: w(*center)?, normal: n, radius: *radius }
            }
            Geometry::Arc { center, start, end } => {
                let (c, a, b) = (s.point(*center).map_err(err)?, s.point(*start).map_err(err)?, s.point(*end).map_err(err)?);
                let r = dist2(c, a);
                let a0 = (a[1] - c[1]).atan2(a[0] - c[0]);
                let mid_ang = a0 + arc_sweep(c, a, b) / 2.0;
                let m = plane.to_world([c[0] + r * mid_ang.cos(), c[1] + r * mid_ang.sin()]);
                let (a, b) = (plane.to_world(a), plane.to_world(b));
                if piece.reversed { Curve::Arc(b, m, a) } else { Curve::Arc(a, m, b) }
            }
            // Con manijas en puntos intermedios: la dirección en cada uno
            Geometry::Spline { points, closed, start_handle, end_handle, handles } if !handles.is_empty() => {
                let mut pts = points.iter().map(|p| w(*p)).collect::<R<Vec<_>>>()?;
                let n = pts.len();
                let mut tangents: Vec<Option<P3>> = vec![None; n];
                for (i, h) in [(0, *start_handle), (n - 1, *end_handle)] {
                    if !*closed && let Some(h) = h {
                        tangents[i] = Some(sub(w(h)?, pts[i]));
                    }
                }
                for [i, h] in handles {
                    if let Some(t) = tangents.get_mut(*i as usize) {
                        *t = Some(sub(w(*h)?, pts[*i as usize]));
                    }
                }
                if piece.reversed {
                    pts.reverse();
                    tangents.reverse();
                    for t in tangents.iter_mut().flatten() {
                        *t = scale(*t, -1.0);
                    }
                }
                Curve::SplineTangents { points: pts, tangents, periodic: *closed }
            }
            Geometry::BSpline { poles, degree, closed, weights, knots } => {
                let mut pts = poles.iter().map(|p| w(*p)).collect::<R<Vec<_>>>()?;
                let n = pts.len();
                let p = (*degree as usize).clamp(1, n.max(2) - 1);
                let mut wts = if weights.len() == n { weights.clone() } else { vec![1.0; n] };
                let mut ks = if *closed || !knots.is_empty() { knots.clone() } else { cad_solver::bspline::clamped_uniform(n, p) };
                if piece.reversed {
                    pts.reverse();
                    wts.reverse();
                    if !*closed {
                        let (lo, hi) = (ks[0], ks[ks.len() - 1]);
                        ks = ks.iter().rev().map(|k| lo + hi - k).collect();
                    }
                }
                Curve::BSpline { poles: pts, weights: wts, knots: ks, degree: p as u32, periodic: *closed }
            }
            Geometry::EllipseArc { center, major, minor, start, end } => {
                let (c, a, b) = (w(*center)?, w(*major)?, w(*minor)?);
                let (u, v) = (sub(a, c), sub(b, c));
                Curve::EllipseArc { center: c, normal: plane.normal, major: normalize(u), a: norm(u), b: norm(v), start: w(*start)?, end: w(*end)?, forward: !piece.reversed }
            }
            Geometry::Spline { points, closed, start_handle, end_handle, .. } if !*closed && (start_handle.is_some() || end_handle.is_some()) => {
                let mut pts = points.iter().map(|p| w(*p)).collect::<R<Vec<_>>>()?;
                let n = pts.len();
                // Sin manija en un extremo: la dirección hacia el punto vecino
                let start = match start_handle {
                    Some(h) => sub(w(*h)?, pts[0]),
                    None => sub(pts[1], pts[0]),
                };
                let end = match end_handle {
                    Some(h) => sub(w(*h)?, pts[n - 1]),
                    None => sub(pts[n - 1], pts[n - 2]),
                };
                if piece.reversed {
                    pts.reverse();
                    Curve::SplineEnds { points: pts, start: scale(end, -1.0), end: scale(start, -1.0) }
                } else {
                    Curve::SplineEnds { points: pts, start, end }
                }
            }
            Geometry::Spline { points, closed, .. } => {
                let mut pts = points.iter().map(|p| w(*p)).collect::<R<Vec<_>>>()?;
                if *closed && let Some(&f) = pts.first() {
                    pts.push(f);
                }
                if piece.reversed {
                    pts.reverse();
                }
                Curve::Spline(pts)
            }
            // Un punto suelto no forma lazos
            Geometry::Point { .. } | Geometry::Unknown => continue,
            Geometry::Ellipse { center, major, minor } => {
                let (c, a, b) = (w(*center)?, w(*major)?, w(*minor)?);
                let (u, v) = (sub(a, c), sub(b, c));
                let n = if piece.reversed { scale(plane.normal, -1.0) } else { plane.normal };
                Curve::Ellipse { center: c, normal: n, major: normalize(u), a: norm(u), b: norm(v) }
            }
        };
        out.push(c);
    }
    // Solo los contornos de regiones (los caminos abiertos vienen sin polígono)
    if !l.polygon.is_empty() {
        close_gaps(&mut out);
    }
    Ok(out)
}

/// Extremos de una curva abierta en el sentido en que la recorre el lazo.
fn curve_ends(c: &Curve) -> Option<(P3, P3)> {
    match c {
        Curve::Line(a, b) | Curve::Arc(a, _, b) => Some((*a, *b)),
        Curve::Spline(p) | Curve::SplineEnds { points: p, .. } => Some((*p.first()?, *p.last()?)),
        Curve::SplineTangents { points, periodic: false, .. } => Some((*points.first()?, *points.last()?)),
        Curve::BSpline { poles, periodic: false, .. } => Some((*poles.first()?, *poles.last()?)),
        Curve::EllipseArc { start, end, forward, .. } => Some(if *forward { (*start, *end) } else { (*end, *start) }),
        _ => None,
    }
}

/// Las regiones dan por unidos extremos casi juntos (residuos del solver, un
/// DXF): el alambre no, y la cara sale abierta. Se cierran moviendo la punta
/// de una línea vecina o, si las dos son curvas, con un tramo recto mínimo.
fn close_gaps(out: &mut Vec<Curve>) {
    let n = out.len();
    if n < 2 {
        return;
    }
    let mut bridges: Vec<(usize, Curve)> = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        let (Some((_, e)), Some((s, _))) = (curve_ends(&out[i]), curve_ends(&out[j])) else { continue };
        // Lo que las regiones pudieron haber unido (no un salto real)
        let gap = norm(sub(e, s));
        if gap <= 1e-9 || gap > 1e-5 * norm(e).max(norm(s)).max(1.0) {
            continue;
        }
        if let Curve::Line(a, _) = &mut out[j] {
            *a = e;
        } else if let Curve::Line(_, b) = &mut out[i] {
            *b = s;
        } else {
            bridges.push((i + 1, Curve::Line(e, s)));
        }
    }
    for (k, c) in bridges.into_iter().rev() {
        out.insert(k, c);
    }
}

// ─── Referencias por clics ─────────────────────────────────────────────────

/// Lo que es geométricamente cada cosa elegida para armar una referencia.
#[derive(Debug, Clone, Copy)]
enum Geo {
    Plane(Plane),
    /// Recta (arista recta, eje, línea de un sketch); con `edge`, la arista.
    Line { axis: Axis, edge: Option<usize> },
    Circle { center: P3, axis: P3, edge: usize },
    /// Arista curva que no es circunferencia.
    Curve { edge: usize },
    Point(P3),
    /// Cara cilíndrica o cónica: su eje.
    Round { axis: Axis, face: usize },
    Sphere { center: P3, face: usize },
    /// Otra cara curva.
    Surface { face: usize },
}

fn plane_at(origin: P3, normal: P3) -> Plane {
    let n = normalize(normal);
    Plane { origin, normal: n, x_dir: default_x(n) }
}

/// Distancia de `p` a la recta del eje.
fn line_distance(a: &Axis, p: P3) -> f64 {
    let d = normalize(a.dir);
    let v = sub(p, a.origin);
    norm(sub(v, scale(d, dot(v, d))))
}

impl Ctx<'_> {
    fn geo(&self, k: usize, pick: &RefPick) -> R<Geo> {
        let miss = |e: String| {
            self.miss("refs", k);
            e
        };
        Ok(match pick {
            RefPick::Plane { plane } => Geo::Plane(self.plane("refs", plane)?),
            RefPick::Point { point } => Geo::Point(self.point("refs", point)?),
            RefPick::Axis { axis } => Geo::Line { axis: self.axis("refs", axis)?, edge: None },
            RefPick::Face { face } => {
                self.body()?;
                let i = self.ev.resolve_face(face).map_err(miss)?;
                let info = self.body()?.face_info(i).map_err(err)?;
                match (info.surface, info.axis) {
                    (SurfaceKind::Plane, _) => Geo::Plane(plane_at(info.point, info.normal)),
                    (SurfaceKind::Cylinder | SurfaceKind::Cone, Some(axis)) => Geo::Round { axis, face: i },
                    (SurfaceKind::Sphere, Some(axis)) => Geo::Sphere { center: axis.origin, face: i },
                    _ => Geo::Surface { face: i },
                }
            }
            RefPick::Edge { edge } => {
                self.body()?;
                let i = self.ev.resolve_edge(edge).map_err(miss)?;
                let info = self.body()?.edge_info(i).map_err(err)?;
                match info.circle {
                    Some((center, axis, _)) => Geo::Circle { center, axis, edge: i },
                    None if info.curve == cad_occt::CurveKind::Line => {
                        Geo::Line { axis: Axis { origin: info.start, dir: normalize(sub(info.end, info.start)) }, edge: Some(i) }
                    }
                    None => Geo::Curve { edge: i },
                }
            }
        })
    }

    /// Las caras elegidas como una forma (una sola, o un compuesto).
    fn faces_shape(&self, field: &str, faces: &[FaceRef]) -> R<Shape> {
        if faces.is_empty() {
            return Err("elegir al menos una cara".into());
        }
        let idx = self.faces(field, faces)?;
        let body = self.body()?;
        let mut shapes = idx.iter().map(|&i| body.face_shape(i)).collect::<Result<Vec<_>, _>>().map_err(err)?;
        Ok(if shapes.len() == 1 { shapes.pop().unwrap() } else { Shape::compound(&shapes).map_err(err)? })
    }

    fn curve_feature(&self, def: &CurveDef) -> R<Shape> {
        match def {
            CurveDef::Composite { edges, curves } => {
                let mut shapes = Vec::new();
                if !edges.is_empty() {
                    let idx = self.edges("edges", edges)?;
                    let body = self.body()?;
                    for i in idx {
                        shapes.push(body.edge_shape(i).map_err(err)?);
                    }
                }
                for (k, c) in curves.iter().enumerate() {
                    let w = self.ev.curves.get(c).cloned().ok_or_else(|| {
                        self.miss("curves", k);
                        "una de las curvas no está calculada".to_string()
                    })?;
                    shapes.push(w);
                }
                if shapes.is_empty() {
                    return Err("elegir aristas o curvas".into());
                }
                Shape::chain(&shapes).map_err(err)
            }
            CurveDef::Projected { sketch, entities, faces } => {
                let plane = self.ev.sketches.get(sketch).ok_or("el sketch no está calculado")?.plane;
                let wires = self.curve_wires(*sketch, entities)?;
                let curves = if wires.len() == 1 { wires[0].clone() } else { Shape::compound(&wires).map_err(err)? };
                let target = self.faces_shape("faces", faces)?;
                curves.project_onto(&target, plane.normal).map_err(err)
            }
            CurveDef::Intersection { a, b } => {
                let (sa, sb) = (self.faces_shape("a", a)?, self.faces_shape("b", b)?);
                sa.intersection_curves(&sb).map_err(err)
            }
            CurveDef::Points { points, closed } => {
                let mut pts = points.iter().map(|p| self.point("points", p)).collect::<R<Vec<P3>>>()?;
                if pts.len() < 2 {
                    return Err("hacen falta al menos dos puntos".into());
                }
                if *closed {
                    if pts.len() < 3 {
                        return Err("una curva cerrada necesita al menos tres puntos".into());
                    }
                    pts.push(pts[0]);
                }
                Shape::wire(&[Curve::Spline(pts)]).map_err(err)
            }
            CurveDef::ScanPath { closed, points, .. } => {
                if points.len() < 2 {
                    return Err("el camino sobre el escaneo no tiene puntos (¿hay escaneo?)".into());
                }
                let mut pts = points.clone();
                if *closed {
                    if pts.len() < 3 {
                        return Err("una curva cerrada necesita al menos tres puntos".into());
                    }
                    pts.push(pts[0]);
                }
                Shape::wire(&[Curve::Spline(pts)]).map_err(err)
            }
            CurveDef::ScanProjected { sketch, entities, flip, mesh, .. } => {
                let plane = self.ev.sketches.get(sketch).ok_or("el sketch no está calculado")?.plane;
                let wires = self.curve_wires(*sketch, entities)?;
                if wires.len() != 1 {
                    return Err("las curvas del sketch tienen que formar una sola cadena".into());
                }
                let skin = scan_solid(mesh.as_ref())?;
                let m = skin.bbox().map_err(err)?;
                let n = if *flip { scale(normalize(plane.normal), -1.0) } else { normalize(plane.normal) };
                let corners = (0..8).map(|k| [0, 1, 2].map(|a| if k >> a & 1 == 0 { m.bbox_min[a] } else { m.bbox_max[a] }));
                let reach = corners.map(|c| dot(sub(c, plane.origin), n).abs()).fold(0.0, f64::max) * 1.1 + 1.0;
                let samples = chain_polylines(wires[0].tessellate(0.05, 0.1).map_err(err)?.edges);
                let closed = samples.len() > 2 && norm(sub(samples[0], samples[samples.len() - 1])) < 1e-6;
                let mut pts: Vec<P3> = Vec::new();
                for p in &samples {
                    let from = add(*p, scale(n, reach));
                    let Some(t) = skin.ray_hit(from, scale(n, -1.0)) else { continue };
                    let hit = add(from, scale(n, -t));
                    if pts.last().is_none_or(|q| norm(sub(hit, *q)) > 0.05) {
                        pts.push(hit);
                    }
                }
                if pts.len() < 2 {
                    return Err("las curvas del sketch no caen sobre el escaneo".into());
                }
                // Una spline por demasiados puntos oscila: a lo sumo 150
                if pts.len() > 150 {
                    let step = pts.len() as f64 / 150.0;
                    pts = (0..150).map(|k| pts[(k as f64 * step) as usize]).chain(std::iter::once(pts[pts.len() - 1])).collect();
                }
                if closed && pts.len() >= 3 && norm(sub(pts[0], pts[pts.len() - 1])) > 1e-9 {
                    pts.push(pts[0]);
                }
                Shape::wire(&[Curve::Spline(pts)]).map_err(err)
            }
        }
    }

    /// Flecha desde una cara plana del cuerpo a lo largo de su normal (afuera
    /// con `value` positivo; si `inward`, hacia adentro siempre).
    fn face_handle(&self, face: usize, value: f64, inward: bool) {
        let Ok(info) = self.body().and_then(|b| b.face_info(face).map_err(err)) else { return };
        let n = normalize(info.normal);
        let (dir, reversed) = if inward { (scale(n, -1.0), false) } else if value < 0.0 { (scale(n, -1.0), true) } else { (n, false) };
        self.set_handle(Handle::arrow(info.point, dir, value.abs(), reversed, HandleKind::Blind));
    }

    /// Flecha desde el medio de una arista hacia adentro del material (entre sus dos caras).
    fn edge_handle(&self, edge: usize, value: f64) {
        let Ok(body) = self.body() else { return };
        let (Ok(info), Ok(faces)) = (body.edge_info(edge), body.edge_faces(edge)) else { return };
        let normals: Vec<P3> = faces.iter().filter_map(|&f| body.face_info(f).ok()).map(|f| normalize(f.normal)).collect();
        if normals.len() != 2 {
            return;
        }
        let d = add(normals[0], normals[1]);
        if norm(d) < 1e-9 {
            return;
        }
        self.set_handle(Handle::arrow(info.mid, scale(normalize(d), -1.0), value, false, HandleKind::Blind));
    }

    fn geos(&self, refs: &[RefPick]) -> R<Vec<Geo>> {
        if refs.is_empty() {
            return Err("elegir en el visor lo que la define (caras, aristas, vértices o planos)".into());
        }
        refs.iter().enumerate().map(|(k, r)| self.geo(k, r)).collect()
    }

    /// Punto de la arista más cercano a `p`, la tangente ahí y la distancia
    /// (muestras de la arista y después búsqueda fina en el tramo más cercano).
    fn edge_point_tangent(&self, edge: usize, p: P3) -> R<(P3, P3, f64)> {
        let body = self.body()?;
        let n = 256;
        let fr: Vec<f64> = (0..=n).map(|k| k as f64 / n as f64).collect();
        let pts = body.edge_points(edge, &fr).map_err(err)?;
        let dist = |q: P3| norm(sub(q, p));
        let k = (0..pts.len()).min_by(|&a, &b| dist(pts[a]).total_cmp(&dist(pts[b]))).ok_or("arista vacía")?;
        let at = |f: f64| -> R<P3> { Ok(body.edge_points(edge, &[f.clamp(0.0, 1.0)]).map_err(err)?[0]) };
        // Sección áurea entre las muestras vecinas
        let (mut lo, mut hi) = (fr[k.saturating_sub(1)], fr[(k + 1).min(n)]);
        for _ in 0..40 {
            let (m1, m2) = (lo + (hi - lo) * 0.382, lo + (hi - lo) * 0.618);
            if dist(at(m1)?) < dist(at(m2)?) {
                hi = m2;
            } else {
                lo = m1;
            }
        }
        let f = (lo + hi) / 2.0;
        let h = 1e-6;
        let (a, b) = (at(f - h)?, at(f + h)?);
        let q = at(f)?;
        let t = if norm(sub(b, a)) > 0.0 { normalize(sub(b, a)) } else { normalize(sub(pts[(k + 1).min(n)], pts[k.saturating_sub(1)])) };
        Ok((q, t, dist(q)))
    }

    /// Parámetros (u, v) del punto de la cara más cercano a `p`, con la superficie ahí (Newton).
    fn face_uv_near(&self, face: usize, p: P3) -> R<([f64; 2], SurfacePoint, [f64; 4])> {
        let body = self.body()?;
        let (bounds, _) = body.face_eval(face, &[]).map_err(err)?;
        let [u0, u1, v0, v1] = bounds;
        let g = 16;
        let grid: Vec<[f64; 2]> = (0..=g).flat_map(|i| (0..=g).map(move |j| [u0 + (u1 - u0) * i as f64 / g as f64, v0 + (v1 - v0) * j as f64 / g as f64])).collect();
        let (_, pts) = body.face_eval(face, &grid).map_err(err)?;
        let k = (0..pts.len()).min_by(|&a, &b| norm(sub(pts[a].point, p)).total_cmp(&norm(sub(pts[b].point, p)))).ok_or("cara vacía")?;
        let mut uv = grid[k];
        let mut sp = pts[k];
        for _ in 0..8 {
            let r = sub(p, sp.point);
            let (a11, a12, a22) = (dot(sp.du, sp.du), dot(sp.du, sp.dv), dot(sp.dv, sp.dv));
            let (b1, b2) = (dot(sp.du, r), dot(sp.dv, r));
            let det = a11 * a22 - a12 * a12;
            if det.abs() < 1e-18 {
                break;
            }
            uv = [(uv[0] + (b1 * a22 - b2 * a12) / det).clamp(u0, u1), (uv[1] + (a11 * b2 - a12 * b1) / det).clamp(v0, v1)];
            sp = body.face_eval(face, &[uv]).map_err(err)?.1[0];
        }
        Ok((uv, sp, bounds))
    }

    /// Punto de la cara más cercano a `p` y la normal ahí.
    fn face_point_normal(&self, face: usize, p: P3) -> R<(P3, P3)> {
        let (_, sp, _) = self.face_uv_near(face, p)?;
        Ok((sp.point, normalize(sp.normal)))
    }

    /// Plano por clics: el tipo según lo elegido y el nombre de lo deducido.
    fn picked_plane(&self, refs: &[RefPick], offset: f64, angle: f64, flip: bool) -> R<(Plane, &'static str)> {
        let g = self.geos(refs)?;
        let tol = self.diag().max(1.0) * 1e-6;
        let rotate = |n: P3, d: P3, a: f64| {
            let m = cad_occt::rotation_matrix(Axis { origin: [0.0; 3], dir: d }, a.to_radians());
            [0, 1, 2].map(|i| m[i][0] * n[0] + m[i][1] * n[1] + m[i][2] * n[2])
        };
        let (plane, how) = match g.as_slice() {
            [Geo::Plane(p)] => (*p, "Desfasado de un plano o una cara"),
            [Geo::Circle { center, axis, .. }] => (plane_at(*center, *axis), "Plano de la circunferencia"),
            [Geo::Line { axis, edge: Some(e) }] => (plane_at(self.body()?.edge_info(*e).map_err(err)?.mid, axis.dir), "Normal a la arista en su medio"),
            [Geo::Curve { edge }] => {
                let mid = self.body()?.edge_info(*edge).map_err(err)?.mid;
                let (q, t, _) = self.edge_point_tangent(*edge, mid)?;
                (plane_at(q, t), "Normal a la arista en su medio")
            }
            [Geo::Round { face, .. } | Geo::Sphere { face, .. } | Geo::Surface { face }] => {
                let p = self.body()?.face_info(*face).map_err(err)?.point;
                let (q, n) = self.face_point_normal(*face, p)?;
                (plane_at(q, n), "Tangente a la cara")
            }
            [Geo::Plane(a), Geo::Plane(b)] => {
                let (na, nb) = (normalize(a.normal), normalize(b.normal));
                if norm(cross(na, nb)) < 1e-6 {
                    let d = dot(sub(b.origin, a.origin), na);
                    (Plane { origin: add(a.origin, scale(na, d / 2.0)), ..*a }, "Plano medio")
                } else {
                    // Bisector: por el cruce de los dos, a mitad del ángulo
                    let ax = self.reference_axis(&AxisDef::Planes { a: PlaneSpec::Custom { plane: *a }, b: PlaneSpec::Custom { plane: *b } })?;
                    let nb = if dot(na, nb) < 0.0 { scale(nb, -1.0) } else { nb };
                    (plane_at(ax.origin, normalize(sub(na, nb))), "Bisector de dos planos")
                }
            }
            [Geo::Plane(p), Geo::Line { axis, .. }] | [Geo::Line { axis, .. }, Geo::Plane(p)] => {
                let d = normalize(axis.dir);
                let n = normalize(p.normal);
                // Por la línea: paralelo al plano si la línea lo es; si no, perpendicular a él
                let start = if dot(d, n).abs() < 1e-6 { n } else { normalize(cross(d, cross(n, d))) };
                let start = if norm(start) < 1e-9 { normalize(cross(d, n)) } else { start };
                (plane_at(axis.origin, rotate(start, d, angle)), "Por una línea, en ángulo con el plano")
            }
            [Geo::Plane(p), Geo::Point(q)] | [Geo::Point(q), Geo::Plane(p)] => (Plane { origin: *q, ..*p }, "Paralelo por un punto"),
            [Geo::Line { axis, edge }, Geo::Point(q)] | [Geo::Point(q), Geo::Line { axis, edge }] => {
                let _ = edge;
                if line_distance(axis, *q) < tol {
                    (plane_at(*q, axis.dir), "Normal a la línea por el punto")
                } else {
                    let n = cross(axis.dir, sub(*q, axis.origin));
                    (plane_at(axis.origin, n), "Por una línea y un punto")
                }
            }
            [Geo::Curve { edge } | Geo::Circle { edge, .. }, Geo::Point(q)] | [Geo::Point(q), Geo::Curve { edge } | Geo::Circle { edge, .. }] => {
                let (at, t, d) = self.edge_point_tangent(*edge, *q)?;
                if d > tol.max(1e-4) {
                    // Fuera de la curva: en el punto más cercano de la curva
                    (plane_at(at, t), "Normal a la curva en el punto más cercano")
                } else {
                    (plane_at(*q, t), "Normal a la curva en el punto")
                }
            }
            [Geo::Round { face, .. } | Geo::Sphere { face, .. } | Geo::Surface { face }, Geo::Point(q)]
            | [Geo::Point(q), Geo::Round { face, .. } | Geo::Sphere { face, .. } | Geo::Surface { face }] => {
                let (at, n) = self.face_point_normal(*face, *q)?;
                (plane_at(at, n), "Tangente a la cara por el punto")
            }
            [Geo::Point(a), Geo::Point(b), Geo::Point(c)] => {
                let n = cross(sub(*b, *a), sub(*c, *a));
                if norm(n) < tol * norm(sub(*b, *a)).max(1.0) {
                    return Err("los tres puntos están alineados".into());
                }
                (Plane { origin: *a, normal: normalize(n), x_dir: normalize(sub(*b, *a)) }, "Por tres puntos")
            }
            _ => return Err(format!("no sé armar un plano con eso ({} elegidos): una cara o un plano; dos planos; un plano y una línea; una línea y un punto; una curva y un punto; una cara curva (y un punto); o tres puntos", g.len())),
        };
        let plane = if flip { Plane { normal: scale(plane.normal, -1.0), ..plane } } else { plane };
        Ok((if offset != 0.0 { plane.offset(offset) } else { plane }, how))
    }

    /// Eje por clics.
    fn picked_axis(&self, refs: &[RefPick]) -> R<(Axis, &'static str)> {
        let g = self.geos(refs)?;
        Ok(match g.as_slice() {
            [Geo::Line { axis, .. }] => (*axis, "Por la arista o la línea"),
            [Geo::Circle { center, axis, .. }] => (Axis { origin: *center, dir: normalize(*axis) }, "Eje de la circunferencia"),
            [Geo::Round { axis, .. }] => (Axis { origin: axis.origin, dir: normalize(axis.dir) }, "Eje de la cara"),
            [Geo::Point(a), Geo::Point(b)] => {
                if norm(sub(*b, *a)) < 1e-9 {
                    return Err("los dos puntos coinciden".into());
                }
                (Axis { origin: *a, dir: normalize(sub(*b, *a)) }, "Por dos puntos")
            }
            [Geo::Plane(a), Geo::Plane(b)] => {
                let ax = self.reference_axis(&AxisDef::Planes { a: PlaneSpec::Custom { plane: *a }, b: PlaneSpec::Custom { plane: *b } })?;
                (ax, "Cruce de dos planos")
            }
            [Geo::Plane(p), Geo::Point(q)] | [Geo::Point(q), Geo::Plane(p)] => (Axis { origin: *q, dir: normalize(p.normal) }, "Normal al plano por el punto"),
            [Geo::Line { axis, .. }, Geo::Point(q)] | [Geo::Point(q), Geo::Line { axis, .. }] => (Axis { origin: *q, dir: normalize(axis.dir) }, "Paralelo por un punto"),
            _ => return Err(format!("no sé armar un eje con eso ({} elegidos): una arista o línea; una circunferencia; una cara cilíndrica; dos puntos; dos planos; un plano y un punto", g.len())),
        })
    }

    /// Punto por clics.
    fn picked_point(&self, refs: &[RefPick]) -> R<(P3, &'static str)> {
        let g = self.geos(refs)?;
        let tol = self.diag().max(1.0) * 1e-6;
        // Cruce de una arista con un plano: por muestras de la arista (cambio de lado)
        let edge_plane = |edge: usize, p: &Plane| -> R<P3> {
            let n = 512;
            let fr: Vec<f64> = (0..=n).map(|k| k as f64 / n as f64).collect();
            let pts = self.body()?.edge_points(edge, &fr).map_err(err)?;
            let side = |q: P3| dot(sub(q, p.origin), normalize(p.normal));
            for w in pts.windows(2) {
                let (a, b) = (side(w[0]), side(w[1]));
                if a.abs() < tol {
                    return Ok(w[0]);
                }
                if a * b < 0.0 {
                    return Ok(add(w[0], scale(sub(w[1], w[0]), a / (a - b))));
                }
            }
            Err("la arista no cruza ese plano".into())
        };
        Ok(match g.as_slice() {
            [Geo::Point(p)] => (*p, "Vértice o punto"),
            [Geo::Line { edge: Some(e), .. }] => (self.body()?.edge_info(*e).map_err(err)?.mid, "Medio de la arista"),
            [Geo::Curve { edge }] => (self.body()?.edge_info(*edge).map_err(err)?.mid, "Medio de la arista"),
            [Geo::Circle { center, .. }] => (*center, "Centro de la circunferencia"),
            [Geo::Sphere { center, .. }] => (*center, "Centro de la esfera"),
            [Geo::Point(a), Geo::Point(b)] => (scale(add(*a, *b), 0.5), "Punto medio"),
            [Geo::Point(q), Geo::Plane(p)] | [Geo::Plane(p), Geo::Point(q)] => {
                let n = normalize(p.normal);
                (sub(*q, scale(n, dot(sub(*q, p.origin), n))), "Proyección sobre el plano")
            }
            [Geo::Line { edge: Some(e), .. } | Geo::Curve { edge: e } | Geo::Circle { edge: e, .. }, Geo::Plane(p)]
            | [Geo::Plane(p), Geo::Line { edge: Some(e), .. } | Geo::Curve { edge: e } | Geo::Circle { edge: e, .. }] => (edge_plane(*e, p)?, "Cruce de la arista con la cara"),
            [Geo::Line { axis, edge: None }, Geo::Plane(p)] | [Geo::Plane(p), Geo::Line { axis, edge: None }] => {
                let n = normalize(p.normal);
                let den = dot(axis.dir, n);
                if den.abs() < 1e-9 {
                    return Err("la línea es paralela al plano".into());
                }
                let t = dot(sub(p.origin, axis.origin), n) / den;
                (add(axis.origin, scale(axis.dir, t)), "Cruce de la línea con el plano")
            }
            [Geo::Line { edge: Some(e), .. } | Geo::Curve { edge: e } | Geo::Circle { edge: e, .. }, Geo::Round { face, .. } | Geo::Sphere { face, .. } | Geo::Surface { face }]
            | [Geo::Round { face, .. } | Geo::Sphere { face, .. } | Geo::Surface { face }, Geo::Line { edge: Some(e), .. } | Geo::Curve { edge: e } | Geo::Circle { edge: e, .. }] => {
                let body = self.body()?;
                let (es, fs) = (body.edge_shape(*e).map_err(err)?, body.face_shape(*face).map_err(err)?);
                match es.min_distance(&fs) {
                    Some((d, p, _)) if d < tol.max(1e-6) * 10.0 => (p, "Cruce de la arista con la cara"),
                    _ => return Err("la arista no toca esa cara".into()),
                }
            }
            [Geo::Line { axis: a, .. }, Geo::Line { axis: b, .. }] => {
                // Lo más cerca entre las dos rectas; si no se cortan, error
                let (da, db) = (normalize(a.dir), normalize(b.dir));
                let w = sub(a.origin, b.origin);
                let (bb, d, e) = (dot(da, db), dot(da, w), dot(db, w));
                let den = 1.0 - bb * bb;
                if den.abs() < 1e-12 {
                    return Err("las dos líneas son paralelas".into());
                }
                let s = (bb * e - d) / den;
                let t = (e - bb * d) / den;
                let (p, q) = (add(a.origin, scale(da, s)), add(b.origin, scale(db, t)));
                if norm(sub(p, q)) > tol.max(1e-6) * 10.0 {
                    return Err("las dos líneas no se cruzan".into());
                }
                (p, "Cruce de dos líneas")
            }
            _ => return Err(format!("no sé armar un punto con eso ({} elegidos): un vértice; una arista (su medio o su centro); una esfera; dos puntos; una arista y una cara; dos líneas", g.len())),
        })
    }
}

/// Dónde está un punto sin calcular el árbol: uno suelto o del escaneo (directo o por
/// referencia a su operación). Lo usan las cotas que dan su medida a un parámetro.
fn fixed_point(doc: &Document, p: &PointSpec) -> R<P3> {
    match p {
        PointSpec::At { point } | PointSpec::Scan { point, .. } => Ok(*point),
        PointSpec::Reference { feature } => match doc.get(*feature).map(|f| &f.kind) {
            Some(FeatureKind::Point { def: PointSpec::At { point } | PointSpec::Scan { point, .. } }) => Ok(*point),
            _ => Err("punto que depende del modelo".into()),
        },
        _ => Err("punto que depende del modelo".into()),
    }
}

/// Las cotas que dan su medida a un parámetro, como parámetros (con su valor).
pub(crate) fn published_dimensions(doc: &Document) -> Vec<crate::document::Parameter> {
    doc.features
        .iter()
        .filter(|f| !f.suppressed)
        .filter_map(|f| {
            let FeatureKind::Dimension { measure, parameter: Some(name) } = &f.kind else { return None };
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            match dimension_geom(measure, &|_, p| fixed_point(doc, p)).ok()? {
                RefGeom::Dimension { value, .. } => Some(crate::document::Parameter { name: name.to_string(), expr: format!("{value}") }),
                _ => None,
            }
        })
        .collect()
}

/// Lo que mide una cota y cómo se dibuja; `point` resuelve cada punto.
fn dimension_geom(m: &DimensionKind, point: &dyn Fn(&str, &PointSpec) -> R<P3>) -> R<RefGeom> {
    let mid = |a: P3, b: P3| scale(add(a, b), 0.5);
    let mm = |value: f64, lines: Vec<Vec<P3>>, label: P3| RefGeom::Dimension { value, unit: "mm".into(), lines, label };
    Ok(match m {
        DimensionKind::Distance { a, b, axis } => {
            let (pa, pb) = (point("a", a)?, point("b", b)?);
            match axis {
                None => mm(norm(sub(pb, pa)), vec![vec![pa, pb]], mid(pa, pb)),
                Some(ax) => {
                    let i = match ax {
                        DimAxis::X => 0,
                        DimAxis::Y => 1,
                        DimAxis::Z => 2,
                    };
                    // La medida a lo largo del eje y, punteado, lo que falta hasta el otro punto
                    let mut q = pa;
                    q[i] = pb[i];
                    mm((pb[i] - pa[i]).abs(), vec![vec![pa, q], vec![q, pb]], mid(pa, q))
                }
            }
        }
        DimensionKind::Angle { a, vertex, b } => {
            let (pa, v, pb) = (point("a", a)?, point("vertex", vertex)?, point("b", b)?);
            let (da, db) = (sub(pa, v), sub(pb, v));
            if norm(da) < 1e-9 || norm(db) < 1e-9 {
                return Err("el vértice del ángulo no puede ser uno de los otros puntos".into());
            }
            let (ua, ub) = (normalize(da), normalize(db));
            let angle = dot(ua, ub).clamp(-1.0, 1.0).acos();
            // Arco cerca del vértice, de una recta a la otra
            let r = 0.3 * norm(da).min(norm(db));
            let w = sub(ub, scale(ua, dot(ua, ub)));
            let w = if norm(w) > 1e-9 { normalize(w) } else { ua };
            let arc: Vec<P3> = (0..=24)
                .map(|k| {
                    let t = angle * k as f64 / 24.0;
                    add(v, add(scale(ua, r * t.cos()), scale(w, r * t.sin())))
                })
                .collect();
            let label = arc[12];
            RefGeom::Dimension { value: angle.to_degrees(), unit: "°".into(), lines: vec![vec![pa, v, pb], arc], label }
        }
        DimensionKind::Surface { points, path } => {
            if points.len() < 2 {
                return Err("hacen falta al menos dos puntos".into());
            }
            if path.len() < 2 {
                return Err("para medir por la superficie hace falta el escaneo, con los puntos sobre él".into());
            }
            let len: f64 = path.windows(2).map(|w| norm(sub(w[1], w[0]))).sum();
            mm(len, vec![path.clone()], path[path.len() / 2])
        }
        DimensionKind::Diameter { fit, .. } => {
            let c = fit.ok_or("para medir el diámetro hace falta el escaneo, con el punto en una zona redonda")?;
            let d = normalize(c.direction);
            let v = sub(c.at, c.origin);
            let center = add(c.origin, scale(d, dot(v, d)));
            let across = sub(c.at, center);
            let far = if norm(across) > 1e-9 { sub(center, scale(normalize(across), c.radius)) } else { center };
            let near = if norm(across) > 1e-9 { add(center, scale(normalize(across), c.radius)) } else { center };
            mm(2.0 * c.radius, vec![vec![near, far]], center)
        }
        DimensionKind::Thickness { span, .. } => {
            let [a, b] = span.ok_or("para medir el espesor hace falta el escaneo, con el punto sobre él")?;
            mm(norm(sub(b, a)), vec![vec![a, b]], mid(a, b))
        }
    })
}

/// Tramos (vueltas, paso) de una hélice: extremos cerrados (`end_turns` con
/// `end_pitch`, por defecto un cuarto del paso) y en el medio las `turns`
/// activas; con `pitch2`, el paso cambia vuelta a vuelta de `pitch` a `pitch2`.
fn helix_parts(pitch: f64, turns: f64, pitch2: Option<f64>, end_turns: f64, end_pitch: Option<f64>) -> R<Vec<(f64, f64)>> {
    if turns <= 0.0 {
        return Err("las vueltas tienen que ser más que cero".into());
    }
    if pitch <= 0.0 || pitch2.is_some_and(|p| p <= 0.0) {
        return Err("el paso tiene que ser mayor que cero".into());
    }
    if end_turns < 0.0 {
        return Err("las vueltas de los extremos no pueden ser negativas".into());
    }
    let end_pitch = end_pitch.unwrap_or(pitch * 0.25);
    if end_turns > 0.0 && end_pitch <= 0.0 {
        return Err("el paso de los extremos tiene que ser mayor que cero".into());
    }
    let mut parts = Vec::new();
    if end_turns > 0.0 {
        parts.push((end_turns, end_pitch));
    }
    match pitch2 {
        Some(p2) if (p2 - pitch).abs() > 1e-9 => {
            // Una vuelta por tramo, con el paso de su mitad
            let mut done = 0.0;
            while done < turns - 1e-9 {
                let t = (turns - done).min(1.0);
                parts.push((t, pitch + (p2 - pitch) * (done + t / 2.0) / turns));
                done += t;
            }
        }
        _ => parts.push((turns, pitch)),
    }
    if end_turns > 0.0 {
        parts.push((end_turns, end_pitch));
    }
    Ok(parts)
}

/// Hélice (o espiral, con paso 0) por tramos como spline por puntos (32 por
/// vuelta): el radio pasa lineal de `r1` a `r2` y la altura sube con el paso de
/// cada tramo. Para cuando no hay TKHelix (OCCT anterior a la 8).
fn helix_spline(ax: Axis, parts: &[(f64, f64)], r1: f64, r2: f64, left: bool) -> cad_occt::Result<Shape> {
    let x = default_x(ax.dir);
    let y = cross(ax.dir, x);
    let hand = if left { -1.0 } else { 1.0 };
    let total: f64 = parts.iter().map(|p| p.0).sum();
    let mut points: Vec<P3> = Vec::new();
    let (mut done, mut h) = (0.0, 0.0);
    for (k, (t, pitch)) in parts.iter().enumerate() {
        let n = ((t * 32.0).ceil() as usize).max(4);
        for i in usize::from(k > 0)..=n {
            let s = done + t * i as f64 / n as f64;
            let a = hand * 2.0 * std::f64::consts::PI * s;
            let r = r1 + (r2 - r1) * s / total;
            let z = h + pitch * (s - done);
            points.push(add(add(ax.origin, scale(ax.dir, z)), add(scale(x, r * a.cos()), scale(y, r * a.sin()))));
        }
        done += t;
        h += pitch * t;
    }
    Shape::wire(&[Curve::Spline(points)])
}
