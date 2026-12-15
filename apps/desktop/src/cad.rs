//! CAD paramétrico: documento de operaciones sobre OpenCASCADE y escaneo → CAD.
//!
//! El documento (`cad_model::Document`) vive en el estado y se guarda en el
//! proyecto. El frontend lo edita entero y lo devuelve con [`cad_set_document`]:
//! así deshacer/rehacer son copias del documento y no hace falta un comando por
//! cada cambio. El recálculo queda en caché hasta el próximo cambio.
//!
//! Coordenadas: el CAD trabaja en mm con Z arriba. El visor muestra la escena
//! con Y arriba y en sus unidades: las mallas que van y vienen se convierten
//! acá (también la del escaneo, para que el sólido calce encima).

use std::collections::HashMap;
use crate::sync::Mutex;
use std::hash::{Hash, Hasher};

use cad_model::{
    AxisDef, BodyOp, Document, EdgeRef, FaceRef, FeatureKind, FeatureState, FeatureStatus, ImportFormat, Plane, PlaneDef,
    PlaneSpec, PointSpec, Region, Sketch, SolveReport, TabId, Tabs,
};
use cad_model::geom::P3;
use cad_scan::{CylinderPick, DetectOptions, Detection, OutlineOptions, PickOptions, PlanePick, ScanMesh, Section};
use converter_scene::{Animation, Channel as AnimChannel, IndexData, Interpolation, KeyframeValues, Mesh as SceneMesh, Node, Primitive, Scene, Transform, VertexAttribute};
use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, Response};
use tauri::AppHandle;

use crate::commands::{in_background, load_scene, MeshInfo, Progress};
use crate::state::AppState;

/// Error de cuerda de los teselados para el visor (mm) y ángulo (rad).
const VIEW_DEFLECTION: f64 = 0.05;
const VIEW_ANGLE: f64 = 0.25;

/// Recálculo vigente del documento.
pub struct CadCache {
    /// Huella del documento con el que se calculó
    pub doc_hash: u64,
    pub eval: cad_model::Evaluation,
    /// El recálculo anterior: ir y volver entre el borrador de una operación y
    /// el documento (cancelar, exportar con el diálogo abierto) no recalcula
    pub previous: Option<(u64, cad_model::Evaluation)>,
    /// Medidas ya calculadas por huella (con roscas, la masa tarda casi un
    /// segundo y se pedía en cada clic)
    pub measures: Vec<(u64, Measures)>,
}

/// Masa del sólido y de cada pieza, que solo dependen de la geometría.
#[derive(Clone)]
pub struct Measures {
    body: Option<BodyInfo>,
    parts: Vec<Option<cad_model::occt::MassInfo>>,
}

fn measures(eval: &cad_model::Evaluation) -> Measures {
    if eval.parts.iter().any(|p| p.mesh.is_some()) {
        return mesh_measures(eval);
    }
    let body = eval.body.as_ref().and_then(|b| {
        let m = b.mass().ok()?;
        Some(BodyInfo {
            volume: m.volume,
            area: m.area,
            bbox_min: m.bbox_min,
            bbox_max: m.bbox_max,
            faces: b.face_count(),
            edges: b.edge_count(),
            valid: b.is_valid(),
            center: m.center,
            inertia: m.inertia,
            axes: m.axes,
        })
    });
    Measures { body, parts: parts_mass(eval) }
}

/// ¿Se puede usar OCCT desde varios hilos? Con la 8 el manejo de errores es por hilo.
fn occt_parallel() -> bool {
    cad_model::occt::occt_version().starts_with('8')
}

/// Masa y caja de cada pieza (de su malla si la tiene). Con OCCT 8, en
/// paralelo: la masa solo lee la forma (copias livianas, sin teselar).
fn parts_mass(eval: &cad_model::Evaluation) -> Vec<Option<cad_model::occt::MassInfo>> {
    use rayon::prelude::*;
    let one = |p: &cad_model::Part| match &p.mesh {
        Some(m) => Some(cad_model::mesh_bool::mass(m)),
        None => p.shape.mass().ok(),
    };
    if eval.parts.len() < 2 || !occt_parallel() {
        return eval.parts.iter().map(one).collect();
    }
    let jobs: Vec<(cad_model::Shape, Option<cad_model::mesh_bool::MeshData>)> = eval.parts.iter().map(|p| (p.shape.clone(), p.mesh.clone())).collect();
    jobs.into_par_iter()
        .map(|(shape, mesh)| match mesh {
            Some(m) => Some(cad_model::mesh_bool::mass(&m)),
            None => shape.mass().ok(),
        })
        .collect()
}

/// Medidas con piezas de malla (libs/cad/PLAN_MALLAS.md): su masa sale de los
/// triángulos y no se validan con OCCT (son cerradas por construcción). Con un
/// hueso de 163 000 caras OCCT tardaba 18 s en la masa y 50 s en validar.
fn mesh_measures(eval: &cad_model::Evaluation) -> Measures {
    let parts = parts_mass(eval);
    let body = eval.body.as_ref().and_then(|b| {
        let all: Vec<_> = parts.iter().flatten().copied().collect();
        let m = cad_model::mesh_bool::combine_mass(&all)?;
        Some(BodyInfo {
            volume: m.volume,
            area: m.area,
            bbox_min: m.bbox_min,
            bbox_max: m.bbox_max,
            faces: b.face_count(),
            edges: b.edge_count(),
            valid: eval.parts.iter().all(|p| p.mesh.is_some() || p.shape.is_valid()),
            center: m.center,
            inertia: m.inertia,
            axes: m.axes,
        })
    });
    Measures { body, parts }
}

/// Malla del escaneo preparada para elegir zonas (cara a cara con el visor).
pub struct ScanCache {
    pub scene_hash: u64,
    pub mesh: ScanMesh,
    /// mm por unidad de la escena
    pub mm_per_unit: f64,
    /// Referencias ajustadas contra este escaneo (por el JSON de su `ScanFit`)
    pub fits: Mutex<HashMap<String, Option<cad_scan::ScanGeom>>>,
    /// Zonas libres ajustadas (borde, puntos de adentro, red) por el JSON de su semilla y ángulo
    pub zones: Mutex<HashMap<String, Option<(Vec<P3>, Vec<P3>, Option<cad_model::ScanGrid>)>>>,
    /// Caminos sobre la piel ya trazados (por el JSON de sus semillas)
    pub paths: Mutex<HashMap<String, Option<Vec<P3>>>>,
    /// Cuerpos del escaneo preparados (por holgura, espesor y triángulos)
    pub bodies: Mutex<HashMap<(u64, u64, usize), cad_model::ScanBodyMesh>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CadStatus {
    pub available: bool,
    pub occt_version: String,
    pub has_document: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SketchView {
    pub id: cad_model::FeatureId,
    pub plane: Plane,
    pub sketch: Sketch,
    pub report: SolveReport,
    pub regions: Vec<Region>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BodyInfo {
    pub volume: f64,
    pub area: f64,
    pub bbox_min: [f64; 3],
    pub bbox_max: [f64; 3],
    pub faces: usize,
    pub edges: usize,
    pub valid: bool,
    /// Centro de masa (mm) y momentos principales de inercia con densidad 1
    /// (mm⁵; × densidad en kg/mm³ = kg·mm²) con sus ejes.
    pub center: [f64; 3],
    pub inertia: [f64; 3],
    pub axes: [[f64; 3]; 3],
}

/// Resultado de recalcular: estado de cada operación, sketches resueltos y
/// medidas del sólido.
#[derive(Debug, Clone, Serialize)]
pub struct CadResult {
    pub status: Vec<FeatureStatus>,
    pub sketches: Vec<SketchView>,
    /// Sketches 3D resueltos, en el orden del árbol
    pub sketches3d: Vec<Sketch3dView>,
    pub body: Option<BodyInfo>,
    /// Parámetros calculados (valor o error)
    pub parameters: Vec<cad_model::ResolvedValue>,
    /// Campos calculados por fórmula (ruta → valor o error)
    pub bindings: Vec<cad_model::ResolvedValue>,
    /// Cambia con cada recálculo: el visor vuelve a pedir la malla
    pub version: u64,
    /// Operaciones que se calcularon en este recálculo (las demás, de la caché)
    pub recomputed: usize,
    /// Piezas, con sus caras y aristas dentro del cuerpo
    pub parts: Vec<PartView>,
    /// Planos, ejes y puntos de referencia, en el orden del árbol
    pub references: Vec<RefView>,
    /// Ensamble resuelto (si el documento tiene)
    pub assembly: Option<AssemblyView>,
    /// Roscas (agujeros roscados, roscas, tornillos y tuercas): para
    /// coordinarlas entre sí
    pub threads: Vec<cad_model::ThreadAxis>,
    pub gears: Vec<cad_model::GearAxis>,
    /// Piezas que reemplazó un corte que las partió o una unión (se ven tachadas)
    pub replaced: Vec<ReplacedView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplacedView {
    pub feature: cad_model::FeatureId,
    /// Las que salieron, con el nombre que tenían
    pub from: Vec<PartLabel>,
    pub into: Vec<cad_model::PartId>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartLabel {
    pub id: cad_model::PartId,
    pub name: String,
}

/// Número de cada pieza ("Pieza n"), contando también las reemplazadas, por
/// orden de creación: las que salen de un corte siguen después de las que ya
/// había y la tachada conserva el suyo.
fn part_numbers(doc: &Document, eval: &cad_model::Evaluation) -> HashMap<cad_model::PartId, usize> {
    let mut ids: Vec<cad_model::PartId> = eval.parts.iter().map(|p| p.id).collect();
    for r in &eval.replaced {
        for id in r.from.iter().chain(&r.into) {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
    }
    ids.sort_by_key(|id| (doc.index_of(id.feature), id.index));
    ids.into_iter().enumerate().map(|(n, id)| (id, n + 1)).collect()
}

#[derive(Debug, Clone, Serialize)]
pub struct Sketch3dView {
    pub id: cad_model::FeatureId,
    pub sketch: cad_model::Sketch3d,
    pub report: cad_model::Report3d,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssemblyView {
    pub solution: cad_model::AssemblySolution,
    /// Cambia con el ensamble o el diseño: el visor vuelve a pedir su malla
    pub version: u64,
    /// Conectores de cada unión rehechos desde sus caras (PLAN_ENSAMBLE EN1)
    pub connectors: Vec<MateConnectors>,
    /// Conectores cuya cara, borde o vértice ya no está
    pub lost: Vec<cad_model::assembly_refs::LostConnector>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MateConnectors {
    pub id: u32,
    pub a: cad_model::Connector,
    pub b: cad_model::Connector,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub c: Option<cad_model::Connector>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RefView {
    pub id: cad_model::FeatureId,
    #[serde(flatten)]
    pub geom: cad_model::RefGeom,
    /// En las referencias por clics, qué se dedujo de lo elegido
    #[serde(skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PartView {
    pub id: cad_model::PartId,
    pub name: String,
    /// Rango [desde, hasta) de caras y de aristas del cuerpo
    pub faces: [usize; 2],
    pub edges: [usize; 2],
    pub volume: f64,
    pub area: f64,
    pub center: [f64; 3],
    /// Superficie (sin volumen) en vez de sólido
    pub surface: bool,
    /// Salió de un corte o una unión: la pieza de la que hereda color,
    /// material y si está oculta (la más cercana que los tiene puestos)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherit: Option<cad_model::PartId>,
    /// Se compra (pieza de la biblioteca o marcada): no se fabrica
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub purchased: bool,
    /// De contexto de un ensamble (EN14): solo de referencia, no se fabrica ni se exporta
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub context: bool,
}

fn inherit_from(doc: &Document, eval: &cad_model::Evaluation, id: cad_model::PartId) -> Option<cad_model::PartId> {
    let mut cur = id;
    for _ in 0..64 {
        if cur != id && doc.parts.iter().any(|p| p.part == cur) {
            return Some(cur);
        }
        cur = *eval.replaced.iter().find(|r| r.into.contains(&cur))?.from.first()?;
    }
    None
}

/// "#rrggbb" → (r, g, b) en 0..1.
fn hex_rgb(s: &str) -> Option<[f64; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| v as f64 / 255.0);
    Some([c(0)?, c(2)?, c(4)?])
}

/// Nombre de cada pieza: el que le puso el usuario, el de catálogo, el que trae
/// su STEP o IGES, o "Pieza n".
fn part_name(doc: &Document, id: cad_model::PartId, n: usize) -> String {
    // Sin nombre puesto: las piezas estándar se llaman por su catálogo
    let standard = || match doc.get(id.feature).map(|f| &f.kind) {
        Some(FeatureKind::Primitive(p)) if id.index == 0 => cad_model::standard::describe(&p.shape),
        // Las de un STEP o IGES, con el nombre que traen
        Some(FeatureKind::Import { names, .. }) => names.get(id.index as usize).filter(|n| !n.is_empty()).cloned(),
        _ => None,
    };
    doc.parts.iter().find(|p| p.part == id).and_then(|p| p.name.clone()).or_else(standard).unwrap_or_else(|| format!("Pieza {n}"))
}

fn doc_hash(doc: &Document) -> u64 {
    doc.geometry_hash()
}

fn require_occt() -> Result<(), String> {
    if cad_model::occt::available() {
        Ok(())
    } else {
        Err("Esta compilación no incluye el núcleo CAD (OpenCASCADE)".into())
    }
}

/// Recalcula lo que muestra el visor (el borrador abierto, o el documento) si
/// cambió desde la última vez.
fn evaluate(state: &AppState) -> Result<CadResult, String> {
    let preview = state.cad_preview.lock().unwrap().clone();
    let doc = match preview {
        Some(d) => d,
        None => state.cad_doc().ok_or("No hay un diseño abierto")?,
    };
    evaluate_doc(state, &doc)
}

/// Cuánto entra en la pieza escaneada (o sale de ella, al grabar) la capa de un relieve
const RELIEF_EMBED_MM: f64 = 0.5;

/// Las referencias tomadas del escaneo, ajustadas contra el escaneo de hoy,
/// y los cuerpos del escaneo con su malla preparada (`None` si el diseño no
/// usa el escaneo o no hay: se usa lo guardado). Así siguen al escaneo si se
/// alinea, se deshace o se repara.
fn fit_scan_references(state: &AppState, doc: &Document) -> Option<Document> {
    if !doc.features.iter().any(|f| uses_scan(&f.kind)) {
        return None;
    }
    let mut out = doc.clone();
    // Con la pieza escaneada (el STL entero como cuerpo, PLAN_ESCANEO N1) un relieve que se une
    // o se resta entra un poco en el material: su piel es la de vóxeles, no el STL exacto, y sin
    // eso podían quedar rendijas finas entre la capa y la pieza
    let piece = doc.features.iter().any(|f| {
        !f.suppressed
            && matches!(&f.kind, FeatureKind::ScanBody(b) if b.op == BodyOp::New && b.region.is_none() && b.paint.is_none() && b.thickness == 0.0 && b.offset == 0.0)
    });
    let done = with_scan(state, |scan| {
        let mut fits = scan.fits.lock().unwrap();
        let mut geom = |fit: &cad_model::ScanFit| {
            let key = serde_json::to_string(fit).unwrap_or_default();
            fits.entry(key).or_insert_with(|| cad_scan::fit_reference(&scan.mesh, fit, &PickOptions::default()).ok()).clone()
        };
        for f in &mut out.features {
            match &mut f.kind {
                FeatureKind::Plane { def: PlaneDef::Scan { fit, plane } } => {
                    if let Some(cad_scan::ScanGeom::Plane(p)) = geom(fit) {
                        *plane = p;
                    }
                }
                FeatureKind::Axis { def: AxisDef::Scan { fit, origin, direction } } => {
                    if let Some(cad_scan::ScanGeom::Axis { origin: o, direction: d }) = geom(fit) {
                        (*origin, *direction) = (o, d);
                    }
                }
                FeatureKind::Point { def: PointSpec::Scan { fit, point } } => {
                    if let Some(cad_scan::ScanGeom::Point(p)) = geom(fit) {
                        *point = p;
                    }
                }
                // Solo lo que no está suprimido ni vuelto atrás (prepararlo tarda)
                FeatureKind::ScanBody(b) if !f.suppressed => {
                    // Los toques del pincel siguen al escaneo como las referencias
                    if let Some(p) = &mut b.paint {
                        p.dabs = std::mem::take(&mut p.dabs).into_iter().filter_map(|d| scan.mesh.fit_dab(d)).collect();
                    }
                    b.mesh = Some(if b.exact { exact_scan_mesh(scan) } else { scan_body_mesh(scan, b.offset, b.thickness, b.faces) });
                }
                FeatureKind::ScanSurface(sf) if !f.suppressed => {
                    let key = serde_json::to_string(&(&sf.seed, sf.angle)).unwrap_or_default();
                    let zone = scan
                        .zones
                        .lock()
                        .unwrap()
                        .entry(key)
                        .or_insert_with(|| {
                            let (t, _) = scan.mesh.locate(&sf.seed)?;
                            let mut z = scan.mesh.free_zone(t, sf.angle, 150)?;
                            z.fit_surface(&scan.mesh)?;
                            Some((z.boundary, z.interior, z.grid))
                        })
                        .clone();
                    if let Some((b, i, g)) = zone {
                        (sf.boundary, sf.interior, sf.grid) = (b, i, g);
                    }
                    if let Some(seed) = &sf.close
                        && let Some((t, _)) = scan.mesh.locate(seed)
                        && let Ok(p) = cad_scan::pick_plane(&scan.mesh, t, &PickOptions::default())
                    {
                        sf.close_plane = Some(p.plane);
                    }
                }
                // Puntos del sketch 3D pegados a la piel: siguen al escaneo
                FeatureKind::Sketch3d { sketch } => {
                    for c in sketch.constraints.iter_mut() {
                        if let cad_model::sketch3d::Constraint3d::Attach { target: PointSpec::Scan { fit, point }, .. } = c
                            && let Some(cad_scan::ScanGeom::Point(q)) = geom(fit)
                        {
                            *point = q;
                        }
                    }
                }
                // Curva suave con puntos tomados sobre la piel: cada uno sigue al escaneo
                FeatureKind::Curve { def: cad_model::CurveDef::Points { points, .. } } => {
                    for p in points.iter_mut() {
                        if let PointSpec::Scan { fit, point } = p
                            && let Some(cad_scan::ScanGeom::Point(q)) = geom(fit)
                        {
                            *point = q;
                        }
                    }
                }
                FeatureKind::Curve { def: cad_model::CurveDef::ScanPath { seeds, closed, points } } => {
                    let key = serde_json::to_string(&(&*seeds, *closed)).unwrap_or_default();
                    let traced = scan
                        .paths
                        .lock()
                        .unwrap()
                        .entry(key)
                        .or_insert_with(|| {
                            let stops = seeds.iter().map(|s| scan.mesh.locate(s)).collect::<Option<Vec<_>>>()?;
                            scan.mesh.geodesic(&stops, *closed)
                        })
                        .clone();
                    if let Some(p) = traced {
                        *points = p;
                    }
                }
                FeatureKind::Curve { def: cad_model::CurveDef::ScanProjected { offset, mesh, .. } } if !f.suppressed => {
                    *mesh = Some(scan_body_mesh(scan, *offset, 0.0, SCAN_FACES));
                }
                FeatureKind::Extrude(cad_model::Extrude { extent: cad_model::Extent::UpToScan { offset, mesh }, .. }) if !f.suppressed => {
                    *mesh = Some(scan_body_mesh(scan, *offset, 0.0, SCAN_FACES));
                }
                FeatureKind::FaceToScan { offset, mesh, .. } if !f.suppressed => *mesh = Some(scan_body_mesh(scan, *offset, 0.0, SCAN_FACES)),
                FeatureKind::Relief(r) if !f.suppressed => {
                    r.mesh = Some(scan_body_mesh(scan, 0.0, 0.0, r.faces));
                    // Pareja sobre la piel: la carcasa de la altura (hacia adentro si es grabado)
                    let embed = if piece && r.op != BodyOp::New { RELIEF_EMBED_MM } else { 0.0 };
                    r.shell = (r.mode == cad_model::ReliefMode::Even && r.height > 0.0).then(|| {
                        if r.inward {
                            // Grabado: arranca un poco afuera de la piel para cortar limpio
                            scan_body_mesh(scan, embed, -(r.height + embed), r.faces)
                        } else {
                            scan_body_mesh(scan, -embed, r.height + embed, r.faces)
                        }
                    });
                    // Envolver: el escaneo tal cual, y el ancla donde está hoy
                    if let cad_model::ReliefMap::Wrap { anchor, .. } = &mut r.map {
                        if let Some(a) = anchor
                            && let Some((t, at)) = scan.mesh.locate(a)
                        {
                            a.triangle = t;
                            a.at = at;
                        }
                        r.skin = Some(cad_model::ScanBodyMesh {
                            hash: scan.scene_hash,
                            data: std::sync::Arc::new((scan.mesh.vertices.clone(), scan.mesh.triangles.clone())),
                            error: None,
                        });
                    }
                }
                FeatureKind::Rib { scan: Some(r), .. } if !f.suppressed => r.mesh = Some(scan_body_mesh(scan, r.offset, 0.0, SCAN_FACES)),
                // Cotas sobre el escaneo: lo que se mide en la malla
                FeatureKind::Dimension { measure, .. } if !f.suppressed => match measure {
                    cad_model::DimensionKind::Surface { points, path } => {
                        let seeds: Option<Vec<_>> = points.iter().map(|p| scan_seed_of(doc, p)).collect();
                        if let Some(seeds) = seeds {
                            let key = serde_json::to_string(&(&seeds, false)).unwrap_or_default();
                            let traced = scan
                                .paths
                                .lock()
                                .unwrap()
                                .entry(key)
                                .or_insert_with(|| {
                                    let stops = seeds.iter().map(|s| scan.mesh.locate(s)).collect::<Option<Vec<_>>>()?;
                                    scan.mesh.geodesic(&stops, false)
                                })
                                .clone();
                            if let Some(p) = traced {
                                *path = p;
                            }
                        }
                    }
                    cad_model::DimensionKind::Diameter { at, fit } => {
                        if let Some(seed) = scan_seed_of(doc, at)
                            && let Some((t, p)) = scan.mesh.locate(&seed)
                            && let Ok(c) = cad_scan::pick_cylinder(&scan.mesh, t, &PickOptions::default())
                        {
                            *fit = Some(cad_model::DimCylinder { origin: c.origin, direction: c.direction, radius: c.radius, at: p });
                        }
                    }
                    cad_model::DimensionKind::Thickness { at, span } => {
                        if let Some(seed) = scan_seed_of(doc, at)
                            && let Some((t, p)) = scan.mesh.locate(&seed)
                        {
                            // Hacia adentro por la normal hasta salir por la cara de enfrente
                            let n = scan.mesh.face_normals[t as usize];
                            let inward = [-n[0], -n[1], -n[2]];
                            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
                            if let Some((d, _)) = scan.mesh.raycast_exit(p, inward, 1e-6) {
                                *span = Some([p, [p[0] + inward[0] / len * d, p[1] + inward[1] / len * d, p[2] + inward[2] / len * d]]);
                            }
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        Ok(())
    });
    done.ok().map(|_| out)
}

/// El documento de la pestaña `tab` (`None`: la activa) listo para recalcular,
/// o `None` si va tal cual: las referencias del escaneo al día, las variables
/// del proyecto y las piezas traídas de otras pestañas (calculadas con la caché
/// de operaciones).
fn prepared(state: &AppState, tab: Option<TabId>, doc: &Document) -> Option<Document> {
    let fitted = fit_scan_references(state, doc);
    let tabs = state.cad_tabs.lock().unwrap();
    let derived = Tabs::has_derived(doc);
    if !derived && tabs.variables.is_empty() {
        return fitted;
    }
    let mut out = fitted.unwrap_or_else(|| doc.clone());
    tabs.add_variables(&mut out);
    if derived {
        let tab = tab.unwrap_or(tabs.active);
        tabs.fill_derived(tab, &mut out, &mut |d| {
            let fitted = fit_scan_references(state, d);
            fitted.as_ref().unwrap_or(d).evaluate_with(&mut state.cad_ops.lock().unwrap())
        });
    }
    Some(out)
}

/// Dónde está sobre el escaneo un punto de una cota: un punto (o una normal) tomado del
/// escaneo, directo o por referencia a su operación.
fn scan_seed_of(doc: &Document, p: &PointSpec) -> Option<cad_model::ScanSeed> {
    let fit = match p {
        PointSpec::Scan { fit, .. } => fit,
        PointSpec::Reference { feature } => match &doc.get(*feature)?.kind {
            FeatureKind::Point { def: PointSpec::Scan { fit, .. } } => fit,
            FeatureKind::Axis { def: AxisDef::Scan { fit, .. } } => fit,
            _ => return None,
        },
        _ => return None,
    };
    match fit {
        cad_model::ScanFit::Points { .. } => None,
        cad_model::ScanFit::Zone { seed }
        | cad_model::ScanFit::Cylinder { seed }
        | cad_model::ScanFit::Point { seed }
        | cad_model::ScanFit::Normal { seed }
        | cad_model::ScanFit::Surface { seed } => {
            Some(seed.clone())
        }
    }
}

fn uses_scan(kind: &FeatureKind) -> bool {
    if let FeatureKind::Sketch3d { sketch } = kind {
        return sketch
            .constraints
            .iter()
            .any(|c| matches!(c, cad_model::sketch3d::Constraint3d::Attach { target: PointSpec::Scan { .. }, .. }));
    }
    if let FeatureKind::Curve { def: cad_model::CurveDef::Points { points, .. } } = kind {
        return points.iter().any(|p| matches!(p, PointSpec::Scan { .. }));
    }
    matches!(
        kind,
        FeatureKind::Plane { def: PlaneDef::Scan { .. } }
            | FeatureKind::Axis { def: AxisDef::Scan { .. } }
            | FeatureKind::Point { def: PointSpec::Scan { .. } }
            | FeatureKind::ScanBody(_)
            | FeatureKind::Extrude(cad_model::Extrude { extent: cad_model::Extent::UpToScan { .. }, .. })
            | FeatureKind::FaceToScan { .. }
            | FeatureKind::Relief(_)
            | FeatureKind::Rib { scan: Some(_), .. }
            | FeatureKind::Curve { def: cad_model::CurveDef::ScanPath { .. } | cad_model::CurveDef::ScanProjected { .. } }
            | FeatureKind::ScanSurface(_)
            | FeatureKind::Dimension {
                measure: cad_model::DimensionKind::Surface { .. } | cad_model::DimensionKind::Diameter { .. } | cad_model::DimensionKind::Thickness { .. },
                ..
            }
    )
}

/// Triángulos del escaneo cuando lo usa otra operación (extruir hasta él)
const SCAN_FACES: usize = 20_000;

/// Si la malla del escaneo tiene fallas (bordes abiertos, aristas de más de dos
/// caras o mal orientadas, caras repetidas), el motivo para el usuario: hay
/// que repararla en Preparar antes de usarla como sólido en el diseño.
fn scan_mesh_faults(scan: &ScanCache) -> Option<String> {
    let p = cad_scan::solid_problems(&scan.mesh.vertices, &scan.mesh.triangles);
    let bad = p.unmatched + p.repeated;
    (bad > 0).then(|| {
        format!(
            "el modelo tiene fallas ({bad} aristas abiertas, mal cosidas o caras repetidas): repáralo en Preparar → Reparar (con «Unir cuerpos solapados» si se cruza consigo mismo) antes de usarlo en el diseño"
        )
    })
}

/// El escaneo cerrado con la holgura (o la carcasa de ese espesor), listo para
/// sólido (en caché por escaneo, holgura, espesor y triángulos). Si no se
/// puede, la malla queda vacía con el motivo.
fn scan_body_mesh(scan: &ScanCache, offset: f64, thickness: f64, faces: usize) -> cad_model::ScanBodyMesh {
    use std::hash::{Hash, Hasher};
    let faces = faces.clamp(cad_scan::MIN_FACES, cad_scan::MAX_FACES);
    let key = (offset.to_bits(), thickness.to_bits(), faces);
    let mut bodies = scan.bodies.lock().unwrap();
    // Cada una pesa ~1 MB cada 20 000 triángulos: no guardar cada holgura probada
    if bodies.len() >= 6 && !bodies.contains_key(&key) {
        bodies.clear();
    }
    bodies
        .entry(key)
        .or_insert_with(|| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (scan.scene_hash, key).hash(&mut h);
            // Una malla con fallas no se usa: primero se repara en Preparar
            if let Some(e) = scan_mesh_faults(scan) {
                e.hash(&mut h);
                return cad_model::ScanBodyMesh { hash: h.finish(), data: Default::default(), error: Some(e) };
            }
            let options = cad_scan::BodyOptions { faces, offset, thickness };
            match cad_scan::prepare_body(&scan.mesh.vertices, &scan.mesh.triangles, &options) {
                Ok(b) => cad_model::ScanBodyMesh { hash: h.finish(), data: std::sync::Arc::new((b.vertices, b.triangles)), error: None },
                Err(e) => {
                    e.hash(&mut h);
                    cad_model::ScanBodyMesh { hash: h.finish(), data: Default::default(), error: Some(e) }
                }
            }
        })
        .clone()
}

/// El escaneo tal cual, para «detalle completo»: tiene que ser una malla
/// cerrada (cada arista entre dos triángulos, bien orientados); si no, queda
/// vacía con el motivo. Hasta 300 000 triángulos (las booleanas cuestan ~0,2
/// ms por cara).
fn exact_scan_mesh(scan: &ScanCache) -> cad_model::ScanBodyMesh {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (scan.scene_hash, "exacto").hash(&mut h);
    let (v, t) = (&scan.mesh.vertices, &scan.mesh.triangles);
    let error = if t.len() > 300_000 {
        Some(format!("el STL tiene {} triángulos: «Detalle completo» va hasta 300 000 (simplificarlo en Preparar)", t.len()))
    } else {
        scan_mesh_faults(scan)
    };
    match error {
        None => cad_model::ScanBodyMesh { hash: h.finish(), data: std::sync::Arc::new((v.clone(), t.clone())), error: None },
        Some(e) => cad_model::ScanBodyMesh { hash: h.finish(), data: Default::default(), error: Some(e) },
    }
}

/// Las pestañas de diseño y las variantes del ensamble `asm` (un diseño en
/// otra configuración, con su número de `VARIANT_BASE` en adelante), con las
/// referencias del escaneo al día, para un ensamble
fn design_tabs(state: &AppState, asm: TabId) -> Vec<(TabId, Document)> {
    let (designs, variants) = {
        let tabs = state.cad_tabs.lock().unwrap();
        let designs: Vec<(TabId, Document)> = tabs
            .tabs
            .iter()
            .filter_map(|t| match &t.kind {
                cad_model::TabKind::Design { document } => Some((t.id, (**document).clone())),
                cad_model::TabKind::Assembly { .. } => None,
            })
            .collect();
        (designs, tabs.variant_documents(asm))
    };
    let mut out: Vec<(TabId, Document)> = designs.into_iter().map(|(id, d)| (id, prepared(state, Some(id), &d).unwrap_or(d))).collect();
    out.extend(variants.into_iter().map(|(vtab, studio, d)| (vtab, prepared(state, Some(studio), &d).unwrap_or(d))));
    out
}

/// Huella de los diseños del ensamble `asm` sin copiarlos ni prepararlos
/// (cada consulta copiaba todos los documentos): solo cuando `prepared` no
/// depende de nada fuera de las pestañas (ningún diseño usa el escaneo ni trae
/// de otra pestaña). Las variables y las variantes entran en la huella.
fn quick_designs_hash(tabs: &Tabs, asm: TabId) -> Option<u64> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for t in &tabs.tabs {
        if let cad_model::TabKind::Design { document } = &t.kind {
            if Tabs::has_derived(document) || document.features.iter().any(|f| uses_scan(&f.kind)) {
                return None;
            }
            (t.id, document.geometry_hash()).hash(&mut h);
        }
    }
    tabs.variants(asm).hash(&mut h);
    serde_json::to_string(&tabs.variables).unwrap_or_default().hash(&mut h);
    Some(h.finish())
}

/// Huella de todos los diseños (lo que cambia el recálculo de un ensamble)
fn designs_hash(designs: &[(TabId, Document)]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for (id, d) in designs {
        (id, doc_hash(d)).hash(&mut h);
    }
    h.finish()
}

/// Huella de los subensambles del ensamble `asm` (y los suyos): lo que cambia
/// sus piezas rígidas. El ensamble mismo no entra: arrastrar no recalcula.
fn subassemblies_hash(tabs: &Tabs, asm: TabId, h: &mut impl Hasher, depth: usize) {
    if depth > MAX_NESTING {
        return;
    }
    for sub in tabs.subassemblies(asm) {
        (sub, serde_json::to_string(&tabs.flat_assembly(sub)).unwrap_or_default()).hash(h);
        subassemblies_hash(tabs, sub, h, depth + 1);
    }
}

/// Hasta cuántos ensambles uno dentro de otro
const MAX_NESTING: usize = 8;

/// El recálculo juntado del ensamble `asm`: sus diseños (y variantes) y una
/// pieza rígida por cada subensamble
fn merged_assembly(state: &AppState, asm: TabId, depth: usize) -> (Vec<(TabId, Document)>, cad_model::Evaluation) {
    let designs = design_tabs(state, asm);
    let mut merged = {
        let mut ops = state.cad_ops.lock().unwrap();
        let evals: Vec<(TabId, cad_model::Evaluation)> = designs.iter().map(|(id, d)| (*id, d.evaluate_with(&mut ops))).collect();
        cad_model::merge_evaluations(evals.iter().map(|(id, e)| (*id, e)))
    };
    add_subassemblies(state, asm, &mut merged, depth);
    (designs, merged)
}

/// Agrega al recálculo del ensamble `asm` una pieza rígida por cada subensamble suyo
fn add_subassemblies(state: &AppState, asm: TabId, merged: &mut cad_model::Evaluation, depth: usize) {
    if depth > MAX_NESTING {
        return;
    }
    let subs = state.cad_tabs.lock().unwrap().subassemblies(asm);
    for sub in subs {
        let (_, sub_eval) = merged_assembly(state, sub, depth + 1);
        if let Some(p) = state.cad_tabs.lock().unwrap().subassembly_part(sub, &sub_eval) {
            merged.parts.push(p);
        }
    }
}

/// Nombre de cada pieza del recálculo juntado de un ensamble, como se llama
/// en su pestaña (numeradas en su diseño, no entre todas); un subensamble, el de su pestaña
fn assembly_part_names(tabs: &Tabs, designs: &[(TabId, Document)], merged: &cad_model::Evaluation) -> Vec<(cad_model::PartId, String)> {
    let mut out: Vec<(cad_model::PartId, String)> = merged
        .parts
        .iter()
        .filter_map(|p| {
            let t = tabs.get(cad_model::split_tab_feature(p.id.feature).0)?;
            (!t.kind.is_design()).then(|| (p.id, t.name.clone()))
        })
        .collect();
    for (tab, doc) in designs {
        let mut ids: Vec<cad_model::PartId> = merged
            .parts
            .iter()
            .map(|p| p.id)
            .filter(|id| cad_model::split_tab_feature(id.feature).0 == *tab)
            .map(|id| cad_model::PartId { feature: cad_model::split_tab_feature(id.feature).1, index: id.index })
            .collect();
        ids.sort_by_key(|id| (doc.index_of(id.feature), id.index));
        for (n, id) in ids.into_iter().enumerate() {
            out.push((cad_model::PartId { feature: cad_model::tab_feature(*tab, id.feature), index: id.index }, part_name(doc, id, n + 1)));
        }
    }
    out
}

/// Lo que deja [`refresh_cache`] para armar el resultado: la huella y los
/// diseños del ensamble o el documento preparado (referencias del escaneo al día).
struct Refreshed {
    hash: u64,
    designs: Option<Vec<(TabId, Document)>>,
    fitted: Option<Document>,
}

/// Deja la caché del recálculo al día con `doc` y la devuelve tomada (así nadie
/// la cambia antes de leerla). Lo que solo necesita la caché al día (elegir
/// caras, medir, la malla) llama a esto y no arma el [`CadResult`] entero
/// (PLAN_RENDIMIENTO R2: 27 comandos lo armaban y lo botaban).
fn refresh_cache<'a>(state: &'a AppState, doc: &Document) -> Result<(Refreshed, std::sync::MutexGuard<'a, Option<CadCache>>), String> {
    refresh_cache_with(state, doc, true)
}

/// [`refresh_cache`]; sin `need_designs` (solo la caché al día), un ensamble
/// cuya huella sale sin copiar los diseños no los copia si la caché acierta.
fn refresh_cache_with<'a>(state: &'a AppState, doc: &Document, need_designs: bool) -> Result<(Refreshed, std::sync::MutexGuard<'a, Option<CadCache>>), String> {
    // Antes de esperar cerrojos: un `cad_cancel` que llegue mientras tanto también lo corta
    let generation = CAD_GENERATION.load(std::sync::atomic::Ordering::Relaxed);
    // Pestaña de ensamble: el recálculo es el de todos los diseños juntos
    let active = state.cad_tabs.lock().unwrap().active;
    let in_assembly = state.cad_in_assembly();
    // La huella rápida, cuando la hay, es la clave siempre (también al recalcular)
    let quick = in_assembly
        .then(|| {
            let tabs = state.cad_tabs.lock().unwrap();
            quick_designs_hash(&tabs, active).map(|d| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (1u8, d).hash(&mut h);
                subassemblies_hash(&tabs, active, &mut h, 0);
                h.finish()
            })
        })
        .flatten();
    if let Some(q) = quick
        && !need_designs
    {
        let mut cache = state.cad_cache.lock().unwrap();
        let hit = match cache.take() {
            Some(c) if c.doc_hash == q => {
                *cache = Some(c);
                true
            }
            Some(CadCache { doc_hash, eval, previous: Some((h, prev)), measures }) if h == q => {
                *cache = Some(CadCache { doc_hash: h, eval: prev, previous: Some((doc_hash, eval)), measures });
                true
            }
            other => {
                *cache = other;
                false
            }
        };
        if hit {
            return Ok((Refreshed { hash: q, designs: None, fitted: None }, cache));
        }
    }
    let designs = in_assembly.then(|| design_tabs(state, active));
    let fitted = designs.is_none().then(|| prepared(state, None, doc)).flatten();
    let doc = fitted.as_ref().unwrap_or(doc);
    let hash = match (&designs, quick) {
        (Some(_), Some(q)) => q,
        (Some(d), None) => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            designs_hash(d).hash(&mut h);
            subassemblies_hash(&state.cad_tabs.lock().unwrap(), active, &mut h, 0);
            h.finish()
        }
        (None, _) => doc_hash(doc),
    };
    let mut cache = state.cad_cache.lock().unwrap();
    match cache.take() {
        Some(c) if c.doc_hash == hash => *cache = Some(c),
        Some(CadCache { doc_hash, eval, previous: Some((h, prev)), measures }) if h == hash => {
            *cache = Some(CadCache { doc_hash: h, eval: prev, previous: Some((doc_hash, eval)), measures });
        }
        old => {
            let eval = match &designs {
                Some(designs) => {
                    let mut merged = {
                        let mut ops = state.cad_ops.lock().unwrap();
                        let evals: Vec<(TabId, cad_model::Evaluation)> = designs.iter().map(|(id, d)| (*id, d.evaluate_with(&mut ops))).collect();
                        cad_model::merge_evaluations(evals.iter().map(|(id, e)| (*id, e)))
                    };
                    add_subassemblies(state, active, &mut merged, 0);
                    merged
                }
                None => {
                    // Un diseño se corta si llega otro cambio (`cad_cancel`) antes de terminar
                    let mut ops = state.cad_ops.lock().unwrap();
                    ops.cancel = Some((&CAD_GENERATION, generation));
                    let eval = doc.evaluate_with(&mut ops);
                    ops.cancel = None;
                    eval
                }
            };
            if eval.cancelled {
                *cache = old;
                return Err(CANCELLED.into());
            }
            let measures = old.as_ref().map(|c| c.measures.clone()).unwrap_or_default();
            let previous = old.map(|c| (c.doc_hash, c.eval));
            *cache = Some(CadCache { doc_hash: hash, eval, previous, measures });
        }
    }
    Ok((Refreshed { hash, designs, fitted }, cache))
}

/// Sube con cada `cad_cancel`: el recálculo de un diseño que empezó antes se corta
static CAD_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Error de un recálculo cortado por otro cambio (la interfaz no lo muestra)
pub const CANCELLED: &str = "Recálculo reemplazado por uno más nuevo";

/// Llegó otro cambio del diseño: el recálculo en curso ya no sirve y para
/// antes de su próxima operación (lo calculado queda en la caché)
#[tauri::command]
pub fn cad_cancel() {
    CAD_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// [`evaluate`] sin armar el resultado: la caché al día con lo que muestra el visor.
fn ensure_evaluated(state: &AppState) -> Result<(), String> {
    let preview = state.cad_preview.lock().unwrap().clone();
    let doc = match preview {
        Some(d) => d,
        None => state.cad_doc().ok_or("No hay un diseño abierto")?,
    };
    refresh_cache_with(state, &doc, false).map(|_| ())
}

/// Recalcula el documento guardado, sin el borrador (exportar, pasar a modelo),
/// sin armar el resultado.
fn ensure_committed(state: &AppState) -> Result<(), String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    refresh_cache_with(state, &doc, false).map(|_| ())
}

fn evaluate_doc(state: &AppState, doc: &Document) -> Result<CadResult, String> {
    let (Refreshed { hash, designs, fitted }, mut cache) = refresh_cache(state, doc)?;
    let doc = fitted.as_ref().unwrap_or(doc);
    let c = cache.as_mut().unwrap();
    let m = match c.measures.iter().find(|(h, _)| *h == hash) {
        Some((_, m)) => m.clone(),
        None => {
            let m = measures(&c.eval);
            // Las dos últimas (documento y borrador)
            c.measures.insert(0, (hash, m.clone()));
            c.measures.truncate(2);
            m
        }
    };
    let eval = &c.eval;
    // Ensamble: las piezas con el nombre que tienen en su pestaña
    let named;
    let doc = match &designs {
        Some(designs) => {
            let tabs = state.cad_tabs.lock().unwrap();
            let mut parts = tabs.flat_part_props(tabs.active, &assembly_part_names(&tabs, designs, eval)).0;
            // El mismo nombre en dos pestañas: se aclara de cuál es
            let names: Vec<Option<String>> = parts.iter().map(|p| p.name.clone()).collect();
            for p in &mut parts {
                let Some(name) = &p.name else { continue };
                if names.iter().filter(|n| n.as_ref() == Some(name)).count() > 1
                    && let Some(tab) = tabs.get(cad_model::split_tab_feature(p.part.feature).0)
                {
                    p.name = Some(format!("{name} ({})", tab.name));
                }
            }
            let mut d = doc.clone();
            d.parts = parts;
            named = d;
            &named
        }
        None => doc,
    };
    let mut sketches: Vec<SketchView> = eval
        .sketches
        .iter()
        .map(|(id, r)| SketchView {
            id: *id,
            plane: r.plane,
            sketch: r.sketch.clone(),
            report: r.report.clone(),
            regions: r.regions.clone(),
        })
        .collect();
    sketches.sort_by_key(|s| doc.index_of(s.id));
    let mut sketches3d: Vec<Sketch3dView> = eval.sketches3d.iter().map(|(id, r)| Sketch3dView { id: *id, sketch: r.sketch.clone(), report: r.report.clone() }).collect();
    sketches3d.sort_by_key(|s| doc.index_of(s.id));
    let body = m.body;
    let parts = part_views(doc, eval, &m.parts);
    let numbers = part_numbers(doc, eval);
    let replaced = eval
        .replaced
        .iter()
        .map(|r| ReplacedView {
            feature: r.feature,
            from: r.from.iter().map(|&id| PartLabel { id, name: part_name(doc, id, numbers.get(&id).copied().unwrap_or(0)) }).collect(),
            into: r.into.clone(),
        })
        .collect();
    let assembly = doc.assembly.as_ref().map(|a| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        hash.hash(&mut h);
        serde_json::to_string(a).unwrap_or_default().hash(&mut h);
        let (ready, solution, lost) = cad_model::assembly_refs::solve_with(eval, a);
        // Los conectores como quedaron (siguen a sus caras): el visor arrastra y dibuja con estos
        let connectors = ready.mates.iter().map(|m| MateConnectors { id: m.id, a: m.a.clone(), b: m.b.clone(), c: m.c.clone() }).collect();
        AssemblyView { solution, version: h.finish(), connectors, lost }
    });
    let mut references: Vec<RefView> = eval.references.iter().map(|(id, g)| RefView { id: *id, geom: g.clone(), how: eval.ref_kinds.get(id).cloned() }).collect();
    references.sort_by_key(|r| doc.index_of(r.id));
    Ok(CadResult {
        parts,
        replaced,
        references,
        assembly,
        status: eval.status.clone(),
        sketches,
        sketches3d,
        body,
        parameters: eval.parameters.clone(),
        bindings: eval.bindings.clone(),
        version: hash,
        recomputed: eval.recomputed,
        threads: eval.threads.clone(),
        gears: eval.gears.clone(),
    })
}

fn status_impl(state: &AppState) -> CadStatus {
    CadStatus {
        available: cad_model::occt::available(),
        occt_version: cad_model::occt::occt_version(),
        has_document: !state.cad_tabs.lock().unwrap().is_empty(),
    }
}

#[tauri::command]
pub fn cad_status(state: tauri::State<'_, AppState>) -> CadStatus {
    status_impl(&state)
}

/// Empieza un diseño vacío (reemplaza el actual).
#[tauri::command]
pub async fn cad_new(app: AppHandle) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, new_impl).await
}

fn new_impl(state: &AppState) -> Result<CadResult, String> {
    state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(Document::new())));
    evaluate(state)
}

#[tauri::command]
pub fn cad_close(state: tauri::State<'_, AppState>) {
    state.set_cad_tabs(cad_model::Tabs::default());
}

#[tauri::command]
pub fn cad_get_document(state: tauri::State<'_, AppState>) -> Option<Document> {
    state.cad_doc()
}

/// Reemplaza el documento y recalcula.
#[tauri::command]
pub async fn cad_set_document(app: AppHandle, document: Document) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| set_document_impl(state, document)).await
}

fn set_document_impl(state: &AppState, document: Document) -> Result<CadResult, String> {
    if state.cad_in_assembly() {
        // De un ensamble solo se guardan su ensamble y sus planos (lo demás sale de los diseños)
        let mut tabs = state.cad_tabs.lock().unwrap();
        let active = tabs.active;
        tabs.set_flat_assembly(active, document.assembly.unwrap_or_default())?;
        tabs.set_assembly_drawing(active, document.drawing)?;
    } else {
        state.with_cad_doc(|d| *d = document)?;
    }
    *state.cad_preview.lock().unwrap() = None;
    evaluate(state)
}

/// Vista previa de una operación en edición: el visor muestra `document` sin
/// reemplazar el documento guardado. `None` vuelve al documento (cancelar).
#[tauri::command]
pub async fn cad_preview(app: AppHandle, document: Option<Document>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| preview_impl(state, document)).await
}

fn preview_impl(state: &AppState, document: Option<Document>) -> Result<CadResult, String> {
    *state.cad_preview.lock().unwrap() = document;
    evaluate(state)
}

// ─── Biblioteca maker ───────────────────────────────────────────────────────

/// Las piezas de la biblioteca (motores, perfiles, placas, imanes…) para el panel
#[tauri::command]
pub fn cad_library_catalog() -> Vec<cad_model::library::CatalogItem> {
    cad_model::library::catalog()
}

/// Nombre de la pestaña de diseño donde viven las piezas compradas de los ensambles
pub const PURCHASED_TAB: &str = "Piezas compradas";

/// Una pieza comprada lista para ponerla en un ensamble
#[derive(Serialize)]
pub struct PurchasedPart {
    /// Pestaña «Piezas compradas» y la pieza con el número de todas las pestañas
    pub studio: TabId,
    pub part: cad_model::PartId,
    pub name: String,
    pub color: String,
    pub tabs: TabsView,
}

/// Una pieza de la biblioteca para un ensamble: vive en la pestaña «Piezas
/// compradas» (se crea si no está; una igual se reusa) y el ensamble la usa
/// como cualquier pieza: uniones, lista de materiales, exportar.
#[tauri::command]
pub fn cad_library_purchased(state: tauri::State<'_, AppState>, part: cad_model::library::LibraryPart) -> Result<PurchasedPart, String> {
    library_purchased_impl(&state, part)
}

pub(crate) fn library_purchased_impl(state: &AppState, part: cad_model::library::LibraryPart) -> Result<PurchasedPart, String> {
    use cad_model::library::{LibraryPart, LibraryRole};
    let part = LibraryPart { role: LibraryRole::Part, depth: 0.0, clearance: 0.0, lift: 0.0, ..part };
    let catalog = cad_model::library::catalog();
    let item = catalog.iter().find(|i| i.id == part.item).ok_or_else(|| format!("No conozco la pieza «{}»", part.item))?;
    let name = cad_model::library::describe(&part);
    let shape = cad_model::PrimitiveShape::Library(part);
    let mut tabs = state.cad_tabs.lock().unwrap();
    let studio = match tabs.tabs.iter().find(|t| t.name == PURCHASED_TAB && t.kind.is_design()) {
        Some(t) => t.id,
        None => {
            // Sin cambiar la pestaña que se está viendo
            let active = tabs.active;
            let id = tabs.add_design(Some(PURCHASED_TAB.into()));
            tabs.active = active;
            id
        }
    };
    let doc = tabs.design_mut(studio).ok_or("No se pudo crear la pestaña de piezas compradas")?;
    let same = doc.features.iter().find(|f| matches!(&f.kind, FeatureKind::Primitive(p) if p.shape == shape && p.op == BodyOp::New)).map(|f| f.id);
    let feature = match same {
        Some(id) => id,
        None => {
            // Cada una a un costado de la anterior, para que no se pisen en su pestaña
            let k = doc.features.len() as f64;
            let id = doc.add(FeatureKind::Primitive(cad_model::Primitive {
                shape,
                origin: [k * 120.0, 0.0, 0.0],
                z: [0.0, 0.0, 1.0],
                x: [1.0, 0.0, 0.0],
                op: BodyOp::New,
                link: None,
                on: None,
            }));
            if let Some(f) = doc.get_mut(id) {
                f.name = name.clone();
            }
            let pid = cad_model::PartId { feature: id, index: 0 };
            doc.parts.push(cad_model::PartProps { part: pid, name: None, color: Some(item.color.to_string()), opacity: None, hidden: false, material: None, purchased: None });
            id
        }
    };
    let flat = cad_model::PartId { feature: cad_model::tab_feature(studio, feature), index: 0 };
    Ok(PurchasedPart { studio, part: flat, name, color: item.color.to_string(), tabs: tabs_view(&tabs) })
}

// ─── Pestañas ───────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct TabView {
    pub id: TabId,
    pub name: String,
    /// "design" o "assembly"
    pub kind: &'static str,
    /// Ensambles y diseños que usan piezas de esta pestaña
    pub used_by: Vec<TabId>,
}

/// Las pestañas en el orden de la barra y la activa (`None`: no hay ninguna)
#[derive(Serialize)]
pub struct TabsView {
    pub tabs: Vec<TabView>,
    pub active: Option<TabId>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum NewTab {
    Design,
    Assembly,
}

fn tabs_view(tabs: &Tabs) -> TabsView {
    TabsView {
        tabs: tabs
            .tabs
            .iter()
            .map(|t| TabView { id: t.id, name: t.name.clone(), kind: if t.kind.is_design() { "design" } else { "assembly" }, used_by: tabs.users(t.id) })
            .collect(),
        active: tabs.active_tab().map(|t| t.id),
    }
}

/// Cambia las pestañas con `f`. Si cambió la activa, el recálculo de la que
/// se deja se guarda aparte y vuelve el de la nueva (si lo había); el borrador
/// se descarta. Los recálculos de pestañas borradas se sueltan.
fn change_tabs(state: &AppState, f: impl FnOnce(&mut Tabs) -> Result<(), String>) -> Result<TabsView, String> {
    let (before, after, alive, view) = {
        let mut tabs = state.cad_tabs.lock().unwrap();
        let before = tabs.active_tab().map(|t| t.id);
        f(&mut tabs)?;
        let alive: Vec<TabId> = tabs.tabs.iter().map(|t| t.id).collect();
        (before, tabs.active_tab().map(|t| t.id), alive, tabs_view(&tabs))
    };
    let mut caches = state.cad_tab_caches.lock().unwrap();
    caches.retain(|id, _| alive.contains(id));
    if before != after {
        *state.cad_preview.lock().unwrap() = None;
        let mut cache = state.cad_cache.lock().unwrap();
        let left = cache.take();
        if let (Some(b), Some(c)) = (before, left)
            && alive.contains(&b)
        {
            caches.insert(b, c);
        }
        *cache = after.and_then(|a| caches.remove(&a));
    }
    Ok(view)
}

#[tauri::command]
pub fn cad_tabs(state: tauri::State<'_, AppState>) -> TabsView {
    tabs_view(&state.cad_tabs.lock().unwrap())
}

/// El documento de una pestaña de diseño cualquiera (sin activarla)
// Los comandos de pestañas van fuera del hilo de la ventana: cambiar la activa
// espera a que termine el recálculo en curso (toma `cad_cache`) y eso congelaba la ventana
#[tauri::command]
pub async fn cad_tab_document(app: AppHandle, id: TabId) -> Result<Option<Document>, String> {
    in_background(app, move |state| Ok(state.cad_tabs.lock().unwrap().design(id).cloned())).await
}

/// Las piezas de una pestaña de diseño con el nombre que tienen en ella (para traerlas a otra)
#[tauri::command]
pub async fn cad_tab_parts(app: AppHandle, id: TabId) -> Result<Vec<PartLabel>, String> {
    require_occt()?;
    in_background(app, move |state| tab_parts_impl(state, id)).await
}

fn tab_parts_impl(state: &AppState, id: TabId) -> Result<Vec<PartLabel>, String> {
    let doc = state.cad_tabs.lock().unwrap().design(id).cloned().ok_or("Esa pestaña ya no está o no es un diseño")?;
    let doc = prepared(state, Some(id), &doc).unwrap_or(doc);
    let eval = doc.evaluate_with(&mut state.cad_ops.lock().unwrap());
    let numbers = part_numbers(&doc, &eval);
    Ok(eval.parts.iter().map(|p| PartLabel { id: p.id, name: part_name(&doc, p.id, numbers.get(&p.id).copied().unwrap_or(0)) }).collect())
}

/// Pestaña nueva al final; queda activa.
#[tauri::command]
pub async fn cad_tab_add(app: AppHandle, kind: NewTab, name: Option<String>) -> Result<TabsView, String> {
    in_background(app, move |state| tab_add_impl(state, kind, name)).await
}

fn tab_add_impl(state: &AppState, kind: NewTab, name: Option<String>) -> Result<TabsView, String> {
    change_tabs(state, |t| {
        match kind {
            NewTab::Design => t.add_design(name),
            NewTab::Assembly => t.add_assembly(name),
        };
        Ok(())
    })
}

#[tauri::command]
pub async fn cad_tab_rename(app: AppHandle, id: TabId, name: String) -> Result<TabsView, String> {
    in_background(app, move |state| change_tabs(state, |t| t.rename(id, &name))).await
}

/// Copia al lado de la original; queda activa.
#[tauri::command]
pub async fn cad_tab_duplicate(app: AppHandle, id: TabId) -> Result<TabsView, String> {
    in_background(app, move |state| change_tabs(state, |t| t.duplicate(id).map(|_| ()))).await
}

#[tauri::command]
pub async fn cad_tab_delete(app: AppHandle, id: TabId) -> Result<TabsView, String> {
    in_background(app, move |state| change_tabs(state, |t| t.remove(id).map(|_| ()))).await
}

#[tauri::command]
pub async fn cad_tab_move(app: AppHandle, id: TabId, to: usize) -> Result<TabsView, String> {
    in_background(app, move |state| change_tabs(state, |t| t.move_to(id, to))).await
}

/// Una pestaña entera, con su contenido tal como se guarda (para mandarla a la sala)
#[tauri::command]
pub async fn cad_tab_raw(app: AppHandle, id: TabId) -> Result<Option<cad_model::Tab>, String> {
    in_background(app, move |state| Ok(state.cad_tabs.lock().unwrap().get(id).cloned())).await
}

/// Una pestaña de la barra de otra persona: id, nombre y si es diseño
#[derive(Deserialize)]
pub struct LayoutTab {
    pub id: TabId,
    pub name: String,
    pub design: bool,
}

#[derive(Serialize)]
pub struct TabsSynced {
    pub tabs: TabsView,
    /// Las que quedaron vacías porque no vino su contenido
    pub missing: Vec<TabId>,
}

/// Colaboración: deja la barra igual a la de otra persona de la sala (las
/// nuevas con el contenido de `full`). `replace`: pestañas que ya están pero
/// cuyo contenido cambió entero (lo que trajo un invitado de su copia del proyecto).
#[tauri::command]
pub async fn cad_tabs_sync(app: AppHandle, layout: Vec<LayoutTab>, full: Vec<cad_model::Tab>, replace: Option<Vec<cad_model::Tab>>) -> Result<TabsSynced, String> {
    in_background(app, move |state| tabs_sync_impl(state, layout, full, replace.unwrap_or_default())).await
}

fn tabs_sync_impl(state: &AppState, layout: Vec<LayoutTab>, full: Vec<cad_model::Tab>, replace: Vec<cad_model::Tab>) -> Result<TabsSynced, String> {
    let layout: Vec<(TabId, String, bool)> = layout.into_iter().map(|t| (t.id, t.name, t.design)).collect();
    let mut missing = Vec::new();
    let mut replaced = Vec::new();
    let tabs = change_tabs(state, |t| {
        missing = t.sync_layout(&layout, full);
        replaced = t.replace_contents(replace);
        Ok(())
    })?;
    forget_tab_caches(state, &replaced);
    Ok(TabsSynced { tabs, missing })
}

/// El recálculo guardado de esas pestañas ya no vale (cambió su contenido entero)
fn forget_tab_caches(state: &AppState, ids: &[TabId]) {
    if ids.is_empty() {
        return;
    }
    state.cad_tab_caches.lock().unwrap().retain(|id, _| !ids.contains(id));
    let active = state.cad_tabs.lock().unwrap().active;
    if ids.contains(&active) {
        *state.cad_cache.lock().unwrap() = None;
        *state.cad_preview.lock().unwrap() = None;
    }
}

#[derive(Serialize)]
pub struct TabsMerged {
    pub tabs: TabsView,
    /// Las que cambiaron de contenido
    pub replaced: Vec<TabId>,
    /// Ids nuevos de las agregadas, en el orden de `add`
    pub added: Vec<TabId>,
}

/// Junta otra copia del mismo proyecto: `replace` cambia el contenido de
/// pestañas que ya están y `add` agrega pestañas nuevas (con id nuevo)
#[tauri::command]
pub async fn cad_tabs_merge(app: AppHandle, replace: Vec<cad_model::Tab>, add: Vec<cad_model::Tab>) -> Result<TabsMerged, String> {
    in_background(app, move |state| tabs_merge_impl(state, replace, add)).await
}

fn tabs_merge_impl(state: &AppState, replace: Vec<cad_model::Tab>, add: Vec<cad_model::Tab>) -> Result<TabsMerged, String> {
    let mut replaced = Vec::new();
    let mut added = Vec::new();
    let tabs = change_tabs(state, |t| {
        (replaced, added) = t.merge_copies(replace, add);
        Ok(())
    })?;
    forget_tab_caches(state, &replaced);
    Ok(TabsMerged { tabs, replaced, added })
}

#[tauri::command]
pub async fn cad_tab_activate(app: AppHandle, id: TabId) -> Result<TabsView, String> {
    in_background(app, move |state| change_tabs(state, |t| t.activate(id))).await
}

/// Estado del recálculo actual (sin cambiar nada).
#[tauri::command]
pub async fn cad_evaluate(app: AppHandle) -> Result<CadResult, String> {
    in_background(app, evaluate).await
}

/// Calcula una fórmula con los parámetros dados (para validar mientras se escribe).
#[tauri::command]
pub fn cad_eval_expr(state: tauri::State<'_, AppState>, expr: String, parameters: Vec<cad_model::Parameter>) -> Result<f64, String> {
    eval_expr_impl(&state, &expr, parameters)
}

/// Con los parámetros del diseño y las variables del proyecto que no tapa
fn eval_expr_impl(state: &AppState, expr: &str, parameters: Vec<cad_model::Parameter>) -> Result<f64, String> {
    let mut doc = Document { parameters, ..Default::default() };
    state.cad_tabs.lock().unwrap().add_variables(&mut doc);
    doc.eval_expr(expr)
}

/// Las variables del proyecto (las ven todos los diseños) con su valor o su error.
#[derive(Serialize)]
pub struct VariablesView {
    pub variables: Vec<cad_model::Parameter>,
    pub values: Vec<cad_model::ResolvedValue>,
}

fn variables_view(state: &AppState) -> VariablesView {
    let variables = state.cad_tabs.lock().unwrap().variables.clone();
    let values = Document { parameters: variables.clone(), ..Default::default() }.parameter_values().1;
    VariablesView { variables, values }
}

#[tauri::command]
pub fn cad_variables(state: tauri::State<'_, AppState>) -> VariablesView {
    variables_view(&state)
}

/// Cambia las variables del proyecto y recalcula lo que se ve.
#[tauri::command]
pub async fn cad_set_variables(app: AppHandle, variables: Vec<cad_model::Parameter>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| set_variables_impl(state, variables)).await
}

fn set_variables_impl(state: &AppState, variables: Vec<cad_model::Parameter>) -> Result<CadResult, String> {
    state.cad_tabs.lock().unwrap().variables = variables;
    evaluate(state)
}

#[derive(Debug, Clone, Serialize)]
pub struct SolvedSketch {
    pub sketch: Sketch,
    pub report: SolveReport,
    pub regions: Vec<Region>,
}

/// Corre `f` fuera del hilo principal (los comandos síncronos de Tauri corren
/// en él y trabarían la ventana); un pánico vuelve como error
async fn off_main<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| format!("La tarea terminó inesperadamente: {e}"))?
}

/// Resuelve un sketch suelto mientras se dibuja o se arrastra un punto, sin
/// recalcular el árbol.
#[tauri::command]
pub async fn cad_solve_sketch(sketch: Sketch, drag: Option<(u32, [f64; 2])>) -> Result<SolvedSketch, String> {
    off_main(move || solve_sketch_impl(sketch, drag)).await
}

pub fn solve_sketch_impl(mut sketch: Sketch, drag: Option<(u32, [f64; 2])>) -> Result<SolvedSketch, String> {
    let report = match drag {
        Some((p, target)) => sketch.solve_drag(p, target),
        None => sketch.solve(),
    }
    .map_err(|e| e.to_string())?;
    let regions = cad_model::find_regions(&sketch).map_err(|e| e.to_string())?;
    Ok(SolvedSketch { sketch, report, regions })
}

/// Arrastre en curso en el sketch: el sketch del comienzo (una curva entera
/// se corre desde donde estaba) y el último que tiene la ventana (se manda
/// solo lo que cambió: con miles de entidades, mandar el sketch entero en
/// cada movimiento pesa más que resolverlo).
struct DragCache {
    token: u64,
    start: Sketch,
    last: Sketch,
}

static DRAG: Mutex<Option<DragCache>> = Mutex::new(None);

/// Qué se arrastra.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DragOp {
    /// Un punto hacia `target` (sigue desde el último estado).
    Point { point: u32, target: [f64; 2] },
    /// Una curva entera: sus puntos corridos `delta` desde el comienzo del
    /// arrastre, o un círculo con radio `radius`; después se resuelve todo.
    Entity { entity: u32, delta: [f64; 2], radius: Option<f64> },
}

/// Lo que cambió respecto de lo que tiene la ventana.
#[derive(Debug, Clone, Default, Serialize)]
pub struct DragDelta {
    /// (id, x, y) de los puntos que se movieron.
    pub points: Vec<(u32, f64, f64)>,
    /// (entidad, radio) de los círculos que cambiaron de radio.
    pub radii: Vec<(u32, f64)>,
    /// (índice, valor) de las cotas cuyo valor cambió (las de referencia miden).
    pub values: Vec<(usize, f64)>,
    pub report: Option<SolveReport>,
    /// Regiones, solo con sketches chicos (con grandes pesan: se piden al soltar).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub regions: Option<Vec<Region>>,
}

/// Hasta cuántas entidades el arrastre trae las regiones en cada paso
const DRAG_REGIONS_UP_TO: usize = 300;

fn drag_delta(before: &Sketch, after: &Sketch) -> DragDelta {
    let old: HashMap<u32, [f64; 2]> = before.points.iter().map(|p| (p.id, [p.x, p.y])).collect();
    let points = after.points.iter().filter(|p| old.get(&p.id).is_none_or(|q| q[0] != p.x || q[1] != p.y)).map(|p| (p.id, p.x, p.y)).collect();
    let radius = |g: &cad_model::Geometry| if let cad_model::Geometry::Circle { radius, .. } = g { Some(*radius) } else { None };
    let old_r: HashMap<u32, f64> = before.entities.iter().filter_map(|e| radius(&e.geometry).map(|r| (e.id, r))).collect();
    let radii = after.entities.iter().filter_map(|e| radius(&e.geometry).filter(|r| old_r.get(&e.id) != Some(r)).map(|r| (e.id, r))).collect();
    let values = after
        .constraints
        .iter()
        .enumerate()
        .filter_map(|(i, c)| c.value().filter(|v| before.constraints.get(i).and_then(|b| b.value()) != Some(*v)).map(|v| (i, v)))
        .collect();
    DragDelta { points, radii, values, report: None, regions: None }
}

/// Un paso de un arrastre. `sketch` va solo al empezar (con un `token`
/// nuevo); los pasos siguientes mandan el mismo `token` y lo arrastrado.
/// Devuelve lo que cambió; las regiones se piden al soltar (`cad_solve_sketch`).
#[tauri::command]
pub async fn cad_sketch_drag(token: u64, sketch: Option<Sketch>, op: DragOp) -> Result<DragDelta, String> {
    off_main(move || sketch_drag_impl(token, sketch, op)).await
}

pub fn sketch_drag_impl(token: u64, sketch: Option<Sketch>, op: DragOp) -> Result<DragDelta, String> {
    let mut guard = DRAG.lock().unwrap();
    if let Some(s) = sketch {
        *guard = Some(DragCache { token, start: s.clone(), last: s });
    }
    let cache = guard.as_mut().filter(|c| c.token == token).ok_or("El arrastre ya no está: volver a empezarlo")?;
    let mut next = match &op {
        DragOp::Point { .. } => cache.last.clone(),
        DragOp::Entity { .. } => cache.start.clone(),
    };
    let report = match op {
        DragOp::Point { point, target } => next.solve_drag(point, target),
        DragOp::Entity { entity, delta, radius } => {
            let g = next.entity(entity).map_err(|e| e.to_string())?.geometry.clone();
            if let (cad_model::Geometry::Circle { .. }, Some(r)) = (&g, radius) {
                if let Some(cad_model::Geometry::Circle { radius, .. }) = next.entities.iter_mut().find(|e| e.id == entity).map(|e| &mut e.geometry) {
                    *radius = r.max(1e-6);
                }
            } else {
                for id in g.point_ids() {
                    let p = next.point(id).map_err(|e| e.to_string())?;
                    next.set_point(id, [p[0] + delta[0], p[1] + delta[1]]).map_err(|e| e.to_string())?;
                }
            }
            // Cada paso sin el diagnóstico (como arrastrar un punto); al soltar se resuelve completo
            next.solve_quick()
        }
    }
    .map_err(|e| e.to_string())?;
    let mut delta = drag_delta(&cache.last, &next);
    delta.report = Some(report);
    if next.entities.len() <= DRAG_REGIONS_UP_TO {
        delta.regions = Some(cad_model::find_regions(&next).map_err(|e| e.to_string())?);
    }
    cache.last = next;
    Ok(delta)
}

/// Círculos, avisos y error de medidas de un engrane (para el diálogo).
#[tauri::command]
pub fn cad_gear_info(part: cad_model::GearPart) -> cad_model::gear_part::GearInfo {
    cad_model::gear_part::info(&part)
}

/// Dientes de un engrane para engranar con `source` con una relación o una distancia entre centros.
#[tauri::command]
pub fn cad_gear_design(source: cad_model::GearPart, kind: cad_model::gears::GearKind, ratio: Option<f64>, distance: Option<f64>) -> Result<u32, String> {
    cad_model::gear_part::design_teeth(&source, kind, ratio, distance)
}

/// Formas de diente (evolvente, cicloidal, correas y cadenas) con su paso y ancho por defecto.
#[tauri::command]
pub fn cad_tooth_forms() -> Vec<cad_model::belts::FormInfo> {
    cad_model::belts::forms()
}

/// Dientes de correa (o eslabones de cadena) para dos ruedas a una distancia entre centros, y los centros exactos.
#[tauri::command]
pub fn cad_drive_length(form: cad_model::gears::ToothForm, teeth_a: u32, teeth_b: u32, center: f64) -> Result<cad_model::belts::DriveLength, String> {
    if form.is_chain() {
        cad_model::belts::chain_length(form, teeth_a, teeth_b, center)
    } else {
        cad_model::belts::belt_length(form, teeth_a, teeth_b, center)
    }
}

/// Plan de un planetario: dientes del satélite y de la corona, ángulos y relaciones, con la condición de montaje.
#[tauri::command]
pub fn cad_planetary_plan(module: f64, sun_teeth: u32, planet_teeth: Option<u32>, ring_teeth: Option<u32>, planets: u32, pressure_angle: f64) -> Result<cad_model::gear_part::PlanetaryPlan, String> {
    cad_model::gear_part::planetary_plan(module, sun_teeth, planet_teeth, ring_teeth, planets, pressure_angle)
}

/// Materiales con sus límites de fatiga para la resistencia de los engranes.
#[tauri::command]
pub fn cad_gear_materials() -> Vec<cad_model::gear_strength::Material> {
    cad_model::gear_strength::MATERIALS.to_vec()
}

/// Resistencia del par `first` (con el par pedido) y `second` (el que engrana con él): flexión del pie y contacto.
#[tauri::command]
pub fn cad_gear_strength(first: cad_model::GearPart, second: cad_model::GearPart, input: cad_model::gear_strength::StrengthInput) -> Result<cad_model::gear_strength::StrengthResult, String> {
    cad_model::gear_strength::analyze(&first, &second, &input)
}

/// El perfil de un engrane como bloque del sketch (origen en su centro).
#[tauri::command]
pub fn cad_gear_block(part: cad_model::GearPart) -> Result<cad_model::sketch::SketchBlock, String> {
    cad_model::gear_part::sketch_block(&part)
}

/// Restricciones que le faltan al sketch (casi cumplidas o cotas de tamaño).
#[tauri::command]
pub async fn cad_sketch_suggest(sketch: Sketch) -> Result<Vec<cad_model::Suggestion>, String> {
    off_main(move || sketch.suggest().map_err(|e| e.to_string())).await
}

/// Lo que hay que agregar para definir el sketch entero (con las relaciones
/// casi cumplidas si `relations`).
#[tauri::command]
pub async fn cad_sketch_define(sketch: Sketch, relations: bool) -> Result<Vec<cad_model::SketchConstraint>, String> {
    off_main(move || sketch.auto_define(relations).map_err(|e| e.to_string())).await
}

/// Relaciones casi cumplidas del sketch, sin cotas (al importar un DXF).
#[tauri::command]
pub async fn cad_sketch_relations(sketch: Sketch) -> Result<Vec<cad_model::SketchConstraint>, String> {
    off_main(move || sketch.detect_relations().map_err(|e| e.to_string())).await
}

/// mm por unidad de la escena (1 si no hay escena: el CAD solo se ve en mm).
fn mm_per_unit(state: &AppState) -> f64 {
    state.scene.lock().unwrap().as_ref().map_or(1.0, |s| s.meters_per_unit * 1000.0)
}

/// Malla del sólido para el visor (Y arriba, unidades de la escena).
///
/// Binario little-endian, palabras de 4 bytes. Cabecera `u32 × 4`: vértices,
/// triángulos, aristas, puntos de aristas. Luego posiciones `f32 × 3V`,
/// normales `f32 × 3V`, índices `u32 × 3T`, cara de cada triángulo `u32 × T`,
/// fin de cada arista (en puntos, acumulado) `u32 × E`, puntos `f32 × 3P`.
#[tauri::command]
pub async fn cad_mesh(app: AppHandle) -> Result<Response, String> {
    in_background(app, |state| mesh_impl(state).map(Response::new)).await
}

/// Desviación del escaneo (el modelo cargado) respecto del sólido guardado:
/// f32 en binario; primero el resumen (triángulos, media, media absoluta, rms,
/// p95, máximo, fracción dentro de la tolerancia, tolerancia) y después un
/// valor por triángulo del escaneo (mm, + afuera del sólido).
#[tauri::command]
pub async fn cad_deviation(app: AppHandle, tolerance: f64) -> Result<Response, String> {
    in_background(app, move |state| deviation_impl(state, tolerance).map(Response::new)).await
}

fn deviation_impl(state: &AppState, tolerance: f64) -> Result<Vec<u8>, String> {
    require_occt()?;
    ensure_committed(state)?;
    let (positions, normals, triangles) = {
        let cache = state.cad_cache.lock().unwrap();
        let body = cache.as_ref().and_then(|c| c.eval.body.as_ref()).ok_or("El diseño todavía no tiene un sólido")?;
        let m = body.mass().map_err(|e| e.to_string())?;
        let size = (0..3).map(|k| m.bbox_max[k] - m.bbox_min[k]).fold(0.0, f64::max).max(1.0);
        let t = body.tessellate(size * 2e-4, 0.1).map_err(|e| e.to_string())?;
        (t.positions, t.normals, t.triangles)
    };
    with_scan(state, |scan| {
        let d = cad_scan::deviation(&scan.mesh, &positions, &normals, &triangles, tolerance);
        let s = &d.stats;
        let mut out: Vec<f32> = vec![d.per_face.len() as f32, s.mean as f32, s.mean_abs as f32, s.rms as f32, s.p95 as f32, s.max_abs as f32, s.within as f32, s.tolerance as f32];
        out.extend(d.per_face.iter().map(|v| *v as f32));
        Ok(out.iter().flat_map(|v| v.to_le_bytes()).collect())
    })
}

/// Instancias del ensamble en su lugar, con el ensamble y su solución.
fn assembly_shapes(state: &AppState) -> Result<(cad_model::Assembly, Vec<(u32, cad_model::Shape)>), String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.clone().ok_or("El diseño no tiene ensamble")?;
    ensure_committed(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let (asm, sol, _) = cad_model::assembly_refs::solve_with(ev, &asm);
    let shapes = cad_model::assembly::instance_shapes(ev, &asm, &sol);
    Ok((asm, shapes))
}

/// Malla del ensamble (como `cad_mesh`, con las instancias en orden: sus caras
/// van seguidas, ver `AssemblyMeshInfo`).
#[tauri::command]
pub async fn cad_assembly_mesh(app: AppHandle, explode: Option<f64>) -> Result<Response, String> {
    in_background(app, move |state| assembly_mesh_impl(state, explode.unwrap_or(0.0)).map(Response::new)).await
}

/// Vista explosionada: cada instancia se corre desde el centro del conjunto en la dirección de su
/// propio centro, `explode` veces la distancia que los separa (solo para mirar).
fn explode_shapes(shapes: Vec<(u32, cad_model::Shape)>, explode: f64) -> Result<Vec<(u32, cad_model::Shape)>, String> {
    if explode <= 0.0 || shapes.len() < 2 {
        return Ok(shapes);
    }
    let centers: Vec<[f64; 3]> = shapes
        .iter()
        .map(|(_, s)| s.bounds().map(|(lo, hi)| [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0]).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    let n = centers.len() as f64;
    let mid = [0, 1, 2].map(|k| centers.iter().map(|c| c[k]).sum::<f64>() / n);
    shapes
        .into_iter()
        .zip(centers)
        .map(|((id, s), c)| {
            let v = [0, 1, 2].map(|k| (c[k] - mid[k]) * explode);
            s.translate(v).map(|t| (id, t)).map_err(|e| e.to_string())
        })
        .collect()
}

/// Malla y rangos del ensamble armado, guardados por (huella del diseño,
/// ensamble, escala). La malla y los rangos se piden juntos y antes cada uno
/// resolvía y teselaba todo por su cuenta; el candado se tiene mientras se arma,
/// así el segundo pedido espera y usa lo del primero (PLAN_RENDIMIENTO R8).
type AssemblyMeshView = (Vec<u8>, Vec<[u32; 5]>);
static ASSEMBLY_VIEW: Mutex<Option<((u64, u64, u64), AssemblyMeshView)>> = Mutex::new(None);

fn assembly_view(state: &AppState) -> Result<AssemblyMeshView, String> {
    use std::hash::{Hash, Hasher};
    let mut saved = ASSEMBLY_VIEW.lock().unwrap();
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.as_ref().ok_or("El diseño no tiene ensamble")?;
    let design = refresh_cache_with(state, &doc, false)?.0.hash;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(asm).unwrap_or_default().hash(&mut h);
    let scale = 1.0 / mm_per_unit(state);
    let key = (design, h.finish(), scale.to_bits());
    if let Some((k, view)) = saved.as_ref()
        && *k == key
    {
        return Ok(view.clone());
    }
    let (_, shapes) = assembly_shapes(state)?;
    let view = (assembly_shapes_mesh(&shapes, scale)?, assembly_ranges(&shapes));
    *saved = Some((key, view.clone()));
    Ok(view)
}

/// Malla de la vista de estas instancias, todas juntas y en orden
fn assembly_shapes_mesh(shapes: &[(u32, cad_model::Shape)], scale: f64) -> Result<Vec<u8>, String> {
    if shapes.is_empty() {
        return Ok(vec![0; 16]);
    }
    let list: Vec<cad_model::Shape> = shapes.iter().map(|(_, s)| s.clone()).collect();
    let all = if list.len() == 1 { list[0].clone() } else { cad_model::Shape::compound(&list).map_err(|e| e.to_string())? };
    encode_view_mesh(&all, scale)
}

/// Por instancia: [id, primera cara, fin de caras, primera arista, fin de aristas)
fn assembly_ranges(shapes: &[(u32, cad_model::Shape)]) -> Vec<[u32; 5]> {
    let (mut face, mut edge) = (0u32, 0u32);
    shapes
        .iter()
        .map(|(id, s)| {
            let (f, e) = (s.face_count() as u32, s.edge_count() as u32);
            let r = [*id, face, face + f, edge, edge + e];
            face += f;
            edge += e;
            r
        })
        .collect()
}

fn assembly_mesh_impl(state: &AppState, explode: f64) -> Result<Vec<u8>, String> {
    // Armado: lo guardado. Explotado (e2e, conector): se arma aparte; el visor
    // explota en el front corriendo las piezas, sin volver a teselar
    if explode <= 0.0 {
        return assembly_view(state).map(|v| v.0);
    }
    let (_, shapes) = assembly_shapes(state)?;
    assembly_shapes_mesh(&explode_shapes(shapes, explode)?, 1.0 / mm_per_unit(state))
}

/// Piezas de cada instancia dentro de la malla del ensamble:
/// [id, desde, hasta) en caras y después [desde, hasta) en aristas.
#[tauri::command]
pub async fn cad_assembly_faces(app: AppHandle) -> Result<Vec<[u32; 5]>, String> {
    in_background(app, assembly_faces_impl).await
}

fn assembly_faces_impl(state: &AppState) -> Result<Vec<[u32; 5]>, String> {
    assembly_view(state).map(|v| v.1)
}

/// Conector sobre la cara `face` de la malla del ensamble, en coordenadas de
/// su pieza: centro y normal de una cara plana, o un punto del eje y el eje de
/// una cilíndrica o cónica. Queda ligado a la cara (la sigue si cambia la pieza).
#[tauri::command]
pub async fn cad_assembly_connector(app: AppHandle, face: usize) -> Result<cad_model::Connector, String> {
    in_background(app, move |state| assembly_connector_impl(state, AsmPoint { face: Some(face), ..Default::default() })).await
}

/// Dónde se eligió el punto de la unión en la malla del ensamble: una cara, una arista (su
/// centro si es redonda y `center`, si no su punto medio) o un vértice (en mm del mundo).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct AsmPoint {
    #[serde(default)]
    pub face: Option<usize>,
    #[serde(default)]
    pub edge: Option<usize>,
    #[serde(default)]
    pub vertex: Option<[f64; 3]>,
    #[serde(default)]
    pub center: bool,
}

/// Conector ligado sobre una cara, arista o vértice del ensamble (PLAN_ENSAMBLE EN2).
#[tauri::command]
pub async fn cad_assembly_connector_at(app: AppHandle, at: AsmPoint) -> Result<cad_model::Connector, String> {
    in_background(app, move |state| assembly_connector_impl(state, at)).await
}

fn assembly_connector_impl(state: &AppState, at: AsmPoint) -> Result<cad_model::Connector, String> {
    use cad_model::assembly_refs as refs;
    let ranges = assembly_faces_impl(state)?;
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let part_of = |id: u32| -> Result<&cad_model::Part, String> {
        let inst = asm.instances.iter().find(|i| i.id == id).ok_or("La instancia ya no existe")?;
        ev.parts.iter().find(|p| p.id == inst.part).ok_or_else(|| "La pieza ya no existe".to_string())
    };
    if let Some(face) = at.face {
        let [id, start, ..] = *ranges.iter().find(|r| (r[1] as usize..r[2] as usize).contains(&face)).ok_or("Esa cara no es de ninguna instancia")?;
        let part = part_of(id)?;
        let r = refs::part_face_ref(part, face - start as usize).ok_or("No se pudo leer esa cara")?;
        return refs::connector_at(part, id, cad_model::ConnectorRef::Face { face: r });
    }
    if let Some(edge) = at.edge {
        let [id, _, _, start, _] = *ranges.iter().find(|r| (r[3] as usize..r[4] as usize).contains(&edge)).ok_or("Esa arista no es de ninguna instancia")?;
        let part = part_of(id)?;
        let local = edge - start as usize;
        let r = refs::part_edge_ref(part, local).ok_or("No se pudo leer esa arista")?;
        let round = part.shape.edge_info(local).map_err(|e| e.to_string())?.circle.is_some();
        let kind = if at.center && round { cad_model::ConnectorRef::EdgeCenter { edge: r } } else { cad_model::ConnectorRef::EdgeMid { edge: r } };
        return refs::connector_at(part, id, kind);
    }
    if let Some(p) = at.vertex {
        // De qué instancia es: la que tiene un vértice más cerca de ese punto
        let (_, sol, _) = refs::solve_with(ev, &asm);
        let mut best: Option<(f64, u32, [f64; 3])> = None;
        for (id, pos, rot) in &sol.poses {
            let Ok(part) = part_of(*id) else { continue };
            let inst = asm.instances.iter().find(|i| i.id == *id).unwrap();
            if inst.suppressed {
                continue;
            }
            let local = cad_model::assembly::Pose::new(*pos, *rot).inverse().apply(p);
            let local = inst.mirror_point(local);
            for v in part.shape.vertices().unwrap_or_default() {
                let d = ((v[0] - local[0]).powi(2) + (v[1] - local[1]).powi(2) + (v[2] - local[2]).powi(2)).sqrt();
                if best.is_none_or(|b| d < b.0) {
                    best = Some((d, *id, v));
                }
            }
        }
        let (_, id, v) = best.ok_or("Ese punto no es de ninguna instancia")?;
        return refs::connector_at(part_of(id)?, id, cad_model::ConnectorRef::Vertex { point: v, normal: [0.0, 0.0, 1.0] });
    }
    Err("Elegir una cara, una arista o un vértice".into())
}

/// Caras y aristas de la malla del ensamble donde están los conectores de una unión (para
/// resaltarlas al pasar por ella en la lista, EN3).
#[derive(Serialize)]
pub struct MateFaces {
    pub faces: Vec<usize>,
    pub edges: Vec<usize>,
}

#[tauri::command]
pub async fn cad_assembly_mate_faces(app: AppHandle, mate: u32) -> Result<MateFaces, String> {
    in_background(app, move |state| assembly_mate_faces_impl(state, mate)).await
}

fn assembly_mate_faces_impl(state: &AppState, mate: u32) -> Result<MateFaces, String> {
    use cad_model::assembly_refs as refs;
    let ranges = assembly_faces_impl(state)?;
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    let m = asm.mates.iter().find(|m| m.id == mate).ok_or("La unión ya no existe")?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let mut out = MateFaces { faces: Vec::new(), edges: Vec::new() };
    for c in m.connectors() {
        let Some(r) = ranges.iter().find(|r| r[0] == c.instance) else { continue };
        let Some(part) = refs::instance_part(ev, &asm, c.instance) else { continue };
        match &c.at {
            Some(cad_model::ConnectorRef::Face { face }) => {
                if let Ok(f) = refs::resolve_face(part, face) {
                    out.faces.push(r[1] as usize + f);
                }
            }
            Some(cad_model::ConnectorRef::EdgeCenter { edge } | cad_model::ConnectorRef::EdgeMid { edge }) => {
                if let Ok(e) = refs::resolve_edge(part, edge) {
                    out.edges.push(r[3] as usize + e);
                }
            }
            // Sin referencia (uniones de antes) o un vértice: la cara más cercana al origen
            _ => {
                if let Some((f, _)) = part.shape.closest_face(c.origin, Some(c.z), 0.5).or_else(|| part.shape.closest_face(c.origin, None, -1.0)) {
                    out.faces.push(r[1] as usize + f);
                }
            }
        }
    }
    Ok(out)
}

/// Arrastre general de una pieza con el solver (EN6): las poses que quedan con la pieza
/// agarrada de `grab` llevada hacia `target` (mm del mundo), cumpliendo sus uniones.
#[tauri::command]
pub async fn cad_assembly_drag(app: AppHandle, instance: u32, grab: [f64; 3], target: [f64; 3]) -> Result<Vec<(u32, [f64; 3], [f64; 3])>, String> {
    in_background(app, move |state| assembly_drag_impl(state, instance, grab, target)).await
}

fn assembly_drag_impl(state: &AppState, instance: u32, grab: [f64; 3], target: [f64; 3]) -> Result<Vec<(u32, [f64; 3], [f64; 3])>, String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    let cache = state.cad_cache.lock().unwrap();
    let ready = match cache.as_ref() {
        Some(c) => cad_model::assembly_refs::prepared(&c.eval, &asm).0,
        None => asm,
    };
    Ok(cad_model::assembly::drag(&ready, instance, grab, target).poses)
}

/// Corrimientos de los otros agujeros iguales al que sostiene a la instancia (EN8).
#[derive(Serialize)]
pub struct HolePattern {
    pub reference: u32,
    pub offsets: Vec<[f64; 3]>,
}

#[tauri::command]
pub async fn cad_assembly_hole_pattern(app: AppHandle, instance: u32) -> Result<HolePattern, String> {
    in_background(app, move |state| assembly_hole_pattern_impl(state, instance)).await
}

fn assembly_hole_pattern_impl(state: &AppState, instance: u32) -> Result<HolePattern, String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let (reference, offsets) = cad_model::assembly_refs::hole_offsets(ev, &asm, instance)?;
    Ok(HolePattern { reference, offsets })
}

/// Tornillos puestos solos (EN9): lo que hay que agregar al ensamble.
#[derive(Serialize)]
pub struct Fastened {
    pub instances: Vec<cad_model::Instance>,
    pub mates: Vec<cad_model::Mate>,
    pub next_id: u32,
    pub tabs: TabsView,
    pub notes: Vec<String>,
}

/// Largos normales de tornillos métricos (mm)
const BOLT_LENGTHS: [f64; 24] = [4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0];

/// En cada agujero elegido (caras cilíndricas de la malla del ensamble) un tornillo de la
/// medida y el largo justos, con arandela y tuerca si se piden, ya unidos al agujero. La
/// cabeza va del lado más cerca de `eye` (la cámara, en mm).
#[tauri::command]
pub async fn cad_assembly_fasten(app: AppHandle, faces: Vec<usize>, nut: bool, washer: bool, eye: Option<[f64; 3]>) -> Result<Fastened, String> {
    in_background(app, move |state| assembly_fasten_impl(state, faces, nut, washer, eye)).await
}

fn assembly_fasten_impl(state: &AppState, faces: Vec<usize>, nut: bool, washer: bool, eye: Option<[f64; 3]>) -> Result<Fastened, String> {
    use cad_model::assembly_refs as refs;
    use cad_model::geom::{add, dot, normalize, scale, sub};
    let ranges = assembly_faces_impl(state)?;
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.clone().ok_or("El diseño no tiene ensamble")?;
    // Lo que hace falta de cada agujero: instancia, referencia de la cara, eje y largo
    struct Hole {
        instance: u32,
        face: cad_model::FaceRef,
        base_z: [f64; 3],
        outward: [f64; 3],
        /// Del origen del conector de la cara a la boca (hacia afuera) y a la salida (hacia adentro)
        up: f64,
        down: f64,
        depth: f64,
        diameter: f64,
        at: [f64; 3],
    }
    let mut holes = Vec::new();
    let mut notes = Vec::new();
    {
        let cache = state.cad_cache.lock().unwrap();
        let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
        let (_, sol, _) = refs::solve_with(ev, &asm);
        for face in faces {
            let Some(&[id, start, ..]) = ranges.iter().find(|r| (r[1] as usize..r[2] as usize).contains(&face)) else { continue };
            let Some(part) = refs::instance_part(ev, &asm, id) else { continue };
            let local = face - start as usize;
            let info = part.shape.face_info(local).map_err(|e| e.to_string())?;
            if info.surface != cad_model::occt::SurfaceKind::Cylinder {
                notes.push("una cara elegida no es un agujero (cilíndrica): se saltó".into());
                continue;
            }
            let (origin, z, _, radius) = refs::face_frame(part, local)?;
            // Largo del agujero: lo que ocupa la cara a lo largo del eje
            let (lo, hi) = match part.shape.face_shape(local) {
                Ok(f) => f.bounds().unwrap_or(([0.0; 3], [0.0; 3])),
                Err(_) => ([0.0; 3], [0.0; 3]),
            };
            let corners: Vec<[f64; 3]> = (0..8).map(|k| [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }]).collect();
            let ts: Vec<f64> = corners.iter().map(|c| dot(sub(*c, origin), z)).collect();
            let (t0, t1) = (ts.iter().cloned().fold(f64::MAX, f64::min), ts.iter().cloned().fold(f64::MIN, f64::max));
            let half = ((t1 - t0) / 2.0).max(0.1);
            let center = add(origin, scale(z, (t0 + t1) / 2.0));
            // La boca del lado de la cámara
            let pose = sol.poses.iter().find(|p| p.0 == id).map(|p| cad_model::assembly::Pose::new(p.1, p.2)).unwrap_or(cad_model::assembly::Pose::IDENTITY);
            let world_z = pose.turn(z);
            let world_c = pose.apply(center);
            let outward = match eye {
                Some(e) if dot(sub(e, world_c), world_z) < 0.0 => scale(z, -1.0),
                _ => z,
            };
            let fref = refs::part_face_ref(part, local).ok_or("No se pudo leer el agujero")?;
            let outward = normalize(outward);
            // El centro de la cara puede no estar en el medio del agujero
            let shift = dot(sub(center, origin), outward);
            holes.push(Hole { instance: id, face: fref, base_z: z, outward, up: half + shift, down: half - shift, depth: 2.0 * half, diameter: 2.0 * radius, at: pose.apply(add(center, scale(outward, half))) });
        }
    }
    if holes.is_empty() {
        return Err("Elegir uno o más agujeros (sus caras cilíndricas)".into());
    }
    let mut next = asm.next_id.max(asm.instances.iter().map(|i| i.id + 1).max().unwrap_or(1)).max(asm.mates.iter().map(|m| m.id + 1).max().unwrap_or(1));
    let mut instances = Vec::new();
    let mut mates = Vec::new();
    let mut tabs = state.cad_tabs.lock().unwrap();
    for h in &holes {
        let size = cad_model::standard::size_for_hole(h.diameter);
        let grip = h.depth + if washer { size.washer_h * if nut { 2.0 } else { 1.0 } } else { 0.0 };
        let need = if nut { grip + size.nut_m + 2.0 * size.pitch } else { grip };
        let length = if nut {
            BOLT_LENGTHS.iter().copied().find(|l| *l >= need - 1e-6).unwrap_or(need.ceil())
        } else {
            BOLT_LENGTHS.iter().copied().rev().find(|l| *l <= need + 1e-6).unwrap_or(BOLT_LENGTHS[0])
        };
        let mut add_part = |shape: cad_model::PrimitiveShape, name: String, color: &str| -> Result<cad_model::PartId, String> {
            let (_, part) = add_purchased_shape(&mut tabs, shape, &name, color)?;
            Ok(part)
        };
        // Conector del agujero: su eje, en la boca (o en la salida), mirando hacia afuera (o adentro)
        let hole_conn = |shift: f64, out: bool| {
            let sign = dot(h.outward, h.base_z).signum();
            let along = if out { h.up + shift } else { -(h.down + shift) };
            cad_model::Connector {
                instance: h.instance,
                at: Some(cad_model::ConnectorRef::Face { face: h.face.clone() }),
                offset: along * sign,
                reverse: (sign < 0.0) == out,
                ..Default::default()
            }
        };
        let base = |instance: u32| cad_model::Connector { instance, origin: [0.0; 3], z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0], ..Default::default() };
        let mut place = |part: cad_model::PartId, name: String, conn: cad_model::Connector, instances: &mut Vec<cad_model::Instance>, mates: &mut Vec<cad_model::Mate>| {
            let id = next;
            next += 1;
            instances.push(cad_model::Instance { id, studio: cad_model::split_tab_feature(part.feature).0, part, name: name.clone(), position: h.at, ..Default::default() });
            let mid = next;
            next += 1;
            mates.push(cad_model::Mate { id: mid, name: format!("{name} en su agujero"), kind: cad_model::MateKind::Revolute, a: conn, b: base(id), ..Default::default() });
        };
        let wh = if washer { size.washer_h } else { 0.0 };
        let bolt_name = format!("Tornillo Allen {}×{}", size.name, length);
        let bolt = add_part(cad_model::PrimitiveShape::Bolt { size: size.name.into(), length, head: cad_model::BoltHead::Socket, modeled: false }, bolt_name.clone(), "#8a8f98")?;
        place(bolt, bolt_name, hole_conn(wh, true), &mut instances, &mut mates);
        if washer {
            let name = format!("Arandela {}", size.name);
            let w = add_part(cad_model::PrimitiveShape::Washer { size: size.name.into() }, name.clone(), "#b8bcc4")?;
            place(w, name.clone(), hole_conn(0.0, true), &mut instances, &mut mates);
            if nut {
                place(w, name, hole_conn(0.0, false), &mut instances, &mut mates);
            }
        }
        if nut {
            let name = format!("Tuerca {}", size.name);
            let n = add_part(cad_model::PrimitiveShape::Nut { size: size.name.into(), modeled: false }, name.clone(), "#9aa0a8")?;
            place(n, name, hole_conn(wh, false), &mut instances, &mut mates);
        }
        if !nut && h.depth > length + 1e-6 {
            notes.push(format!("{} de {length} mm en un agujero de {:.1} mm: queda corto para pasar (roscado en la pieza)", size.name, h.depth));
        }
    }
    // Nombres repetidos: con su número
    for k in 0..instances.len() {
        let n = instances[..k].iter().chain(asm.instances.iter()).filter(|i| i.name == instances[k].name || i.name.starts_with(&format!("{} (", instances[k].name))).count();
        if n > 0 {
            instances[k].name = format!("{} ({})", instances[k].name, n + 1);
        }
    }
    Ok(Fastened { instances, mates, next_id: next, tabs: tabs_view(&tabs), notes })
}

/// Una forma estándar en la pestaña «Piezas compradas» (una igual se reusa): su pestaña y la
/// pieza con el número de todas las pestañas.
fn add_purchased_shape(tabs: &mut Tabs, shape: cad_model::PrimitiveShape, name: &str, color: &str) -> Result<(TabId, cad_model::PartId), String> {
    let studio = match tabs.tabs.iter().find(|t| t.name == PURCHASED_TAB && t.kind.is_design()) {
        Some(t) => t.id,
        None => {
            let active = tabs.active;
            let id = tabs.add_design(Some(PURCHASED_TAB.into()));
            tabs.active = active;
            id
        }
    };
    let doc = tabs.design_mut(studio).ok_or("No se pudo crear la pestaña de piezas compradas")?;
    let same = doc.features.iter().find(|f| matches!(&f.kind, FeatureKind::Primitive(p) if p.shape == shape && p.op == BodyOp::New)).map(|f| f.id);
    let feature = match same {
        Some(id) => id,
        None => {
            let k = doc.features.len() as f64;
            let id = doc.add(FeatureKind::Primitive(cad_model::Primitive { shape, origin: [k * 120.0, 0.0, 0.0], z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0], op: BodyOp::New, link: None, on: None }));
            if let Some(f) = doc.get_mut(id) {
                f.name = name.to_string();
            }
            let pid = cad_model::PartId { feature: id, index: 0 };
            doc.parts.push(cad_model::PartProps { part: pid, name: None, color: Some(color.to_string()), opacity: None, hidden: false, material: None, purchased: Some(true) });
            id
        }
    };
    Ok((studio, cad_model::PartId { feature: cad_model::tab_feature(studio, feature), index: 0 }))
}

/// Lo que dejó «Editar en contexto» (EN14): la pestaña del diseño de la pieza y cuántas piezas
/// de contexto se agregaron o se pusieron al día.
#[derive(Serialize)]
pub struct InContext {
    pub tab: TabId,
    pub added: usize,
    pub updated: usize,
}

/// Lleva al diseño de la instancia las otras piezas del ensamble como piezas de contexto
/// (derivadas, en su lugar visto desde esa pieza y solo de referencia): así se diseña la tapa
/// tomando las medidas de la caja, y la tapa sigue a la caja si la caja cambia. Volver a
/// llamarlo pone al día dónde están (si se movieron en el ensamble).
#[tauri::command]
pub async fn cad_assembly_in_context(app: AppHandle, instance: u32) -> Result<InContext, String> {
    in_background(app, move |state| assembly_in_context_impl(state, instance)).await
}

fn assembly_in_context_impl(state: &AppState, instance: u32) -> Result<InContext, String> {
    use cad_model::{ContextRef, Derived, VARIANT_BASE};
    if !state.cad_in_assembly() {
        return Err("Editar en contexto se hace desde una pestaña de ensamble".into());
    }
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    let (asm, sol) = {
        let cache = state.cad_cache.lock().unwrap();
        let ev = &cache.as_ref().ok_or("El ensamble todavía no tiene piezas")?.eval;
        let (a, sol, _) = cad_model::assembly_refs::solve_with(ev, &asm);
        (a, sol)
    };
    let pose = |id: u32| sol.poses.iter().find(|p| p.0 == id).map(|p| cad_model::assembly::Pose::new(p.1, p.2));
    // Pestaña de diseño de una instancia (una variante es la de su diseño) y su pieza en ella
    let origin = |i: &cad_model::Instance| {
        let (tab, local) = cad_model::split_tab_feature(i.part.feature);
        let tab = if tab >= VARIANT_BASE { i.studio } else { tab };
        (tab, cad_model::PartId { feature: local, index: i.part.index })
    };
    let x = asm.instances.iter().find(|i| i.id == instance).ok_or("La instancia ya no existe")?;
    let (xtab, _) = origin(x);
    let px = pose(instance).ok_or("La instancia no está en el ensamble")?;
    let mut tabs = state.cad_tabs.lock().unwrap();
    let asm_tab = tabs.active;
    if !tabs.get(xtab).is_some_and(|t| t.kind.is_design()) {
        return Err("Solo se edita en contexto una pieza de un diseño (no un subensamble)".into());
    }
    let mut wanted = Vec::new();
    for y in asm.instances.iter().filter(|i| i.id != instance && !i.suppressed && !i.carrier && i.id < cad_model::assembly::INLINE_BASE && i.mirror.is_none()) {
        let (ytab, part) = origin(y);
        if ytab == xtab || !tabs.get(ytab).is_some_and(|t| t.kind.is_design()) {
            continue;
        }
        let Some(py) = pose(y.id) else { continue };
        let rel = px.inverse().compose(&py);
        let placement: [[f64; 4]; 3] = [0, 1, 2].map(|r| [rel.r[r][0], rel.r[r][1], rel.r[r][2], rel.t[r]]);
        wanted.push((y.id, y.name.clone(), ytab, part, y.configuration.clone(), placement));
    }
    let design = tabs.design_mut(xtab).ok_or("Esa pestaña ya no está")?;
    let (mut added, mut updated) = (0, 0);
    // Las de instancias que ya no están en el ensamble se van
    design.features.retain(|f| match &f.kind {
        FeatureKind::Derived(d) => d.context.is_none_or(|c| c.assembly != asm_tab || wanted.iter().any(|w| w.0 == c.instance)),
        _ => true,
    });
    for (id, name, ytab, part, configuration, placement) in wanted {
        let found = design.features.iter_mut().find(|f| matches!(&f.kind, FeatureKind::Derived(d) if d.context == Some(ContextRef { assembly: asm_tab, instance: id })));
        match found {
            Some(f) => {
                if let FeatureKind::Derived(d) = &mut f.kind {
                    d.studio = ytab;
                    d.parts = vec![part];
                    d.configuration = configuration;
                    d.placement = Some(placement);
                }
                f.name = format!("Contexto: {name}");
                updated += 1;
            }
            None => {
                let fid = design.add(FeatureKind::Derived(Derived {
                    studio: ytab,
                    parts: vec![part],
                    configuration,
                    op: BodyOp::New,
                    placement: Some(placement),
                    context: Some(ContextRef { assembly: asm_tab, instance: id }),
                    source: Default::default(),
                }));
                if let Some(f) = design.get_mut(fid) {
                    f.name = format!("Contexto: {name}");
                }
                added += 1;
            }
        }
    }
    Ok(InContext { tab: xtab, added, updated })
}

/// Pares de instancias que se pisan y cuánto volumen comparten (mm³).
#[tauri::command]
pub async fn cad_assembly_interference(app: AppHandle) -> Result<Vec<(u32, u32, f64)>, String> {
    in_background(app, assembly_interference_impl).await
}

fn assembly_interference_impl(state: &AppState) -> Result<Vec<(u32, u32, f64)>, String> {
    let (asm, shapes) = assembly_shapes(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    Ok(cad_model::assembly::interferences_for(ev, &asm, &shapes))
}

/// Pares de instancias que quedan más cerca que la holgura de la impresora (mm). Sin `min_gap`
/// toma el ajuste normal de la impresora del diseño.
#[tauri::command]
pub async fn cad_assembly_clearance(app: AppHandle, min_gap: Option<f64>) -> Result<Vec<(u32, u32, f64)>, String> {
    in_background(app, move |state| assembly_clearance_impl(state, min_gap)).await
}

fn assembly_clearance_impl(state: &AppState, min_gap: Option<f64>) -> Result<Vec<(u32, u32, f64)>, String> {
    let gap = match min_gap {
        Some(g) => g,
        None => {
            let doc = state.cad_doc();
            let fab = doc.as_ref().and_then(|d| d.fabrication.as_ref()).ok_or("Elige una impresora en Fabricar o en Diseñar para saber qué holgura pedir")?;
            fab.tolerances().fit_clearance(fab.fit)
        }
    };
    let (asm, shapes) = assembly_shapes(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    Ok(cad_model::assembly::tight_gaps(ev, &asm, &shapes, gap))
}

/// Choques entre las piezas de un diseño (sin ensamble): cuáles se pisan (mm³) y, con `min_gap`
/// (o la holgura de la impresora del diseño), cuáles quedan más cerca. Los engranes enlazados se
/// saltan en la holgura, como en el ensamble. Lo usa `asm_check` del conector sobre un diseño.
#[derive(Serialize)]
pub struct PartClashes {
    pub collisions: Vec<(cad_model::PartId, cad_model::PartId, f64)>,
    pub close: Vec<(cad_model::PartId, cad_model::PartId, f64)>,
    /// La holgura usada; sin ella no se revisó
    pub gap: Option<f64>,
}

fn part_interference_impl(state: &AppState, min_gap: Option<f64>) -> Result<PartClashes, String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let gap = min_gap.or_else(|| doc.fabrication.as_ref().map(|f| f.tolerances().fit_clearance(f.fit)));
    ensure_committed(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let solids: Vec<&cad_model::Part> = ev.parts.iter().filter(|p| !p.is_surface()).collect();
    let shapes: Vec<(u32, cad_model::Shape)> = solids.iter().enumerate().map(|(i, p)| (i as u32, p.shape.clone())).collect();
    let id = |i: u32| solids[i as usize].id;
    let collisions = cad_model::assembly::interferences(&shapes).into_iter().map(|(a, b, v)| (id(a), id(b), v)).collect();
    let mut close = Vec::new();
    if let Some(gap) = gap {
        // Engranes enlazados: ahí el juego lo da el backlash
        let linked = |a: cad_model::FeatureId, b: cad_model::FeatureId| {
            let l = |x, y| ev.gears.iter().any(|g| g.feature == x && g.part.link.is_some_and(|l| l.feature == y));
            l(a, b) || l(b, a)
        };
        let boxes: Vec<_> = shapes.iter().map(|(_, s)| s.mass().ok().map(|m| (m.bbox_min, m.bbox_max))).collect();
        for i in 0..shapes.len() {
            for j in i + 1..shapes.len() {
                let (Some((a0, a1)), Some((b0, b1))) = (boxes[i], boxes[j]) else { continue };
                if (0..3).any(|k| a0[k] > b1[k] + gap || b0[k] > a1[k] + gap) || linked(solids[i].id.feature, solids[j].id.feature) {
                    continue;
                }
                let overlap = shapes[i].1.intersect(&shapes[j].1).ok().and_then(|c| c.mass().ok()).is_some_and(|m| m.volume > 1e-9);
                if overlap {
                    continue;
                }
                if let Some((d, _, _)) = shapes[i].1.min_distance(&shapes[j].1)
                    && d < gap
                {
                    close.push((solids[i].id, solids[j].id, d));
                }
            }
        }
    }
    Ok(PartClashes { collisions, close, gap })
}

/// Acoplamientos que piden los engranes enlazados que están en el ensamble.
#[tauri::command]
pub async fn cad_assembly_suggest(app: AppHandle) -> Result<Vec<cad_model::Relation>, String> {
    in_background(app, assembly_suggest_impl).await
}

fn assembly_suggest_impl(state: &AppState) -> Result<Vec<cad_model::Relation>, String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    ensure_committed(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let (asm, sol, _) = cad_model::assembly_refs::solve_with(ev, &asm);
    Ok(cad_model::assembly::suggest_gear_relations(ev, &asm, &sol))
}

/// Avisos de los engranes enlazados del ensamble (ejes no paralelos, helicoidales cruzados).
#[tauri::command]
pub async fn cad_assembly_gear_warnings(app: AppHandle) -> Result<Vec<String>, String> {
    in_background(app, assembly_gear_warnings_impl).await
}

fn assembly_gear_warnings_impl(state: &AppState) -> Result<Vec<String>, String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.ok_or("El diseño no tiene ensamble")?;
    ensure_committed(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let (asm, sol, _) = cad_model::assembly_refs::solve_with(ev, &asm);
    Ok(cad_model::assembly::gear_axis_warnings(ev, &asm, &sol))
}

/// La última malla de la vista con la huella y la escala con que se armó: la
/// vista la vuelve a pedir sin que el diseño haya cambiado (volver del
/// borrador, cambiar de pestaña) y teselar con OCCT se pagaba cada vez
/// (PLAN_RENDIMIENTO R2).
static VIEW_MESH: Mutex<Option<(u64, u64, Vec<u8>)>> = Mutex::new(None);

fn mesh_impl(state: &AppState) -> Result<Vec<u8>, String> {
    ensure_evaluated(state)?;
    let scale = 1.0 / mm_per_unit(state);
    let cache = state.cad_cache.lock().unwrap();
    let Some(c) = cache.as_ref() else { return Ok(vec![0; 16]) };
    let key = (c.doc_hash, scale.to_bits());
    if let Some((h, s, bytes)) = VIEW_MESH.lock().unwrap().as_ref()
        && (*h, *s) == key
    {
        return Ok(bytes.clone());
    }
    let eval = &c.eval;
    let bytes = match eval.body.as_ref() {
        // Por pieza (las que no cambiaron salen de lo ya teselado)
        Some(_) if !eval.parts.is_empty() => encode_tessellation(&parts_tessellation(eval)?, scale),
        Some(body) => encode_view_mesh(body, scale)?,
        None => return Ok(vec![0; 16]),
    };
    *VIEW_MESH.lock().unwrap() = Some((key.0, key.1, bytes.clone()));
    Ok(bytes)
}

/// Los triángulos de una pieza de malla como teselado, con normales suaves por
/// vértice (la suma de las de sus triángulos) y sin aristas.
fn mesh_tessellation(m: &cad_model::mesh_bool::MeshData) -> cad_model::occt::Tessellation {
    let (v, t) = (&m.0, &m.1);
    let mut normals = vec![[0.0; 3]; v.len()];
    for tri in t {
        let [a, b, c] = tri.map(|i| v[i as usize]);
        let n = cad_model::geom::cross(cad_model::geom::sub(b, a), cad_model::geom::sub(c, a));
        for &i in tri {
            let s = &mut normals[i as usize];
            *s = [s[0] + n[0], s[1] + n[1], s[2] + n[2]];
        }
    }
    cad_model::occt::Tessellation {
        positions: v.clone(),
        normals: normals.into_iter().map(cad_model::geom::normalize).collect(),
        triangles: t.clone(),
        triangle_face: (0..t.len() as u32).collect(),
        edges: Vec::new(),
    }
}

/// Teselado del cuerpo pieza por pieza: las piezas de malla con sus propios
/// triángulos (su forma OCCT tiene una cara por triángulo, en el mismo orden;
/// teselarla tardaba 14 s con 163 000 caras), las demás con OCCT. Mismos
/// números de cara y arista que el cuerpo entero (las piezas van en orden).
fn parts_tessellation(eval: &cad_model::Evaluation) -> Result<cad_model::occt::Tessellation, String> {
    use rayon::prelude::*;
    // Cada pieza: su malla propia (si la tiene y calza cara por cara) o el teselado de OCCT
    let one = |shape: &cad_model::Shape, mesh: Option<&cad_model::mesh_bool::MeshData>| -> Result<(cad_model::occt::Tessellation, bool), String> {
        let faces = shape.face_count();
        match mesh.filter(|m| m.1.len() == faces && cad_model::mesh_bool::components(m) == 1) {
            Some(m) => Ok((mesh_tessellation(m), true)),
            None => {
                let mut t = shape.tessellate(view_deflection(shape), VIEW_ANGLE).map_err(|e| e.to_string())?;
                hide_facet_edges(shape, &mut t);
                Ok((t, false))
            }
        }
    };
    // Las piezas que no cambiaron (la misma forma) salen de lo ya teselado:
    // cambiar una pieza no vuelve a teselar todas
    let mut saved = PART_MESHES.lock().unwrap();
    let mut done: Vec<Option<(cad_model::occt::Tessellation, bool)>> = eval
        .parts
        .iter()
        .map(|p| if p.mesh.is_some() { None } else { saved.iter().find(|(s, _)| s.is_same(&p.shape)).map(|(_, t)| (t.clone(), false)) })
        .collect();
    let missing: Vec<usize> = (0..eval.parts.len()).filter(|&i| done[i].is_none()).collect();
    // Con OCCT 8 en paralelo, cada pieza con su copia (teselar escribe en la
    // forma y dos piezas pueden compartir caras, p. ej. las de un patrón)
    let fresh: Vec<(cad_model::occt::Tessellation, bool)> = if missing.len() > 1 && occt_parallel() {
        let jobs = missing
            .iter()
            .map(|&i| {
                let p = &eval.parts[i];
                Ok((if p.mesh.is_some() { p.shape.clone() } else { p.shape.deep_copy()? }, p.mesh.clone()))
            })
            .collect::<Result<Vec<_>, cad_model::occt::Error>>()
            .map_err(|e| e.to_string())?;
        jobs.into_par_iter().map(|(shape, mesh)| one(&shape, mesh.as_ref())).collect::<Result<_, _>>()?
    } else {
        missing.iter().map(|&i| one(&eval.parts[i].shape, eval.parts[i].mesh.as_ref())).collect::<Result<_, _>>()?
    };
    for (&i, t) in missing.iter().zip(fresh) {
        if !t.1 {
            saved.retain(|(s, _)| !s.is_same(&eval.parts[i].shape));
            saved.push((eval.parts[i].shape.clone(), t.0.clone()));
        }
        done[i] = Some(t);
    }
    // Lo de este cuerpo y lo más nuevo de antes (la vista previa y el documento se alternan)
    let keep = (2 * eval.parts.len()).max(PART_MESHES_MIN);
    if saved.len() > keep {
        let extra = saved.len() - keep;
        saved.drain(..extra);
    }
    drop(saved);
    // Unidas en orden: mismos números de cara y arista que el cuerpo entero
    let mut out = cad_model::occt::Tessellation::default();
    let mut face_offset = 0u32;
    for (p, (t, own)) in eval.parts.iter().zip(done.into_iter().map(|d| d.expect("teselado de cada pieza"))) {
        let base = out.positions.len() as u32;
        out.positions.extend(t.positions);
        out.normals.extend(t.normals);
        out.triangles.extend(t.triangles.iter().map(|tri| tri.map(|i| i + base)));
        out.triangle_face.extend(t.triangle_face.iter().map(|f| f + face_offset));
        if own {
            // Sus aristas son las de los triángulos: no se dibujan
            out.edges.extend(std::iter::repeat_n(Vec::new(), p.shape.edge_count()));
        } else {
            out.edges.extend(t.edges);
        }
        face_offset += p.shape.face_count() as u32;
    }
    Ok(out)
}

/// Teselados de las últimas piezas por su forma (ver [`parts_tessellation`])
static PART_MESHES: Mutex<Vec<(cad_model::Shape, cad_model::occt::Tessellation)>> = Mutex::new(Vec::new());

/// Cuántas piezas teseladas se guardan como mínimo
const PART_MESHES_MIN: usize = 32;

/// Error de cuerda para el visor según el tamaño: 0,05 mm, más grueso en
/// piezas grandes (una de 2 m a 0,05 mm daba millones de triángulos sin que
/// se viera mejor); nunca más fino que antes
fn view_deflection(shape: &cad_model::Shape) -> f64 {
    let size = shape.bounds().map(|(lo, hi)| ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt()).unwrap_or(0.0);
    VIEW_DEFLECTION.max(size * 2e-4)
}

/// Herramienta de una operación (vista previa: verde si suma, roja si resta),
/// en el mismo formato que [`cad_mesh`]; vacía si la operación no tiene.
#[tauri::command]
pub async fn cad_tool_mesh(app: AppHandle, feature: cad_model::FeatureId) -> Result<Response, String> {
    in_background(app, move |state| tool_mesh_impl(state, feature).map(Response::new)).await
}

fn tool_mesh_impl(state: &AppState, feature: cad_model::FeatureId) -> Result<Vec<u8>, String> {
    ensure_evaluated(state)?;
    let scale = 1.0 / mm_per_unit(state);
    let cache = state.cad_cache.lock().unwrap();
    match cache.as_ref().and_then(|c| c.eval.tool(feature)) {
        Some((shape, _)) => encode_view_mesh(shape, scale),
        None => Ok(vec![0; 16]),
    }
}

/// Diferencias entre el diseño guardado y otra versión: lo que se agregó
/// (está ahora y no estaba) y lo que se quitó (estaba y ya no está). Bytes:
/// volumen agregado y quitado (f64), largo de la primera malla (u32) y las dos
/// mallas en el formato de [`cad_mesh`].
#[tauri::command]
pub async fn cad_compare(app: AppHandle, document: Document) -> Result<Response, String> {
    require_occt()?;
    in_background(app, move |state| compare_impl(state, &document).map(Response::new)).await
}

fn compare_impl(state: &AppState, other: &Document) -> Result<Vec<u8>, String> {
    ensure_committed(state)?;
    let now = state.cad_cache.lock().unwrap().as_ref().and_then(|c| c.eval.body.clone());
    let other = prepared(state, None, other).unwrap_or_else(|| other.clone());
    let then = other.evaluate_with(&mut state.cad_ops.lock().unwrap()).body;
    let scale = 1.0 / mm_per_unit(state);
    let diff = |a: &Option<cad_model::Shape>, b: &Option<cad_model::Shape>| -> Result<Option<cad_model::Shape>, String> {
        match (a, b) {
            (None, _) => Ok(None),
            (Some(a), None) => Ok(Some(a.clone())),
            (Some(a), Some(b)) => a.cut(b).map(Some).map_err(|e| e.to_string()),
        }
    };
    let volume = |s: &Option<cad_model::Shape>| s.as_ref().and_then(|s| s.mass().ok()).map_or(0.0, |m| m.volume);
    let mesh = |s: &Option<cad_model::Shape>| match s {
        Some(s) if s.mass().is_ok_and(|m| m.volume > 1e-9) => encode_view_mesh(s, scale),
        _ => Ok(vec![0; 16]),
    };
    let (added, removed) = (diff(&now, &then)?, diff(&then, &now)?);
    let (a, r) = (mesh(&added)?, mesh(&removed)?);
    let mut out = Vec::with_capacity(20 + a.len() + r.len());
    out.extend_from_slice(&volume(&added).to_le_bytes());
    out.extend_from_slice(&volume(&removed).to_le_bytes());
    out.extend_from_slice(&(a.len() as u32).to_le_bytes());
    out.extend(a);
    out.extend(r);
    Ok(out)
}

/// Los cuerpos hechos de una malla (el escaneo como cuerpo, un STL pasado a
/// sólido) tienen una cara plana por triángulo: sus aristas casi planas no se
/// dibujan (quedan vacías, así no cambian los índices de las demás).
fn hide_facet_edges(body: &cad_model::Shape, t: &mut cad_model::occt::Tessellation) {
    let mut count = vec![0u32; body.face_count()];
    let mut normal = vec![[0.0; 3]; count.len()];
    for (tri, &f) in t.triangles.iter().zip(&t.triangle_face) {
        let Some(c) = count.get_mut(f as usize) else { continue };
        *c += 1;
        let [a, b, c] = tri.map(|i| t.positions[i as usize]);
        normal[f as usize] = cad_model::geom::normalize(cad_model::geom::cross(cad_model::geom::sub(b, a), cad_model::geom::sub(c, a)));
    }
    // Pocas facetas: no vale la pena (ni hay malla)
    if count.iter().filter(|&&c| c == 1).count() < 64 {
        return;
    }
    let Ok(pairs) = body.edge_face_pairs() else { return };
    let facet = |f: Option<usize>| f.filter(|&f| count.get(f) == Some(&1));
    for (edge, pair) in t.edges.iter_mut().zip(pairs) {
        if let (Some(a), Some(b)) = (facet(pair[0]), facet(pair[1])) {
            // Menos de 30° entre caras
            if cad_model::geom::dot(normal[a], normal[b]) > 0.866 {
                edge.clear();
            }
        }
    }
}

/// Teselado para el visor: posiciones y normales (Y arriba, unidades de la
/// escena), triángulos, cara de cada triángulo y aristas como polilíneas.
fn encode_view_mesh(body: &cad_model::Shape, scale: f64) -> Result<Vec<u8>, String> {
    let mut t = body.tessellate(VIEW_DEFLECTION, VIEW_ANGLE).map_err(|e| e.to_string())?;
    hide_facet_edges(body, &mut t);
    Ok(encode_tessellation(&t, scale))
}

/// [`encode_view_mesh`] de un teselado ya hecho.
fn encode_tessellation(t: &cad_model::occt::Tessellation, scale: f64) -> Vec<u8> {
    {
        let edge_points: usize = t.edges.iter().map(|e| e.len()).sum();
        let mut out = Vec::with_capacity(16 + t.positions.len() * 24 + t.triangles.len() * 16 + edge_points * 12);
        for w in [t.positions.len(), t.triangles.len(), t.edges.len(), edge_points] {
            out.extend_from_slice(&(w as u32).to_le_bytes());
        }
        let put = |out: &mut Vec<u8>, p: [f64; 3], s: f64| {
            for v in converter_scene::z_up_to_y_up([(p[0] * s) as f32, (p[1] * s) as f32, (p[2] * s) as f32]) {
                out.extend_from_slice(&v.to_le_bytes());
            }
        };
        t.positions.iter().for_each(|p| put(&mut out, *p, scale));
        t.normals.iter().for_each(|n| put(&mut out, *n, 1.0));
        t.triangles.iter().flatten().for_each(|i| out.extend_from_slice(&i.to_le_bytes()));
        t.triangle_face.iter().for_each(|f| out.extend_from_slice(&f.to_le_bytes()));
        let mut end = 0u32;
        for e in &t.edges {
            end += e.len() as u32;
            out.extend_from_slice(&end.to_le_bytes());
        }
        t.edges.iter().flatten().for_each(|p| put(&mut out, *p, scale));
        out
    }
}

/// Referencia estable a una cara del sólido actual (índice del teselado).
#[tauri::command]
pub async fn cad_face_ref(app: AppHandle, face: usize) -> Result<FaceRef, String> {
    in_background(app, move |state| face_ref_impl(state, face)).await
}

fn face_ref_impl(state: &AppState, face: usize) -> Result<FaceRef, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    cache.as_ref().and_then(|c| c.eval.face_ref(face)).ok_or_else(|| "Esa cara no existe".to_string())
}

#[tauri::command]
pub async fn cad_edge_ref(app: AppHandle, edge: usize) -> Result<EdgeRef, String> {
    in_background(app, move |state| edge_ref_impl(state, edge)).await
}

fn edge_ref_impl(state: &AppState, edge: usize) -> Result<EdgeRef, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    cache.as_ref().and_then(|c| c.eval.edge_ref(edge)).ok_or_else(|| "Esa arista no existe".to_string())
}

/// [`cad_face_ref`] de varias caras en una llamada (un recálculo para todas;
/// `null` donde la cara no existe). El front junta solo los pedidos que llegan
/// juntos (PLAN_RENDIMIENTO R4).
#[tauri::command]
pub async fn cad_face_refs(app: AppHandle, faces: Vec<usize>) -> Result<Vec<Option<FaceRef>>, String> {
    in_background(app, move |state| {
        ensure_evaluated(state)?;
        let cache = state.cad_cache.lock().unwrap();
        Ok(faces.iter().map(|&f| cache.as_ref().and_then(|c| c.eval.face_ref(f))).collect())
    })
    .await
}

/// [`cad_edge_ref`] de varias aristas en una llamada.
#[tauri::command]
pub async fn cad_edge_refs(app: AppHandle, edges: Vec<usize>) -> Result<Vec<Option<EdgeRef>>, String> {
    in_background(app, move |state| {
        ensure_evaluated(state)?;
        let cache = state.cad_cache.lock().unwrap();
        Ok(match cache.as_ref() {
            Some(c) => c.eval.edge_refs(&edges),
            None => vec![None; edges.len()],
        })
    })
    .await
}

/// Caras del sólido que vienen de la operación `feature` (para resaltarla al
/// pasar el mouse por el árbol).
#[tauri::command]
pub async fn cad_feature_faces(app: AppHandle, feature: u32) -> Result<Vec<usize>, String> {
    in_background(app, move |state| feature_faces_impl(state, feature)).await
}

fn feature_faces_impl(state: &AppState, feature: u32) -> Result<Vec<usize>, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let Some(c) = cache.as_ref() else { return Ok(Vec::new()) };
    Ok(c.eval.face_tags.iter().enumerate().filter(|(_, ts)| ts.iter().any(|t| t.feature.0 == feature)).map(|(f, _)| f).collect())
}

/// Operaciones de cada cara del sólido mostrado, todas de una vez, en binario
/// (`u32` little-endian): cuántas caras, dónde empieza la lista de cada una
/// (caras + 1) y los ids de operación. El visor resuelve con esto qué caras
/// resaltar al pasar el mouse por cualquier fila del árbol, sin una llamada
/// por fila (PLAN_RENDIMIENTO R5)
#[tauri::command]
pub async fn cad_face_tags(app: AppHandle) -> Result<Response, String> {
    in_background(app, |state| {
        ensure_evaluated(state)?;
        let cache = state.cad_cache.lock().unwrap();
        let tags: &[_] = cache.as_ref().map_or(&[], |c| &c.eval.face_tags);
        let total: usize = tags.iter().map(|ts| ts.len()).sum();
        let mut out = Vec::with_capacity(4 * (2 + tags.len() + total));
        out.extend_from_slice(&(tags.len() as u32).to_le_bytes());
        let mut end = 0u32;
        out.extend_from_slice(&end.to_le_bytes());
        for ts in tags {
            end += ts.len() as u32;
            out.extend_from_slice(&end.to_le_bytes());
        }
        for t in tags.iter().flatten() {
            out.extend_from_slice(&t.feature.0.to_le_bytes());
        }
        Ok(Response::new(out))
    })
    .await
}

/// Aristas del borde de una cara (para redondear o achaflanar la cara entera).
#[tauri::command]
pub async fn cad_face_edges(app: AppHandle, face: usize) -> Result<Vec<usize>, String> {
    in_background(app, move |state| face_edges_impl(state, face)).await
}

fn face_edges_impl(state: &AppState, face: usize) -> Result<Vec<usize>, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let body = cache.as_ref().and_then(|c| c.eval.body.as_ref()).ok_or("Todavía no hay un sólido")?;
    let pairs = body.edge_face_pairs().map_err(|e| e.to_string())?;
    Ok(pairs.iter().enumerate().filter(|(_, p)| p.contains(&Some(face))).map(|(e, _)| e).collect())
}

/// Vértice del sólido en `point` como punto que lo sigue: el extremo de una
/// arista que termina ahí.
#[tauri::command]
pub async fn cad_vertex_spec(app: AppHandle, point: [f64; 3]) -> Result<cad_model::PointSpec, String> {
    in_background(app, move |state| vertex_spec_impl(state, point)).await
}

fn vertex_spec_impl(state: &AppState, point: [f64; 3]) -> Result<cad_model::PointSpec, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let eval = &cache.as_ref().ok_or("No hay diseño")?.eval;
    let body = eval.body.as_ref().ok_or("Todavía no hay un sólido")?;
    let d = |a: [f64; 3]| (0..3).map(|k| (a[k] - point[k]).powi(2)).sum::<f64>().sqrt();
    let mut best: Option<(f64, usize, bool)> = None;
    for (i, e) in body.edges().map_err(|e| e.to_string())?.iter().enumerate() {
        for (end, at) in [(false, e.start), (true, e.end)] {
            if best.is_none_or(|b| d(at) < b.0) {
                best = Some((d(at), i, end));
            }
        }
    }
    let (dist, i, end) = best.ok_or("El sólido no tiene aristas")?;
    if dist > 1e-3 {
        return Err("Ahí no hay un vértice del sólido".into());
    }
    let edge = eval.edge_ref(i).ok_or("Esa arista no existe")?;
    Ok(cad_model::PointSpec::EdgeEnd { edge, end })
}

/// Arista del sólido proyectada al plano de un sketch ("Usar"), en
/// coordenadas del plano, con la referencia que la sigue.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectedEdge {
    #[serde(flatten)]
    pub curve: cad_model::project::Projected,
    #[serde(rename = "ref")]
    pub edge_ref: EdgeRef,
}

#[tauri::command]
pub async fn cad_project_edge(app: AppHandle, edge: usize, plane: cad_model::Plane) -> Result<ProjectedEdge, String> {
    in_background(app, move |state| project_edge_impl(state, edge, &plane)).await
}

fn project_edge_impl(state: &AppState, edge: usize, plane: &cad_model::Plane) -> Result<ProjectedEdge, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let eval = &cache.as_ref().ok_or("No hay sólido")?.eval;
    let body = eval.body.as_ref().ok_or("No hay sólido")?;
    let edge_ref = eval.edge_ref(edge).ok_or("Esa arista no existe")?;
    let curve = cad_model::project::edge(body, edge, plane)?;
    if matches!(curve, cad_model::project::Projected::Point { .. }) {
        return Err("Esa arista se ve de punta desde el plano: queda como un punto (usar su vértice)".into());
    }
    Ok(ProjectedEdge { curve, edge_ref })
}

/// Contorno de una cara (todas sus aristas, con las de los agujeros), cada
/// arista ligada a la suya. Las que se ven de punta no se traen.
#[tauri::command]
pub async fn cad_project_face(app: AppHandle, face: usize, plane: cad_model::Plane) -> Result<Vec<ProjectedEdge>, String> {
    in_background(app, move |state| project_face_impl(state, face, &plane)).await
}

fn project_face_impl(state: &AppState, face: usize, plane: &cad_model::Plane) -> Result<Vec<ProjectedEdge>, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let eval = &cache.as_ref().ok_or("No hay sólido")?.eval;
    let body = eval.body.as_ref().ok_or("No hay sólido")?;
    let pairs = body.edge_face_pairs().map_err(|e| e.to_string())?;
    let mine: Vec<usize> = pairs.iter().enumerate().filter(|(_, f)| f.contains(&Some(face))).map(|(i, _)| i).collect();
    let refs = eval.edge_refs(&mine);
    let mut out = Vec::new();
    for (i, edge_ref) in mine.into_iter().zip(refs) {
        let (Some(edge_ref), Ok(curve)) = (edge_ref, cad_model::project::edge(body, i, plane)) else { continue };
        if !matches!(curve, cad_model::project::Projected::Point { .. }) {
            out.push(ProjectedEdge { curve, edge_ref });
        }
    }
    if out.is_empty() {
        return Err("Esa cara no tiene aristas que se vean desde el plano".into());
    }
    Ok(out)
}

/// Intersección del plano con el sólido (`section`) o su silueta vista desde
/// la normal del plano (`silhouette`), con el sólido que hay justo antes de la
/// operación `index` (el sketch que se edita).
#[tauri::command]
pub async fn cad_project_model(app: AppHandle, document: Document, index: usize, plane: cad_model::Plane, what: String) -> Result<Vec<cad_model::project::Projected>, String> {
    require_occt()?;
    in_background(app, move |state| project_model_impl(state, document, index, &plane, &what)).await
}

fn project_model_impl(state: &AppState, mut doc: Document, index: usize, plane: &cad_model::Plane, what: &str) -> Result<Vec<cad_model::project::Projected>, String> {
    doc.rollback = Some(doc.rollback.map_or(index, |r| r.min(index)));
    let doc = prepared(state, None, &doc).unwrap_or(doc);
    let eval = doc.evaluate_with(&mut state.cad_ops.lock().unwrap());
    let body = eval.body.as_ref().ok_or("No hay sólido antes de este sketch")?;
    let curves = match what {
        "section" => cad_model::project::section(body, plane)?,
        "silhouette" => cad_model::project::silhouette(body, plane)?,
        _ => return Err(format!("Proyección desconocida: {what}")),
    };
    if curves.is_empty() {
        return Err(if what == "section" { "El plano del sketch no corta el sólido".into() } else { "El sólido no se ve desde este plano".into() });
    }
    Ok(curves)
}

/// Entidad de otro sketch proyectada al plano.
#[derive(Debug, Clone, Serialize)]
pub struct ProjectedEntity {
    #[serde(flatten)]
    pub curve: cad_model::project::Projected,
    pub entity: u32,
}

/// Todas las entidades del sketch `feature` (ya calculado) en el plano.
#[tauri::command]
pub async fn cad_project_sketch(app: AppHandle, feature: cad_model::FeatureId, plane: cad_model::Plane) -> Result<Vec<ProjectedEntity>, String> {
    in_background(app, move |state| project_sketch_impl(state, feature, &plane)).await
}

fn project_sketch_impl(state: &AppState, feature: cad_model::FeatureId, plane: &cad_model::Plane) -> Result<Vec<ProjectedEntity>, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let eval = &cache.as_ref().ok_or("No hay diseño")?.eval;
    let r = eval.sketches.get(&feature).ok_or("Ese sketch no está calculado")?;
    Ok(r.sketch
        .entities
        .iter()
        .filter_map(|e| cad_model::project::sketch_entity(&r.sketch, &r.plane, e.id, plane).ok().map(|curve| ProjectedEntity { curve, entity: e.id }))
        .collect())
}

/// Qué cara o arista del sólido mostrado es cada referencia (`None` = no se encontró).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ResolvedRefs {
    pub faces: Vec<Option<usize>>,
    pub edges: Vec<Option<usize>>,
}

/// Resuelve referencias contra el sólido que se ve (el borrador, si hay): para
/// resaltar lo elegido en una caja de selección y marcar lo que ya no está.
/// Desarrollo de chapa de una pieza (sin `part`: la primera que sea de chapa,
/// o la única). Espesor y factor K de la última chapa del diseño (si no hay,
/// se mide el espesor y K = 0,44).
#[tauri::command]
pub async fn cad_flat_pattern(app: AppHandle, part: Option<cad_model::PartId>) -> Result<cad_model::sheet::FlatPattern, String> {
    require_occt()?;
    in_background(app, move |state| flat_pattern_impl(state, part)).await
}

fn flat_pattern_impl(state: &AppState, part: Option<cad_model::PartId>) -> Result<cad_model::sheet::FlatPattern, String> {
    ensure_committed(state)?;
    let doc = state.cad_doc().unwrap_or_default();
    let cache = state.cad_cache.lock().unwrap();
    let eval = &cache.as_ref().ok_or("No hay sólido")?.eval;
    let sheet = doc.features.iter().rev().find_map(|f| match &f.kind {
        FeatureKind::SheetMetal { thickness, k_factor, .. } if !f.suppressed => Some((f.id, *thickness, *k_factor)),
        _ => None,
    });
    let chosen = match part {
        Some(id) => eval.parts.iter().find(|p| p.id == id).ok_or("Esa pieza ya no existe")?,
        // La pieza que nace de la chapa, o la primera
        None => sheet
            .and_then(|(id, ..)| eval.parts.iter().find(|p| p.id.feature == id))
            .or(eval.parts.first())
            .ok_or("Todavía no hay piezas")?,
    };
    let (thickness, k) = match sheet {
        Some((_, t, k)) => (Some(t), k),
        None => (None, 0.44),
    };
    cad_model::sheet::flat_pattern(&chosen.shape, k, thickness, None)
}

/// Dónde apoyar una pieza estándar en el borde de un agujero.
#[derive(Debug, Clone, Serialize)]
pub struct Seat {
    /// Centro del borde, sobre la cara plana
    pub origin: [f64; 3],
    /// Normal saliente de la cara (la pieza sale hacia ahí)
    pub z: [f64; 3],
    pub x: [f64; 3],
    pub diameter: f64,
    /// Medida que mejor calza ("M6")
    pub size: String,
    /// Material atravesado al lado del agujero (para el largo del tornillo)
    pub depth: Option<f64>,
}

#[tauri::command]
pub async fn cad_edge_seat(app: AppHandle, edge: usize) -> Result<Seat, String> {
    in_background(app, move |state| edge_seat_impl(state, edge)).await
}

fn edge_seat_impl(state: &AppState, edge: usize) -> Result<Seat, String> {
    use cad_model::geom::{add, cross, dot, normalize, scale};
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let body = cache.as_ref().and_then(|c| c.eval.body.as_ref()).ok_or("No hay sólido")?;
    let info = body.edge_info(edge).map_err(|e| e.to_string())?;
    let Some((center, axis, r)) = info.circle else {
        return Err("Elige el borde circular de un agujero".into());
    };
    let axis = normalize(axis);
    // La cara plana del borde da hacia dónde sale la pieza
    let z = body
        .edge_faces(edge)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|f| body.face_info(f).ok())
        .find(|f| f.surface == cad_model::occt::SurfaceKind::Plane && dot(f.normal, axis).abs() > 0.99)
        .map(|f| normalize(f.normal))
        .ok_or("El borde tiene que estar sobre una cara plana")?;
    let x = normalize(cross(z, if z[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] }));
    let x = cross(x, z);
    // Espesor: un rayo hacia adentro, apenas por fuera del agujero
    let start = add(add(center, scale(x, r + (0.05 * r).max(0.2))), scale(z, -1e-3));
    let depth = body.ray_hit(start, scale(z, -1.0)).map(|d| d + 1e-3);
    let size = cad_model::standard::size_for_hole(2.0 * r).name.to_string();
    Ok(Seat { origin: center, z, x, diameter: 2.0 * r, size, depth })
}

/// Eje x que tendría un sketch con la horizontal `x_axis` (el dibujo se gira
/// al revés para quedar en su lugar).
#[tauri::command]
pub async fn cad_sketch_x(app: AppHandle, feature: u32, x_axis: Option<cad_model::AxisSpec>) -> Result<[f64; 3], String> {
    in_background(app, move |state| sketch_x_impl(state, feature, x_axis.as_ref())).await
}

fn sketch_x_impl(state: &AppState, feature: u32, x_axis: Option<&cad_model::AxisSpec>) -> Result<[f64; 3], String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let c = cache.as_ref().ok_or("el diseño no está calculado")?;
    c.eval.sketch_x(cad_model::FeatureId(feature), x_axis)
}

#[tauri::command]
pub async fn cad_resolve_refs(app: AppHandle, faces: Vec<FaceRef>, edges: Vec<EdgeRef>) -> Result<ResolvedRefs, String> {
    in_background(app, move |state| resolve_refs_impl(state, &faces, &edges)).await
}

fn resolve_refs_impl(state: &AppState, faces: &[FaceRef], edges: &[EdgeRef]) -> Result<ResolvedRefs, String> {
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let Some(c) = cache.as_ref() else { return Ok(ResolvedRefs::default()) };
    Ok(ResolvedRefs {
        faces: faces.iter().map(|r| c.eval.resolve_face(r).ok()).collect(),
        edges: edges.iter().map(|r| c.eval.resolve_edge(r).ok()).collect(),
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct FaceDescription {
    pub surface: String,
    pub area: f64,
    pub point: [f64; 3],
    pub normal: [f64; 3],
    pub radius: Option<f64>,
}

/// Qué es una cara (para el panel de medidas y para ofrecer operaciones).
#[tauri::command]
pub async fn cad_face_info(app: AppHandle, face: usize) -> Result<FaceDescription, String> {
    in_background(app, move |state| face_info_impl(state, face)).await
}

fn face_info_impl(state: &AppState, face: usize) -> Result<FaceDescription, String> {
    {
        ensure_evaluated(state)?;
        let cache = state.cad_cache.lock().unwrap();
        let body = cache.as_ref().and_then(|c| c.eval.body.as_ref()).ok_or("No hay sólido")?;
        let f = body.face_info(face).map_err(|e| e.to_string())?;
        Ok(FaceDescription {
            surface: format!("{:?}", f.surface).to_lowercase(),
            area: f.area,
            point: f.point,
            normal: f.normal,
            radius: f.radius,
        })
    }
}

/// Caras y aristas del sólido de la pestaña activa, con su pieza y su origen:
/// para elegirlas por número (el conector MCP; los números valen hasta el
/// próximo cambio)
#[derive(Debug, Clone, Serialize)]
pub struct GeometryView {
    pub faces: Vec<FaceView>,
    pub edges: Vec<EdgeView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FaceView {
    pub index: usize,
    pub part: Option<cad_model::PartId>,
    /// Operación que la creó y qué parte de ella es ("fin", "lado:7", "+z"…)
    pub origin: Vec<cad_model::FaceTag>,
    pub surface: String,
    pub area: f64,
    pub center: [f64; 3],
    /// Punto sobre la cara y normal saliente ahí
    pub point: [f64; 3],
    pub normal: [f64; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Eje de cilindros, conos y toros (origen, dirección)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<([f64; 3], [f64; 3])>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EdgeView {
    pub index: usize,
    pub part: Option<cad_model::PartId>,
    pub curve: String,
    pub length: f64,
    pub start: [f64; 3],
    pub end: [f64; 3],
    pub mid: [f64; 3],
    pub closed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Las dos caras que separa
    pub faces: [Option<usize>; 2],
}

fn geometry_impl(state: &AppState) -> Result<GeometryView, String> {
    let parts = evaluate(state)?.parts;
    let part_of = |i: usize, faces: bool| {
        parts.iter().find(|p| {
            let r = if faces { p.faces } else { p.edges };
            (r[0]..r[1]).contains(&i)
        }).map(|p| p.id)
    };
    let cache = state.cad_cache.lock().unwrap();
    let Some(eval) = cache.as_ref().map(|c| &c.eval) else { return Ok(GeometryView { faces: vec![], edges: vec![] }) };
    let Some(body) = eval.body.as_ref() else { return Ok(GeometryView { faces: vec![], edges: vec![] }) };
    let mut faces = Vec::new();
    for i in 0..body.face_count() {
        let f = body.face_info(i).map_err(|e| e.to_string())?;
        faces.push(FaceView {
            index: i,
            part: part_of(i, true),
            origin: eval.face_tags.get(i).cloned().unwrap_or_default(),
            surface: format!("{:?}", f.surface).to_lowercase(),
            area: f.area,
            center: f.center,
            point: f.point,
            normal: f.normal,
            radius: f.radius,
            axis: f.axis.map(|a| (a.origin, a.dir)),
        });
    }
    let pairs = body.edge_face_pairs().map_err(|e| e.to_string())?;
    let edges = body
        .edges()
        .map_err(|e| e.to_string())?
        .into_iter()
        .enumerate()
        .map(|(i, e)| EdgeView {
            index: i,
            part: part_of(i, false),
            curve: format!("{:?}", e.curve).to_lowercase(),
            length: e.length,
            start: e.start,
            end: e.end,
            mid: e.mid,
            closed: e.closed,
            radius: e.circle.map(|c| c.2),
            faces: pairs.get(i).copied().unwrap_or([None, None]),
        })
        .collect();
    Ok(GeometryView { faces, edges })
}

/// Caras y aristas del ensamble activo, con las instancias en su lugar y la
/// numeración de `cad_assembly_mesh` / `cad_assembly_connector` (seguidas,
/// instancia por instancia). `part` lleva el id de la instancia.
fn assembly_geometry_impl(state: &AppState) -> Result<GeometryView, String> {
    let (_, shapes) = assembly_shapes(state)?;
    let (mut faces, mut edges) = (Vec::new(), Vec::new());
    for (id, shape) in &shapes {
        let instance = Some(cad_model::PartId { feature: cad_model::FeatureId(*id), index: 0 });
        let (f0, e0) = (faces.len(), edges.len());
        for i in 0..shape.face_count() {
            let f = shape.face_info(i).map_err(|e| e.to_string())?;
            faces.push(FaceView {
                index: f0 + i,
                part: instance,
                origin: Vec::new(),
                surface: format!("{:?}", f.surface).to_lowercase(),
                area: f.area,
                center: f.center,
                point: f.point,
                normal: f.normal,
                radius: f.radius,
                axis: f.axis.map(|a| (a.origin, a.dir)),
            });
        }
        let pairs = shape.edge_face_pairs().map_err(|e| e.to_string())?;
        for (i, e) in shape.edges().map_err(|e| e.to_string())?.into_iter().enumerate() {
            let [a, b] = pairs.get(i).copied().unwrap_or([None, None]);
            edges.push(EdgeView {
                index: e0 + i,
                part: instance,
                curve: format!("{:?}", e.curve).to_lowercase(),
                length: e.length,
                start: e.start,
                end: e.end,
                mid: e.mid,
                closed: e.closed,
                radius: e.circle.map(|c| c.2),
                faces: [a.map(|f| f + f0), b.map(|f| f + f0)],
            });
        }
    }
    Ok(GeometryView { faces, edges })
}

/// Piezas que hay justo antes de la operación `index` de `document` (para
/// elegirlas en su diálogo: la vista previa ya las muestra cambiadas).
#[tauri::command]
pub async fn cad_parts_at(app: AppHandle, document: Document, index: usize) -> Result<Vec<PartView>, String> {
    in_background(app, move |state| parts_at_impl(state, document, index)).await
}

fn parts_at_impl(state: &AppState, mut doc: Document, index: usize) -> Result<Vec<PartView>, String> {
    require_occt()?;
    doc.rollback = Some(doc.rollback.map_or(index, |r| r.min(index)));
    let doc = prepared(state, None, &doc).unwrap_or(doc);
    let eval = doc.evaluate_with(&mut state.cad_ops.lock().unwrap());
    let masses: Vec<_> = eval
        .parts
        .iter()
        .map(|p| match &p.mesh {
            Some(m) => Some(cad_model::mesh_bool::mass(m)),
            None => p.shape.mass().ok(),
        })
        .collect();
    Ok(part_views(&doc, &eval, &masses))
}

fn part_views(doc: &Document, eval: &cad_model::Evaluation, masses: &[Option<cad_model::occt::MassInfo>]) -> Vec<PartView> {
    let numbers = part_numbers(doc, eval);
    eval.part_ranges()
        .into_iter()
        .zip(masses)
        .enumerate()
        .map(|(i, ((id, f, e), m))| {
            let m = *m;
            PartView {
                id,
                name: part_name(doc, id, numbers.get(&id).copied().unwrap_or(i + 1)),
                faces: [f.start, f.end],
                edges: [e.start, e.end],
                volume: m.map_or(0.0, |m| m.volume),
                area: m.map_or(0.0, |m| m.area),
                center: m.map_or([0.0; 3], |m| m.center),
                surface: eval.parts.get(i).is_some_and(|p| p.is_surface()),
                inherit: if doc.parts.iter().any(|p| p.part == id) { None } else { inherit_from(doc, eval, id) },
                purchased: doc.is_purchased(id),
                context: eval.context.contains(&id),
            }
        })
        .collect()
}

/// Una vista de un plano: desde dónde se mira (hacia quien mira) y la derecha de la hoja.
#[derive(Debug, Clone, Deserialize)]
pub struct DrawingViewSpec {
    pub eye: [f64; 3],
    pub xdir: [f64; 3],
    /// Vista en corte: se conserva el lado de `normal` del plano por `origin`
    #[serde(default)]
    pub section: Option<DrawingSection>,
    /// Material que se quita: la unión de estos prismas (cortes por una línea o escalonados,
    /// medio corte, rotura). Las caras que quedan sobre sus planos se rayan.
    #[serde(default)]
    pub cut: Vec<CutPrism>,
    /// Devolver también la malla de lo que se ve (para la vista sombreada)
    #[serde(default)]
    pub shaded: bool,
}

/// Un polígono plano (mm, cerrado) extruido por `dir` (el largo va en el vector).
#[derive(Debug, Clone, Deserialize)]
pub struct CutPrism {
    pub points: Vec<[f64; 3]>,
    pub dir: [f64; 3],
}

/// Malla de una vista sombreada: posiciones y normales (mm, de a tres), triángulos y cuáles
/// están sobre un plano de corte (para pintarlos aparte).
#[derive(Debug, Clone, Serialize)]
pub struct DrawingMesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    pub cut: Vec<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DrawingSection {
    pub origin: [f64; 3],
    pub normal: [f64; 3],
}

/// Una vista: sus líneas y, si es un corte, los triángulos de la cara cortada (para rayar).
#[derive(Debug, Clone, Serialize)]
pub struct DrawingViewResult {
    pub lines: Vec<DrawingLine>,
    pub hatch: Vec<[[f64; 2]; 3]>,
    /// Con varias piezas: de qué pieza (índice en `parts`) es cada triángulo del rayado
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hatch_part: Vec<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<DrawingMesh>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DrawingLine {
    /// "visible", "outline", "hidden", "hidden_outline" o "smooth"
    pub kind: &'static str,
    pub points: Vec<[f64; 2]>,
}

/// Líneas de cada vista del diseño guardado (líneas ocultas exactas), en mm.
#[tauri::command]
pub async fn cad_drawing(app: AppHandle, views: Vec<DrawingViewSpec>, exploded: Option<bool>) -> Result<Vec<DrawingViewResult>, String> {
    in_background(app, move |state| drawing_impl(state, &views, exploded.unwrap_or(false))).await
}

/// Lo que muestra un plano: el sólido entero y cada pieza con el índice de la suya en `parts`
/// del recálculo (para rayarla según su material). En un ensamble, las instancias en su lugar.
fn drawing_shapes(state: &AppState, exploded: bool) -> Result<(cad_model::Shape, Vec<(u32, cad_model::Shape)>), String> {
    if state.cad_in_assembly() {
        let (asm, shapes) = drawn_assembly_shapes(state, exploded)?;
        let cache = state.cad_cache.lock().unwrap();
        let parts = &cache.as_ref().ok_or("El ensamble todavía no tiene piezas")?.eval.parts;
        let pieces: Vec<(u32, cad_model::Shape)> = shapes
            .into_iter()
            .filter_map(|(id, s)| {
                let inst = asm.instances.iter().find(|i| i.id == id)?;
                parts.iter().position(|p| p.id == inst.part).map(|k| (k as u32, s))
            })
            .collect();
        let list: Vec<cad_model::Shape> = pieces.iter().map(|(_, s)| s.clone()).collect();
        let body = match list.len() {
            0 => return Err("El ensamble todavía no tiene piezas".into()),
            1 => list[0].clone(),
            _ => cad_model::Shape::compound(&list).map_err(|e| e.to_string())?,
        };
        return Ok((body, pieces));
    }
    ensure_committed(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let body = ev.body.clone().ok_or("El diseño todavía no tiene un sólido")?;
    let pieces = ev.parts.iter().enumerate().filter(|(_, p)| !p.is_surface()).map(|(i, p)| (i as u32, p.shape.clone())).collect();
    Ok((body, pieces))
}

/// Lo que necesita un plano antes de pedir las vistas: la caja de lo que muestra y, en un
/// ensamble, el centro de cada instancia en su lugar (para los globos).
#[derive(Serialize)]
pub struct DrawingInfo {
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub items: Vec<DrawingItem>,
}

#[derive(Serialize)]
pub struct DrawingItem {
    pub instance: u32,
    pub center: [f64; 3],
}

#[tauri::command]
pub async fn cad_drawing_info(app: AppHandle, exploded: Option<bool>) -> Result<DrawingInfo, String> {
    in_background(app, move |state| drawing_info_impl(state, exploded.unwrap_or(false))).await
}

/// Lo que se dibuja de un ensamble en el plano: sin las ocultas y, con `exploded`, con todos los
/// pasos de su explosión (EN11)
fn drawn_assembly_shapes(state: &AppState, exploded: bool) -> Result<(cad_model::Assembly, Vec<(u32, cad_model::Shape)>), String> {
    let (asm, shapes) = assembly_shapes(state)?;
    let offsets = if exploded { cad_model::assembly::explode_offsets(&asm, asm.explode.len() as f64) } else { Vec::new() };
    let shapes = shapes
        .into_iter()
        .filter(|(id, _)| !asm.instances.iter().any(|i| i.id == *id && i.hidden))
        .map(|(id, s)| match offsets.iter().find(|o| o.0 == id) {
            Some((_, v)) => s.translate(*v).map(|t| (id, t)).map_err(|e| e.to_string()),
            None => Ok((id, s)),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((asm, shapes))
}

fn drawing_info_impl(state: &AppState, exploded: bool) -> Result<DrawingInfo, String> {
    require_occt()?;
    if !state.cad_in_assembly() {
        let (body, _) = drawing_shapes(state, false)?;
        let (min, max) = body.bounds().map_err(|e| e.to_string())?;
        return Ok(DrawingInfo { min, max, items: Vec::new() });
    }
    let (_, shapes) = drawn_assembly_shapes(state, exploded)?;
    let (mut min, mut max) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    let mut items = Vec::new();
    for (instance, s) in shapes {
        let (lo, hi) = s.bounds().map_err(|e| e.to_string())?;
        for k in 0..3 {
            min[k] = min[k].min(lo[k]);
            max[k] = max[k].max(hi[k]);
        }
        let center = s.mass().map_or([0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0), |m| m.center);
        items.push(DrawingItem { instance, center });
    }
    if items.is_empty() {
        return Err("El ensamble todavía no tiene piezas".into());
    }
    Ok(DrawingInfo { min, max, items })
}

fn drawing_impl(state: &AppState, views: &[DrawingViewSpec], exploded: bool) -> Result<Vec<DrawingViewResult>, String> {
    use rayon::prelude::*;
    require_occt()?;
    // Con varias piezas, el rayado sale pieza por pieza (cada una con el suyo, según su material)
    let (body, pieces) = drawing_shapes(state, exploded)?;
    let m = body.mass().map_err(|e| e.to_string())?;
    let size = (0..3).map(|k| m.bbox_max[k] - m.bbox_min[k]).fold(0.0, f64::max).max(1.0);
    // Cada vista en su hilo con OCCT 8 (manejo de errores por hilo). Cada una con
    // su copia de la pieza: teselar escribe en la forma y no se comparte entre hilos
    if views.len() > 1 && cad_model::occt::occt_version().starts_with('8') {
        let copies = views
            .iter()
            .map(|_| {
                let b = body.deep_copy()?;
                let p = pieces.iter().map(|(i, s)| Ok((*i, s.deep_copy()?))).collect::<Result<Vec<_>, cad_model::occt::Error>>()?;
                Ok((b, p))
            })
            .collect::<Result<Vec<_>, cad_model::occt::Error>>()
            .map_err(|e| e.to_string())?;
        return copies.into_par_iter().zip(views.par_iter()).map(|((b, p), v)| drawing_view(&b, &p, v, size)).collect();
    }
    views.iter().map(|v| drawing_view(&body, &pieces, v, size)).collect()
}

/// Una vista del plano: líneas vistas y ocultas (HLR), rayado del corte y malla sombreada.
fn drawing_view(body: &cad_model::Shape, pieces: &[(u32, cad_model::Shape)], v: &DrawingViewSpec, size: f64) -> Result<DrawingViewResult, String> {
    // Corte: la mitad del lado de la normal; sus caras sobre el plano se rayan
    let mut planes: Vec<([f64; 3], [f64; 3])> = Vec::new();
    let mut cut = match &v.section {
        Some(s) => {
            planes.push((s.origin, s.normal));
            Some(body.split_keep(s.origin, s.normal).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    // Prismas que quitan material (unidos): sus caras laterales y tapas son planos de corte
    if !v.cut.is_empty() {
        let tools = v
            .cut
            .iter()
            .map(|p| {
                planes.extend(prism_planes(p));
                cad_model::Shape::polygon(&p.points).and_then(|f| f.prism(p.dir))
            })
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let tool = if tools.len() == 1 { tools.into_iter().next().unwrap() } else { cad_model::Shape::fuse_all(&tools).map_err(|e| e.to_string())? };
        let from = cut.as_ref().unwrap_or(body);
        cut = Some(from.cut(&tool).map_err(|e| format!("No se pudo cortar la vista: {e}"))?);
    }
    let shape = cut.as_ref().unwrap_or(body);
    let (mut hatch, mesh) = match &cut {
        Some(c) => {
            let (h, m) = section_hatch(c, &planes, v, size);
            (h, if v.shaded { Some(m) } else { None })
        }
        None => (Vec::new(), if v.shaded { shaded_mesh(shape, size) } else { None }),
    };
    // Varias piezas: el mismo corte en cada una, para saber de cuál es cada triángulo
    let mut hatch_part = Vec::new();
    if cut.is_some() && pieces.len() > 1 {
        let mut per = Vec::new();
        for (i, shape) in pieces {
            let Ok(Some(c)) = cut_shape(shape, v) else { continue };
            let (h, _) = section_hatch(&c, &planes, v, size);
            hatch_part.extend(std::iter::repeat_n(*i, h.len()));
            per.extend(h);
        }
        if per.is_empty() {
            hatch_part.clear();
        } else {
            hatch = per;
        }
    }
    let lines = shape.hlr(v.eye, v.xdir, size * 2e-4).map_err(|e| e.to_string())?;
    let lines = lines
        .into_iter()
        .map(|l| DrawingLine {
            kind: match l.kind {
                cad_model::occt::HlrKind::Visible => "visible",
                cad_model::occt::HlrKind::VisibleOutline => "outline",
                cad_model::occt::HlrKind::Hidden => "hidden",
                cad_model::occt::HlrKind::HiddenOutline => "hidden_outline",
                cad_model::occt::HlrKind::Smooth => "smooth",
            },
            points: l.points,
        })
        .collect();
    Ok(DrawingViewResult { lines, hatch, hatch_part, mesh })
}

/// Una pieza cortada como la vista (el plano del corte y los prismas); `None` si no lleva corte.
fn cut_shape(shape: &cad_model::Shape, v: &DrawingViewSpec) -> Result<Option<cad_model::Shape>, String> {
    let mut cut = match &v.section {
        Some(s) => Some(shape.split_keep(s.origin, s.normal).map_err(|e| e.to_string())?),
        None => None,
    };
    if !v.cut.is_empty() {
        let tools = v.cut.iter().map(|p| cad_model::Shape::polygon(&p.points).and_then(|f| f.prism(p.dir))).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        let tool = if tools.len() == 1 { tools.into_iter().next().unwrap() } else { cad_model::Shape::fuse_all(&tools).map_err(|e| e.to_string())? };
        cut = Some(cut.as_ref().unwrap_or(shape).cut(&tool).map_err(|e| e.to_string())?);
    }
    Ok(cut)
}

/// Planos de las caras de un prisma de corte: uno por lado del polígono y las dos tapas.
fn prism_planes(p: &CutPrism) -> Vec<([f64; 3], [f64; 3])> {
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let n = p.points.len();
    let mut out: Vec<([f64; 3], [f64; 3])> = (0..n)
        .filter_map(|i| {
            let (a, b) = (p.points[i], p.points[(i + 1) % n]);
            let e = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let m = cross(e, p.dir);
            let l = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
            (l > 1e-12).then(|| (a, m.map(|c| c / l)))
        })
        .collect();
    if let Some(&a) = p.points.first() {
        out.push((a, p.dir));
        out.push(([a[0] + p.dir[0], a[1] + p.dir[1], a[2] + p.dir[2]], p.dir));
    }
    out
}

/// Malla para la vista sombreada (sin nada cortado).
fn shaded_mesh(shape: &cad_model::Shape, size: f64) -> Option<DrawingMesh> {
    let t = shape.tessellate(size * 1e-3, 0.3).ok()?;
    Some(DrawingMesh {
        positions: t.positions.iter().flat_map(|p| p.map(|c| c as f32)).collect(),
        normals: t.normals.iter().flat_map(|p| p.map(|c| c as f32)).collect(),
        indices: t.triangles.iter().flatten().copied().collect(),
        cut: Vec::new(),
    })
}

/// Triángulos (en la vista) de las caras de `cut` que quedaron sobre algún plano de corte, y
/// la malla entera con esos triángulos marcados (para la vista sombreada).
fn section_hatch(cut: &cad_model::Shape, planes: &[([f64; 3], [f64; 3])], v: &DrawingViewSpec, size: f64) -> (Vec<[[f64; 2]; 3]>, DrawingMesh) {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let planes: Vec<([f64; 3], [f64; 3])> = planes
        .iter()
        .map(|&(o, n)| {
            let len = dot(n, n).sqrt().max(1e-12);
            (o, n.map(|c| c / len))
        })
        .collect();
    let on_plane: Vec<bool> = (0..cut.face_count())
        .map(|i| {
            cut.face_info(i).is_ok_and(|f| {
                f.surface == cad_model::occt::SurfaceKind::Plane
                    && planes.iter().any(|&(o, n)| dot(f.normal, n).abs() > 0.999 && (dot(f.point, n) - dot(o, n)).abs() < size * 1e-6)
            })
        })
        .collect();
    let empty = DrawingMesh { positions: Vec::new(), normals: Vec::new(), indices: Vec::new(), cut: Vec::new() };
    let Ok(t) = cut.tessellate(size * 1e-3, 0.3) else { return (Vec::new(), empty) };
    // Coordenadas de la vista: x = derecha de la hoja, y = eye × x
    let e = v.eye;
    let x = v.xdir;
    let y = [e[1] * x[2] - e[2] * x[1], e[2] * x[0] - e[0] * x[2], e[0] * x[1] - e[1] * x[0]];
    let proj = |p: [f64; 3]| [dot(p, x), dot(p, y)];
    let is_cut = |f: &u32| on_plane.get(*f as usize).copied().unwrap_or(false);
    let hatch = t
        .triangles
        .iter()
        .zip(&t.triangle_face)
        .filter(|(_, f)| is_cut(f))
        .map(|(tri, _)| tri.map(|k| proj(t.positions[k as usize])))
        .collect();
    let mesh = DrawingMesh {
        positions: t.positions.iter().flat_map(|p| p.map(|c| c as f32)).collect(),
        normals: t.normals.iter().flat_map(|p| p.map(|c| c as f32)).collect(),
        indices: t.triangles.iter().flatten().copied().collect(),
        cut: t.triangle_face.iter().enumerate().filter(|(_, f)| is_cut(f)).map(|(i, _)| i as u32).collect(),
    };
    (hatch, mesh)
}

/// SVG (de un plano) a PDF del mismo tamaño, con las fuentes del sistema para los textos.
fn svg_to_pdf(svg: &str) -> Result<Vec<u8>, String> {
    use svg2pdf::usvg;
    let mut opt = usvg::Options::default();
    opt.fontdb_mut().load_system_fonts();
    let tree = usvg::Tree::from_str(svg, &opt).map_err(|e| format!("SVG inválido: {e}"))?;
    // usvg pasa los mm a px de 96 por pulgada: con 96 la página queda del tamaño real
    let page = svg2pdf::PageOptions { dpi: 96.0 };
    svg2pdf::to_pdf(&tree, svg2pdf::ConversionOptions::default(), page).map_err(|e| format!("No se pudo armar el PDF: {e:?}"))
}

/// Guarda un plano (SVG) como PDF.
#[tauri::command]
pub async fn cad_write_pdf(path: String, svg: String) -> Result<u64, String> {
    let bytes = svg_to_pdf(&svg)?;
    std::fs::write(&path, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    Ok(bytes.len() as u64)
}

/// Escribe un archivo binario (la imagen PNG de una vista).
#[tauri::command]
pub async fn cad_write_bytes(path: String, bytes: Vec<u8>) -> Result<u64, String> {
    std::fs::write(&path, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    Ok(bytes.len() as u64)
}

/// Escribe un archivo de texto (planos SVG o DXF hechos en la interfaz).
#[tauri::command]
pub async fn cad_write_text(path: String, content: String) -> Result<u64, String> {
    std::fs::write(&path, content.as_bytes()).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    Ok(content.len() as u64)
}

/// Medidas de una o dos cosas elegidas en el sólido que se ve.
#[tauri::command]
pub async fn cad_measure(app: AppHandle, items: Vec<cad_model::MeasureItem>) -> Result<cad_model::Measurement, String> {
    in_background(app, move |state| measure_impl(state, &items)).await
}

fn measure_impl(state: &AppState, items: &[cad_model::MeasureItem]) -> Result<cad_model::Measurement, String> {
    // En un ensamble: las instancias en su lugar, con la numeración de su malla
    if state.cad_in_assembly() {
        let (_, shapes) = assembly_shapes(state)?;
        let list: Vec<cad_model::Shape> = shapes.into_iter().map(|(_, s)| s).collect();
        let all = match list.len() {
            0 => return Err("El ensamble todavía no tiene piezas".into()),
            1 => list[0].clone(),
            _ => cad_model::Shape::compound(&list).map_err(|e| e.to_string())?,
        };
        return cad_model::measure(&all, items);
    }
    ensure_evaluated(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let eval = &cache.as_ref().ok_or("No hay sólido")?.eval;
    let body = eval.body.as_ref().ok_or("No hay sólido")?;
    let mut m = cad_model::measure(body, items)?;
    // Las caras de un engrane llevan el nombre de su función
    for (it, out) in items.iter().zip(m.items.iter_mut()) {
        if let cad_model::MeasureItem::Face { index } = it
            && let Some(t) = eval.face_tags.get(*index).and_then(|ts| ts.first())
            && eval.gears.iter().any(|g| g.feature == t.feature)
        {
            out.role = Some(t.name.clone());
        }
    }
    Ok(m)
}

#[cfg(test)]
fn body_scene(state: &AppState, name: &str) -> Result<Scene, String> {
    parts_scene(state, name, None)
}

/// Escena para exportar: una malla por pieza con su nombre (o solo `only`).
fn parts_scene(state: &AppState, name: &str, only: Option<cad_model::PartId>) -> Result<Scene, String> {
    ensure_committed(state)?;
    let doc = state.cad_doc().unwrap_or_default();
    let cache = state.cad_cache.lock().unwrap();
    parts_scene_of(&doc, &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval, name, only)
}

/// Como `parts_scene`, de la pestaña `tab` (la activa usa su recálculo; las
/// demás se recalculan aparte, sin tocar lo que muestra el visor)
fn tab_parts_scene(state: &AppState, tab: Option<TabId>, name: &str, only: Option<cad_model::PartId>) -> Result<Scene, String> {
    let other = {
        let tabs = state.cad_tabs.lock().unwrap();
        match tab.filter(|t| *t != tabs.active) {
            Some(t) => Some(tabs.design(t).cloned().ok_or("Esa pestaña ya no está o no es un diseño")?),
            None => None,
        }
    };
    let Some(doc) = other else { return parts_scene(state, name, only) };
    let doc = prepared(state, tab, &doc).unwrap_or(doc);
    let eval = doc.evaluate_with(&mut state.cad_ops.lock().unwrap());
    parts_scene_of(&doc, &eval, name, only)
}

/// Malla para imprimir de una pieza del diseño (Z arriba, mm), sin pasar por un objeto: para
/// llevarla a la placa junto con otras aunque nunca se haya abierto fuera de Diseñar
pub(crate) fn part_print_mesh(state: &AppState, part: cad_model::PartId, studio: TabId) -> Result<pinocchio_mesh::Mesh, String> {
    require_occt()?;
    let mut scene = tab_parts_scene(state, Some(studio), "Pieza", Some(part))?;
    weld_scene(&mut scene);
    let k = scene.meters_per_unit * 1000.0;
    let mesh = crate::commands::scene_to_pinocchio_mesh(&scene)?;
    Ok(crate::print_prep::to_print_space(&mesh, k))
}

/// Malla de lo que se fabrica de una pestaña de diseño (todas sus piezas juntas), soldada, con Y
/// arriba y en milímetros: para devolver a Ladrillos una pieza retocada en Diseñar
pub(crate) fn tab_mesh_y_up(state: &AppState, studio: TabId) -> Result<pinocchio_mesh::Mesh, String> {
    require_occt()?;
    let mut scene = tab_parts_scene(state, Some(studio), "Pieza", None)?;
    weld_scene(&mut scene);
    let k = scene.meters_per_unit * 1000.0;
    let mut mesh = crate::commands::scene_to_pinocchio_mesh(&scene)?;
    for v in &mut mesh.vertices {
        v.position *= k;
    }
    Ok(mesh)
}

/// Pestaña de diseño nueva con `document`, sin cambiar la que se está viendo (la
/// interfaz la activa después): para abrir en Diseñar algo que viene de otra área
pub(crate) fn add_design_tab(state: &AppState, name: &str, document: Document) -> Result<TabId, String> {
    let mut tabs = state.cad_tabs.lock().unwrap();
    let active = tabs.active;
    let id = tabs.add_design(Some(name.to_string()));
    if tabs.tabs.len() > 1 {
        tabs.active = active;
    }
    *tabs.design_mut(id).ok_or("No se pudo crear la pestaña de diseño")? = document;
    Ok(id)
}

/// La pestaña de diseño `id` sigue estando
pub(crate) fn design_tab_exists(state: &AppState, id: TabId) -> bool {
    state.cad_tabs.lock().unwrap().design(id).is_some()
}

/// La pieza está oculta en el diseño (el ojo del Outliner): no se exporta ni se fabrica
fn part_hidden(doc: &Document, part: cad_model::PartId) -> bool {
    doc.parts.iter().any(|q| q.part == part && q.hidden)
}

fn parts_scene_of(doc: &Document, eval: &cad_model::Evaluation, name: &str, only: Option<cad_model::PartId>) -> Result<Scene, String> {
    if eval.parts.is_empty() {
        return Err("El diseño todavía no tiene un sólido".into());
    }
    let several = eval.parts.len() > 1;
    let chosen: Vec<(usize, &cad_model::Part)> = eval
        .parts
        .iter()
        .enumerate()
        // Las compradas (motores, placas, imanes de la biblioteca) no se fabrican: solo si se piden
        .filter(|(_, p)| match only {
            Some(o) => o == p.id,
            None => !doc.is_purchased(p.id) && !eval.context.contains(&p.id) && !part_hidden(doc, p.id),
        })
        .collect();
    let items: Vec<(&cad_model::Shape, String, Option<&cad_model::mesh_bool::MeshData>)> = chosen
        .iter()
        // Una pieza sola conserva el nombre del diseño
        .map(|(i, p)| (&p.shape, if several || only.is_some() { part_name(doc, p.id, i + 1) } else { name.to_string() }, p.mesh.as_ref()))
        .collect();
    if items.is_empty() {
        return Err(if only.is_some() { "Esa pieza ya no existe" } else { "Solo hay piezas compradas: no hay nada que fabricar" }.into());
    }
    let mut scene = shapes_scene_with(&items)?;
    // Color y transparencia propios de la pieza: van al render (vidrio, acrílico) y a los formatos con color
    for (k, (_, p)) in chosen.iter().enumerate() {
        let Some(material) = part_look(doc, p.id) else { continue };
        let index = scene.materials.len();
        scene.materials.push(material);
        if let Some(prim) = scene.meshes.get_mut(k).and_then(|m| m.primitives.first_mut()) {
            prim.material = Some(index);
        }
    }
    Ok(scene)
}

/// Material con el color y la opacidad que el usuario le dio a la pieza (ninguno si no le dio)
fn part_look(doc: &Document, part: cad_model::PartId) -> Option<converter_scene::Material> {
    let props = doc.parts.iter().find(|q| q.part == part)?;
    let color = props.color.as_deref().and_then(hex_rgb);
    let opacity = props.opacity.map(|o| o.clamp(0.0, 1.0)).filter(|o| *o < 0.999);
    if color.is_none() && opacity.is_none() {
        return None;
    }
    let [r, g, b] = color.unwrap_or([0.8, 0.8, 0.8]);
    let mut m = converter_scene::Material {
        name: props.name.clone().unwrap_or_else(|| "Pieza".into()),
        base_color_factor: [r as f32, g as f32, b as f32, 1.0],
        metallic_factor: 0.0,
        roughness_factor: 0.5,
        ..Default::default()
    };
    if let Some(o) = opacity {
        // Transparente como un acrílico: liso, deja pasar la luz y se ve de los dos lados
        m.transmission_factor = 1.0 - o;
        m.roughness_factor = 0.05;
        m.ior = 1.49;
        m.double_sided = true;
    }
    Some(m)
}

/// Escena con una malla por forma, con su nombre (milímetros, Y arriba).
fn shapes_scene(items: &[(&cad_model::Shape, String)]) -> Result<Scene, String> {
    shapes_scene_with(&items.iter().map(|(s, n)| (*s, n.clone(), None)).collect::<Vec<_>>())
}

/// Como [`shapes_scene`]; las piezas de malla van con sus triángulos (teselar
/// su forma OCCT, una cara por triángulo, tardaba segundos y no cambia nada).
fn shapes_scene_with(items: &[(&cad_model::Shape, String, Option<&cad_model::mesh_bool::MeshData>)]) -> Result<Scene, String> {
    let mut scene = Scene::new();
    for (shape, label, own) in items {
        // Más fino que el del visor: es lo que se imprime o se exporta
        let t = match own {
            Some(m) => mesh_tessellation(m),
            None => shape.tessellate(0.01, 0.1).map_err(|e| e.to_string())?,
        };
        let positions: Vec<[f32; 3]> = t
            .positions
            .iter()
            .map(|p| converter_scene::z_up_to_y_up([p[0] as f32, p[1] as f32, p[2] as f32]))
            .collect();
        let normals: Vec<[f32; 3]> = t
            .normals
            .iter()
            .map(|n| converter_scene::z_up_to_y_up([n[0] as f32, n[1] as f32, n[2] as f32]))
            .collect();
        let mesh = scene.meshes.len();
        scene.meshes.push(SceneMesh {
            name: label.clone(),
            primitives: vec![Primitive {
                attributes: vec![VertexAttribute::Positions(positions), VertexAttribute::Normals(normals)],
                indices: Some(IndexData::U32(t.triangles.iter().flatten().copied().collect())),
                material: None,
            }],
        });
        scene.root_nodes.push(scene.nodes.len());
        scene.nodes.push(Node { name: label.clone(), transform: Transform::identity(), mesh: Some(mesh), skin: None, children: Vec::new() });
    }
    scene.meters_per_unit = 0.001;
    Ok(scene)
}

fn assembly_items_of(doc: &Document, asm: &cad_model::Assembly, shapes: Vec<(u32, cad_model::Shape)>) -> Result<Vec<(cad_model::Shape, String, Option<[f64; 3]>)>, String> {
    let items: Vec<_> = shapes
        .into_iter()
        .filter_map(|(id, shape)| {
            // Las ocultas en el ensamble no se exportan
            let inst = asm.instances.iter().find(|i| i.id == id && !i.hidden)?;
            let color = doc.parts.iter().find(|q| q.part == inst.part).and_then(|q| q.color.as_deref()).and_then(hex_rgb);
            Some((shape, inst.name.clone(), color))
        })
        .collect();
    if items.is_empty() {
        return Err("El ensamble no tiene instancias".into());
    }
    Ok(items)
}

/// Lo que se exporta de la pestaña `tab`: las piezas de un diseño o las instancias de un
/// ensamble en su lugar, con su nombre y su color (sin tocar lo que muestra el visor).
fn tab_export_items(state: &AppState, tab: TabId) -> Result<Vec<(cad_model::Shape, String, Option<[f64; 3]>)>, String> {
    let design = state.cad_tabs.lock().unwrap().get(tab).ok_or("Esa pestaña ya no está")?.kind.is_design();
    if !design {
        let (designs, merged) = merged_assembly(state, tab, 0);
        let tabs = state.cad_tabs.lock().unwrap();
        let doc = tabs.assembly_document(tab, &assembly_part_names(&tabs, &designs, &merged)).ok_or("Esa pestaña ya no está")?;
        let (asm, sol, _) = cad_model::assembly_refs::solve_with(&merged, &doc.assembly.clone().unwrap_or_default());
        let shapes = cad_model::assembly::instance_shapes(&merged, &asm, &sol);
        return assembly_items_of(&doc, &asm, shapes);
    }
    let doc = state.cad_tabs.lock().unwrap().design(tab).cloned().ok_or("Esa pestaña ya no está")?;
    let doc = prepared(state, Some(tab), &doc).unwrap_or(doc);
    let ev = doc.evaluate_with(&mut state.cad_ops.lock().unwrap());
    let numbers = part_numbers(&doc, &ev);
    Ok(ev
        .parts
        .iter()
        .filter(|x| !ev.context.contains(&x.id) && !part_hidden(&doc, x.id))
        .map(|x| {
            let color = doc.parts.iter().find(|q| q.part == x.id).and_then(|q| q.color.as_deref()).and_then(hex_rgb);
            (x.shape.clone(), part_name(&doc, x.id, numbers.get(&x.id).copied().unwrap_or(0)), color)
        })
        .collect())
}

/// Exporta una pestaña cualquiera (`tab`) o, sin ella, las piezas de todos los diseños en un
/// solo archivo (cada una con el nombre de su pestaña delante). STEP o malla, como `cad_export`.
#[tauri::command]
pub async fn cad_export_tabs(app: AppHandle, path: String, format: String, tab: Option<TabId>) -> Result<u64, String> {
    require_occt()?;
    in_background(app, move |state| export_tabs_impl(state, &path, &format, tab)).await
}

/// Árbol de un STEP de ensamble (PLAN_ENSAMBLE EN12): cada pieza una vez, sus copias como
/// ubicaciones y los subensambles anidados, con nombres y colores.
#[derive(Default)]
struct StepTree {
    parts: Vec<(cad_model::Shape, String, Option<[f64; 3]>)>,
    keys: Vec<(cad_model::PartId, Option<[i64; 3]>)>,
    asms: Vec<String>,
    comps: Vec<(usize, cad_model::occt::StepComponent, [[f64; 4]; 3], String)>,
    subs: Vec<(TabId, usize)>,
}

impl StepTree {
    /// Agrega un ensamble (sus instancias en su lugar) y devuelve su número
    fn level(&mut self, state: &AppState, doc: &Document, asm: &cad_model::Assembly, ev: &cad_model::Evaluation, name: String, depth: usize) -> Result<usize, String> {
        use cad_model::occt::StepComponent;
        let idx = self.asms.len();
        self.asms.push(name);
        let (asm, sol, _) = cad_model::assembly_refs::solve_with(ev, asm);
        for inst in asm.instances.iter().filter(|i| !i.suppressed && !i.hidden) {
            let Some((_, pos, rot)) = sol.poses.iter().find(|p| p.0 == inst.id) else { continue };
            let m = cad_model::assembly::instance_matrix(*pos, *rot);
            let (tab, local) = cad_model::split_tab_feature(inst.part.feature);
            let sub = {
                let tabs = state.cad_tabs.lock().unwrap();
                let is_sub = tabs.get(tab).is_some_and(|t| !t.kind.is_design()) && local == cad_model::SUBASSEMBLY_PART.feature && inst.part.index == cad_model::SUBASSEMBLY_PART.index;
                is_sub.then(|| tabs.get(tab).map(|t| t.name.clone()).unwrap_or_default())
            };
            if let Some(sub_name) = sub.filter(|_| depth < MAX_NESTING) {
                let child = match self.subs.iter().find(|s| s.0 == tab) {
                    Some(s) => s.1,
                    None => {
                        let (designs, merged) = merged_assembly(state, tab, depth + 1);
                        let doc2 = {
                            let tabs = state.cad_tabs.lock().unwrap();
                            tabs.assembly_document(tab, &assembly_part_names(&tabs, &designs, &merged)).ok_or("Esa pestaña ya no está")?
                        };
                        let a2 = doc2.assembly.clone().unwrap_or_default();
                        let i = self.level(state, &doc2, &a2, &merged, sub_name, depth + 1)?;
                        self.subs.push((tab, i));
                        i
                    }
                };
                self.comps.push((idx, StepComponent::Assembly(child), m, inst.name.clone()));
                continue;
            }
            let Some(part) = ev.parts.iter().find(|p| p.id == inst.part) else { continue };
            let mirror = inst.mirror.map(|n| n.map(|v| (v * 1e6).round() as i64));
            let k = match self.keys.iter().position(|key| *key == (inst.part, mirror)) {
                Some(k) => k,
                None => {
                    let shape = match inst.mirror {
                        Some(n) => part.shape.mirror([0.0; 3], n).map_err(|e| e.to_string())?,
                        None => part.shape.clone(),
                    };
                    let props = doc.parts.iter().find(|q| q.part == inst.part);
                    let name = props.and_then(|q| q.name.clone()).unwrap_or_else(|| inst.name.clone());
                    let color = props.and_then(|q| q.color.as_deref()).and_then(hex_rgb);
                    self.parts.push((shape, name, color));
                    self.keys.push((inst.part, mirror));
                    self.parts.len() - 1
                }
            };
            self.comps.push((idx, StepComponent::Part(k), m, inst.name.clone()));
        }
        Ok(idx)
    }

    fn write(&self) -> Result<Vec<u8>, String> {
        if self.comps.is_empty() {
            return Err("El ensamble no tiene instancias".into());
        }
        let parts: Vec<_> = self.parts.iter().map(|(s, n, c)| (s, n.as_str(), *c)).collect();
        let asms: Vec<&str> = self.asms.iter().map(String::as_str).collect();
        let comps: Vec<_> = self.comps.iter().map(|(a, c, m, n)| (*a, *c, *m, n.as_str())).collect();
        cad_model::Shape::assembly_to_step(&parts, &asms, &comps).map_err(|e| e.to_string())
    }
}

/// IGES: "iges" con sólidos (CAD modernos), "iges-caras" con caras sueltas (CNC y programas viejos).
fn iges_mode(format: &str) -> Option<bool> {
    match format {
        "iges" | "igs" => Some(true),
        "iges-caras" => Some(false),
        _ => None,
    }
}

fn export_tabs_impl(state: &AppState, path: &str, format: &str, tab: Option<TabId>) -> Result<u64, String> {
    // Un ensamble en STEP: con su árbol
    if matches!(format, "step" | "stp")
        && let Some(t) = tab
        && state.cad_tabs.lock().unwrap().get(t).is_some_and(|x| !x.kind.is_design())
    {
        let (designs, merged) = merged_assembly(state, t, 0);
        let (doc, name) = {
            let tabs = state.cad_tabs.lock().unwrap();
            let doc = tabs.assembly_document(t, &assembly_part_names(&tabs, &designs, &merged)).ok_or("Esa pestaña ya no está")?;
            (doc, tabs.get(t).map(|x| x.name.clone()).unwrap_or_default())
        };
        let mut tree = StepTree::default();
        tree.level(state, &doc, &doc.assembly.clone().unwrap_or_default(), &merged, name, 0)?;
        let bytes = tree.write()?;
        std::fs::write(path, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
        return Ok(bytes.len() as u64);
    }
    let items = match tab {
        Some(t) => tab_export_items(state, t)?,
        None => {
            let designs: Vec<(TabId, String)> = state.cad_tabs.lock().unwrap().tabs.iter().filter(|t| t.kind.is_design()).map(|t| (t.id, t.name.clone())).collect();
            let mut all = Vec::new();
            for (id, name) in designs {
                all.extend(tab_export_items(state, id)?.into_iter().map(|(s, n, c)| (s, format!("{name} · {n}"), c)));
            }
            all
        }
    };
    if items.is_empty() {
        return Err("No hay piezas que exportar".into());
    }
    let p = std::path::Path::new(path);
    if matches!(format, "step" | "stp") {
        let list: Vec<_> = items.iter().map(|(s, n, c)| (s, n.as_str(), *c)).collect();
        let bytes = cad_model::Shape::parts_to_step(&list).map_err(|e| e.to_string())?;
        std::fs::write(p, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    } else if let Some(brep) = iges_mode(format) {
        let list: Vec<_> = items.iter().map(|(s, n, c)| (s, n.as_str(), *c)).collect();
        let bytes = cad_model::Shape::parts_to_iges(&list, brep).map_err(|e| e.to_string())?;
        std::fs::write(p, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    } else {
        let scene = shapes_scene(&items.iter().map(|(s, n, _)| (s, n.clone())).collect::<Vec<_>>())?;
        export_scene(&scene, p, format)?;
    }
    Ok(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
}

/// Exporta el sólido: STEP (exacto) o malla (STL, 3MF, OBJ, PLY, GLB).
#[tauri::command]
pub async fn cad_export(
    app: AppHandle,
    path: String,
    format: String,
    part: Option<cad_model::PartId>,
    assembly: Option<bool>,
    compensate: Option<bool>,
) -> Result<u64, String> {
    require_occt()?;
    in_background(app, move |state| export_impl(state, &path, &format, part, assembly.unwrap_or(false), compensate.unwrap_or(false))).await
}

/// El diseño evaluado otra vez con todo lo hueco compensado para imprimir (agujeros, roscas
/// interiores, tuercas, arandelas, ejes y chaveteros) y la matriz que agranda lo que el material
/// se encoge. El diseño abierto no cambia.
fn compensated_eval(state: &AppState) -> Result<(Document, cad_model::Evaluation, Option<[[f64; 4]; 3]>), String> {
    let mut doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let fab = doc.fabrication.as_mut().ok_or("Elige una impresora y un material para compensar")?;
    fab.compensate_all = true;
    let scale = fab.tolerances().shrink_scale();
    let fitted = prepared(state, None, &doc);
    let ev = fitted.as_ref().unwrap_or(&doc).evaluate();
    if let Some((_, message)) = ev.errors().first() {
        return Err(format!("El diseño compensado no se pudo calcular: {message}"));
    }
    let matrix = scale.iter().any(|s| (s - 1.0).abs() > 1e-12).then(|| [[scale[0], 0.0, 0.0, 0.0], [0.0, scale[1], 0.0, 0.0], [0.0, 0.0, scale[2], 0.0]]);
    Ok((doc, ev, matrix))
}

fn export_impl(state: &AppState, path: &str, format: &str, part: Option<cad_model::PartId>, assembly: bool, compensate: bool) -> Result<u64, String> {
    let p = std::path::Path::new(path);
    let step = matches!(format, "step" | "stp");
    // Con compensación el diseño se evalúa de nuevo; si no, sale de la caché
    let comp = if compensate { Some(compensated_eval(state)?) } else { None };
    let doc_owned;
    let guard;
    let (doc, ev): (&Document, &cad_model::Evaluation) = match &comp {
        Some((d, e, _)) => (d, e),
        None => {
            ensure_committed(state)?;
            doc_owned = state.cad_doc().unwrap_or_default();
            guard = state.cad_cache.lock().unwrap();
            (&doc_owned, &guard.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval)
        }
    };
    let shrink = comp.as_ref().and_then(|c| c.2);
    let fit = |s: &cad_model::Shape| -> Result<cad_model::Shape, String> {
        match shrink {
            Some(m) => s.transform(m).map_err(|e| e.to_string()),
            None => Ok(s.clone()),
        }
    };

    if assembly {
        // El ensamble: cada instancia en su lugar, con su nombre
        let (asm, sol, _) = cad_model::assembly_refs::solve_with(ev, doc.assembly.as_ref().ok_or("El diseño no tiene ensamble")?);
        let shapes = cad_model::assembly::instance_shapes(ev, &asm, &sol);
        let items: Vec<_> = assembly_items_of(doc, &asm, shapes)?
            .into_iter()
            .map(|(s, n, c)| fit(&s).map(|s| (s, n, c)))
            .collect::<Result<_, _>>()?;
        if let Some(brep) = iges_mode(format) {
            // IGES no tiene árbol de ensamble: cada instancia como pieza, en su lugar
            let list: Vec<_> = items.iter().map(|(s, n, c)| (s, n.as_str(), *c)).collect();
            let bytes = cad_model::Shape::parts_to_iges(&list, brep).map_err(|e| e.to_string())?;
            std::fs::write(p, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
        } else if step {
            // STEP con árbol (cada pieza una vez y sus copias como ubicaciones); con la compensación
            // de la impresora (escala sin forma rígida) va pieza por pieza como antes
            let bytes = if shrink.is_none() {
                let mut tree = StepTree::default();
                let root = state.cad_tabs.lock().unwrap().active_tab().map(|t| t.name.clone()).unwrap_or_else(|| "Ensamble".into());
                tree.level(state, doc, doc.assembly.as_ref().ok_or("El diseño no tiene ensamble")?, ev, root, 0)?;
                tree.write()?
            } else {
                let list: Vec<_> = items.iter().map(|(s, n, c)| (s, n.as_str(), *c)).collect();
                cad_model::Shape::parts_to_step(&list).map_err(|e| e.to_string())?
            };
            std::fs::write(p, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
        } else {
            let scene = shapes_scene(&items.iter().map(|(s, n, _)| (s, n.clone())).collect::<Vec<_>>())?;
            export_scene(&scene, p, format)?;
        }
        return Ok(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0));
    }

    // Una pieza sola conserva el nombre del diseño
    let several = ev.parts.len() > 1;
    let selected: Vec<(String, Option<[f64; 3]>, cad_model::Shape)> = ev
        .parts
        .iter()
        .enumerate()
        // Las ocultas no salen, salvo que se pida justo esa
        .filter(|(_, x)| part.map_or(!part_hidden(doc, x.id), |id| id == x.id) && !ev.context.contains(&x.id))
        .map(|(i, x)| {
            let name = if several || part.is_some() { part_name(doc, x.id, i + 1) } else { "Diseño".to_string() };
            let color = doc.parts.iter().find(|q| q.part == x.id).and_then(|q| q.color.as_deref()).and_then(hex_rgb);
            fit(&x.shape).map(|s| (name, color, s))
        })
        .collect::<Result<_, _>>()?;
    if selected.is_empty() {
        return Err(if part.is_some() { "Esa pieza ya no existe" } else { "El diseño todavía no tiene un sólido" }.into());
    }
    if step {
        // Cada pieza como sólido con su nombre y su color (si se eligió)
        let list: Vec<(&cad_model::Shape, &str, Option<[f64; 3]>)> = selected.iter().map(|(n, c, s)| (s, n.as_str(), *c)).collect();
        let bytes = cad_model::Shape::parts_to_step(&list).map_err(|e| e.to_string())?;
        std::fs::write(p, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    } else if let Some(brep) = iges_mode(format) {
        let list: Vec<(&cad_model::Shape, &str, Option<[f64; 3]>)> = selected.iter().map(|(n, c, s)| (s, n.as_str(), *c)).collect();
        let bytes = cad_model::Shape::parts_to_iges(&list, brep).map_err(|e| e.to_string())?;
        std::fs::write(p, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    } else {
        let scene = shapes_scene(&selected.iter().map(|(n, _, s)| (s, n.clone())).collect::<Vec<_>>())?;
        export_scene(&scene, p, format)?;
    }
    Ok(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
}

/// Lo que salió de «Exportar para imprimir».
#[derive(Debug, Clone, Serialize)]
pub struct PrintExport {
    pub bytes: u64,
    /// Avisos para el usuario (lo que quedó fuera y por qué)
    pub notes: Vec<String>,
}

/// Para imprimir: el escaneo o STL original tal cual (con todo su detalle, sin
/// vóxeles) más lo agregado en el diseño, en un solo archivo y sin booleanas:
/// el laminador junta lo que se toca. En 3MF los grabados van como volumen
/// negativo (el laminador los resta); en STL no se puede y quedan fuera.
#[tauri::command]
pub async fn cad_export_print(app: AppHandle, path: String, format: String) -> Result<PrintExport, String> {
    require_occt()?;
    in_background(app, move |state| export_print_impl(state, &path, &format)).await
}

fn export_print_impl(state: &AppState, path: &str, format: &str) -> Result<PrintExport, String> {
    let three = match format {
        "3mf" => true,
        "stl" => false,
        other => return Err(format!("Para imprimir se exporta en STL o 3MF, no en {other}")),
    };
    ensure_committed(state)?;
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    // El escaneo como está (mm, Z arriba como el diseño)
    let skin = with_scan(state, |scan| Ok((scan.mesh.vertices.iter().map(|p| p.map(|c| c as f32)).collect::<Vec<_>>(), scan.mesh.triangles.clone())))
        .map_err(|_| "Para exportar para imprimir hace falta el escaneo o STL elegido en el diseño".to_string())?;
    // (nombre, vértices, triángulos, negativo)
    let mut volumes: Vec<(String, Vec<[f32; 3]>, Vec<[u32; 3]>, bool)> = vec![("Escaneo".into(), skin.0, skin.1, false)];
    let mut notes = Vec::new();
    let mesh = |shape: &cad_model::Shape| -> Result<(Vec<[f32; 3]>, Vec<[u32; 3]>), String> {
        let t = shape.tessellate(0.01, 0.1).map_err(|e| e.to_string())?;
        Ok((t.positions.iter().map(|p| p.map(|c| c as f32)).collect(), t.triangles))
    };
    {
        let cache = state.cad_cache.lock().unwrap();
        let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
        let (mut copies, mut engraved_out) = (0, 0);
        // Los relieves y grabados van por su herramienta: así entran aunque se hayan unido o
        // restado a una copia del escaneo (que no sale, porque el escaneo va tal cual)
        let mut reliefs = 0;
        for f in &doc.features {
            let FeatureKind::Relief(r) = &f.kind else { continue };
            let Some((tool, op)) = ev.tool(f.id) else { continue };
            // Sobre el sólido del diseño ya está en su pieza (salvo que sea pieza nueva)
            if r.target == cad_model::ReliefTarget::Body && op != BodyOp::New {
                continue;
            }
            if r.inward && !three {
                engraved_out += 1;
                continue;
            }
            reliefs += 1;
            let (v, t) = mesh(tool)?;
            let name = if f.name.is_empty() { if r.inward { "Grabado".to_string() } else { "Relieve".to_string() } } else { f.name.clone() };
            volumes.push((name, v, t, r.inward));
        }
        for (i, part) in ev.parts.iter().enumerate() {
            if doc.parts.iter().any(|q| q.part == part.id && q.hidden) || part.is_surface() {
                continue;
            }
            match doc.get(part.id.feature).map(|f| &f.kind) {
                // Copias del escaneo: lo reemplaza el escaneo original
                Some(FeatureKind::ScanBody(_)) => copies += 1,
                // Ya entró como relieve
                Some(FeatureKind::Relief(_)) => {}
                _ => {
                    let (v, t) = mesh(&part.shape)?;
                    volumes.push((part_name(&doc, part.id, i + 1), v, t, false));
                }
            }
        }
        if copies > 0 {
            notes.push(format!(
                "{copies} pieza(s) hechas del escaneo no salen: va el escaneo original con todo su detalle (lo que se les unió que no sea relieve queda fuera)"
            ));
        }
        if engraved_out > 0 {
            notes.push(format!("{engraved_out} grabado(s) no van en STL: para que el laminador los reste, exportar en 3MF"));
        }
        if volumes.len() == 1 && reliefs == 0 {
            notes.push("El diseño no agrega nada al escaneo: sale solo el escaneo".into());
        }
    }
    let p = std::path::Path::new(path);
    if three {
        let list: Vec<converter_3mf::PrintVolume> = volumes
            .iter()
            .map(|(name, v, t, negative)| converter_3mf::PrintVolume { name, positions: v, triangles: t, negative: *negative })
            .collect();
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Diseño".into());
        converter_3mf::export_3mf_volumes(&name, &list, p).map_err(|e| format!("Error exportando 3MF: {e}"))?;
    } else {
        let mut scene = Scene::new();
        for (name, v, t, _) in &volumes {
            let positions: Vec<[f32; 3]> = v.iter().map(|q| converter_scene::z_up_to_y_up(*q)).collect();
            let mesh = scene.meshes.len();
            scene.meshes.push(SceneMesh {
                name: name.clone(),
                primitives: vec![Primitive {
                    attributes: vec![VertexAttribute::Positions(positions)],
                    indices: Some(IndexData::U32(t.iter().flatten().copied().collect())),
                    material: None,
                }],
            });
            scene.root_nodes.push(scene.nodes.len());
            scene.nodes.push(Node { name: name.clone(), transform: Transform::identity(), mesh: Some(mesh), skin: None, children: Vec::new() });
        }
        scene.meters_per_unit = 0.001;
        export_scene(&scene, p, "stl")?;
    }
    Ok(PrintExport { bytes: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0), notes })
}

/// Cuaternión (x, y, z, w) de una matriz de giro.
fn quat_of(m: &[[f64; 3]; 3]) -> [f64; 4] {
    let t = m[0][0] + m[1][1] + m[2][2];
    let q = if t > 0.0 {
        let s = (t + 1.0).sqrt() * 2.0;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, s / 4.0]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [s / 4.0, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[2][1] - m[1][2]) / s]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [(m[0][1] + m[1][0]) / s, s / 4.0, (m[1][2] + m[2][1]) / s, (m[0][2] - m[2][0]) / s]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [(m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, s / 4.0, (m[1][0] - m[0][1]) / s]
    };
    let n = q.iter().map(|x| x * x).sum::<f64>().sqrt().max(1e-12);
    q.map(|x| x / n)
}

/// El ensamble moviendo una unión de `from` a `to` como GLB animado: cada instancia es un nodo
/// con su malla en la pose del primer cuadro y su movimiento (traslación y giro) por cuadro.
#[tauri::command]
pub async fn cad_export_assembly_animation(
    app: AppHandle,
    path: String,
    mate: u32,
    var: cad_model::assembly::SweepVar,
    from: f64,
    to: f64,
    frames: Option<usize>,
    fps: Option<f64>,
    steps: Option<Vec<cad_model::MotionStep>>,
) -> Result<u64, String> {
    require_occt()?;
    in_background(app, move |state| export_assembly_animation_impl(state, &path, mate, var, from, to, frames.unwrap_or(30), fps.unwrap_or(30.0), steps)).await
}

/// Los cuadros de una animación: los pasos dados (o los del ensamble) a `fps`, o una unión de
/// `from` a `to` en `frames` cuadros.
#[allow(clippy::too_many_arguments)]
fn animation_frames(ev: &cad_model::Evaluation, asm: &cad_model::Assembly, mate: u32, var: cad_model::assembly::SweepVar, from: f64, to: f64, frames: usize, fps: f64, steps: Option<Vec<cad_model::MotionStep>>) -> Result<(cad_model::Assembly, Vec<cad_model::AssemblySolution>), String> {
    let (asm, _) = cad_model::assembly_refs::prepared(ev, asm);
    let steps = steps.filter(|s| !s.is_empty());
    let sweep = match steps {
        Some(steps) => cad_model::assembly::sweep_steps(&asm, &steps, fps.clamp(1.0, 120.0))?,
        None => cad_model::assembly::sweep(&asm, mate, var, from, to, frames.clamp(2, 600))?,
    };
    if sweep.len() > 2400 {
        return Err("La animación es demasiado larga (más de 2400 cuadros)".into());
    }
    Ok((asm, sweep))
}

/// Cuadros de la animación para reproducirla en el visor: las poses de cada cuadro.
#[tauri::command]
pub async fn cad_assembly_sweep(app: AppHandle, steps: Vec<cad_model::MotionStep>, fps: Option<f64>) -> Result<Vec<Vec<(u32, [f64; 3], [f64; 3])>>, String> {
    in_background(app, move |state| assembly_sweep_impl(state, steps, fps)).await
}

type FramePoses = Vec<Vec<(u32, [f64; 3], [f64; 3])>>;

fn assembly_sweep_impl(state: &AppState, steps: Vec<cad_model::MotionStep>, fps: Option<f64>) -> Result<FramePoses, String> {
    {
        let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
        let asm = doc.assembly.clone().ok_or("El diseño no tiene ensamble")?;
        ensure_committed(state)?;
        let cache = state.cad_cache.lock().unwrap();
        let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
        let (_, frames) = animation_frames(ev, &asm, 0, cad_model::assembly::SweepVar::Angle, 0.0, 0.0, 2, fps.unwrap_or(30.0), Some(steps))?;
        Ok(frames.into_iter().map(|f| f.poses).collect())
    }
}

/// Primer cuadro del recorrido de una unión en que dos piezas chocan (PLAN_ENSAMBLE EN7):
/// (cuadro, valor de la unión, instancia, instancia, volumen en mm³), o nada si no chocan.
#[tauri::command]
pub async fn cad_assembly_first_clash(app: AppHandle, mate: u32, var: cad_model::assembly::SweepVar, from: f64, to: f64, frames: Option<usize>) -> Result<Option<(usize, f64, u32, u32, f64)>, String> {
    in_background(app, move |state| assembly_first_clash_impl(state, mate, var, from, to, frames)).await
}

type Clash = Option<(usize, f64, u32, u32, f64)>;

fn assembly_first_clash_impl(state: &AppState, mate: u32, var: cad_model::assembly::SweepVar, from: f64, to: f64, frames: Option<usize>) -> Result<Clash, String> {
    {
        let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
        let asm = doc.assembly.clone().ok_or("El diseño no tiene ensamble")?;
        ensure_committed(state)?;
        let cache = state.cad_cache.lock().unwrap();
        let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
        let (asm, _) = cad_model::assembly_refs::prepared(ev, &asm);
        cad_model::assembly::first_clash(ev, &asm, mate, var, from, to, frames.unwrap_or(24).clamp(2, 240))
    }
}

#[allow(clippy::too_many_arguments)]
fn export_assembly_animation_impl(state: &AppState, path: &str, mate: u32, var: cad_model::assembly::SweepVar, from: f64, to: f64, frames: usize, fps: f64, steps: Option<Vec<cad_model::MotionStep>>) -> Result<u64, String> {
    let doc = state.cad_doc().ok_or("No hay un diseño abierto")?;
    let asm = doc.assembly.clone().ok_or("El diseño no tiene ensamble")?;
    ensure_committed(state)?;
    let cache = state.cad_cache.lock().unwrap();
    let ev = &cache.as_ref().ok_or("El diseño todavía no tiene un sólido")?.eval;
    let (asm, sweep) = animation_frames(ev, &asm, mate, var, from, to, frames, fps, steps.clone())?;
    let shapes = cad_model::assembly::instance_shapes(ev, &asm, &sweep[0]);
    let ids: Vec<u32> = shapes.iter().map(|(id, _)| *id).collect();
    let items = assembly_items_of(&doc, &asm, shapes)?;
    let mut scene = shapes_scene(&items.iter().map(|(s, n, _)| (s, n.clone())).collect::<Vec<_>>())?;
    let times: Vec<f32> = (0..sweep.len()).map(|k| (k as f64 / fps.max(1.0)) as f32).collect();
    let pose = |k: usize, id: u32| sweep[k].poses.iter().find(|p| p.0 == id).map(|p| (p.1, cad_model::assembly::rotation_matrix(p.2)));
    let mut channels = Vec::new();
    for (node, id) in ids.iter().enumerate() {
        let Some((t0, r0)) = pose(0, *id) else { continue };
        let (mut moves, mut turns) = (Vec::new(), Vec::new());
        for k in 0..sweep.len() {
            let Some((tk, rk)) = pose(k, *id) else { continue };
            // Movimiento respecto del primer cuadro: x' = Rk·R0ᵀ·(x − t0) + tk
            let d: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|c| rk[i][c] * r0[j][c]).sum()));
            let t: [f64; 3] = std::array::from_fn(|i| tk[i] - (0..3).map(|j| d[i][j] * t0[j]).sum::<f64>());
            let q = quat_of(&d);
            // Z arriba → Y arriba, como la geometría
            let tv = converter_scene::z_up_to_y_up([t[0] as f32, t[1] as f32, t[2] as f32]);
            let qv = converter_scene::z_up_to_y_up([q[0] as f32, q[1] as f32, q[2] as f32]);
            moves.push(tv);
            turns.push([qv[0], qv[1], qv[2], q[3] as f32]);
        }
        channels.push(AnimChannel { node, interpolation: Interpolation::Linear, times: times.clone(), values: KeyframeValues::Translation(moves) });
        channels.push(AnimChannel { node, interpolation: Interpolation::Linear, times: times.clone(), values: KeyframeValues::Rotation(turns) });
    }
    let name = if steps.as_ref().is_some_and(|s| !s.is_empty()) {
        "Pasos".to_string()
    } else {
        asm.mates.iter().find(|m| m.id == mate).map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Unión".into())
    };
    scene.animations.push(Animation { name, channels });
    let p = std::path::Path::new(path);
    export_scene(&scene, p, "glb")?;
    Ok(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
}

/// Malla del diseño a un archivo según el formato.
pub(crate) fn export_scene(scene: &Scene, p: &std::path::Path, format: &str) -> Result<(), String> {
    match format {
        "stl" => converter_stl::export_stl(scene, p).map_err(|e| format!("Error exportando STL: {e:?}")),
        "3mf" => converter_3mf::export_3mf(scene, p).map_err(|e| format!("Error exportando 3MF: {e}")),
        "obj" => converter_obj::export_obj(scene, p).map_err(|e| format!("Error exportando OBJ: {e:?}")),
        "ply" => converter_ply::export_ply(scene, p).map_err(|e| format!("Error exportando PLY: {e}")),
        "glb" => converter_gltf_io::export_glb(scene, p, &Default::default()).map_err(|e| format!("Error exportando GLB: {e}")),
        other => Err(format!("Formato no soportado para el diseño: {other}")),
    }
}

/// IGES por el contenido: líneas de 80 columnas y la sección de inicio (S) en la 73.
pub(crate) fn looks_like_iges(data: &[u8]) -> bool {
    let first = data.split(|&b| b == b'\n').next().unwrap_or_default();
    let first = first.strip_suffix(b"\r").unwrap_or(first);
    first.len() >= 73 && matches!(first[72], b'S' | b'G') && first[73..].iter().all(|c| c.is_ascii_digit() || *c == b' ')
}

/// Agrega un STEP o un IGES como operación (unir, restar o intersecar). El
/// formato se reconoce por el contenido.
#[tauri::command]
pub async fn cad_import_step(app: AppHandle, path: String, op: Option<BodyOp>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| {
        let data = std::fs::read(&path).map_err(|e| format!("No se pudo leer {path}: {e}"))?;
        // Validar antes de meterlo al documento
        // Con el nombre de cada sólido que trae el archivo (sin ellos, «Pieza n»)
        let (format, names) = if looks_like_iges(&data) {
            let (shape, _, names) = cad_model::Shape::from_iges_named(&data).map_err(|e| e.to_string())?;
            if shape.face_count() == 0 {
                return Err("Este IGES es un dibujo (solo curvas, sin caras): ábrelo dentro de un sketch con «Importar DXF, DWG o IGES…»".into());
            }
            (ImportFormat::Iges, names)
        } else {
            cad_model::Shape::from_step(&data).map_err(|e| e.to_string())?;
            (ImportFormat::Step, cad_model::Shape::step_solid_names(&data).unwrap_or_default())
        };
        let names = if names.iter().any(|n| !n.is_empty()) { names } else { Vec::new() };
        *state.cad_preview.lock().unwrap() = None;
        state.with_cad_doc(|doc| {
            let id = doc.add(FeatureKind::Import { format, data, op: op.unwrap_or_default(), names });
            if let Some(name) = std::path::Path::new(&path).file_stem() {
                doc.get_mut(id).unwrap().name = name.to_string_lossy().into_owned();
            }
        })?;
        evaluate(state)
    })
    .await
}

/// Curva de un dibujo IGES para un sketch (las mismas formas que un DXF).
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DrawingCurve {
    Line { a: [f64; 2], b: [f64; 2] },
    Circle { c: [f64; 2], r: f64 },
    Arc { c: [f64; 2], a: [f64; 2], b: [f64; 2] },
    Ellipse {
        c: [f64; 2],
        major: [f64; 2],
        minor: [f64; 2],
        #[serde(skip_serializing_if = "Option::is_none")]
        start: Option<[f64; 2]>,
        #[serde(skip_serializing_if = "Option::is_none")]
        end: Option<[f64; 2]>,
    },
    Bspline { poles: Vec<[f64; 2]>, degree: usize, knots: Vec<f64>, #[serde(skip_serializing_if = "Option::is_none")] weights: Option<Vec<f64>> },
}

/// Las curvas de un IGES vistas desde arriba, para meterlas en un sketch. Si
/// trae caras, sus aristas.
pub fn iges_drawing(data: &[u8]) -> Result<Vec<DrawingCurve>, String> {
    if !looks_like_iges(data) {
        return Err("No parece un IGES".into());
    }
    let (shape, _) = cad_model::Shape::from_iges(data).map_err(|e| e.to_string())?;
    let curves = shape.curves_2d().map_err(|e| e.to_string())?;
    if curves.is_empty() {
        return Err("El IGES no tiene curvas".into());
    }
    use cad_model::occt::Curve2d;
    // Vistas desde arriba, las aristas de abajo y de arriba de un sólido caen juntas: una sola vez
    let key = |c: &Curve2d| -> Option<Vec<i64>> {
        let q = |v: f64| (v * 1e6).round() as i64;
        let pt = |p: [f64; 2]| (q(p[0]), q(p[1]));
        Some(match c {
            Curve2d::Line { a, b } => {
                let (a, b) = (pt(*a).min(pt(*b)), pt(*a).max(pt(*b)));
                vec![0, a.0, a.1, b.0, b.1]
            }
            Curve2d::Circle { c, r } => vec![1, q(c[0]), q(c[1]), q(*r)],
            Curve2d::Arc { c, a, b } => vec![2, q(c[0]), q(c[1]), q(a[0]), q(a[1]), q(b[0]), q(b[1])],
            _ => return None,
        })
    };
    let mut seen = std::collections::HashSet::new();
    let curves: Vec<Curve2d> = curves.into_iter().filter(|c| key(c).is_none_or(|k| seen.insert(k))).collect();
    Ok(curves
        .into_iter()
        .map(|c| match c {
            Curve2d::Line { a, b } => DrawingCurve::Line { a, b },
            Curve2d::Circle { c, r } => DrawingCurve::Circle { c, r },
            Curve2d::Arc { c, a, b } => DrawingCurve::Arc { c, a, b },
            Curve2d::Ellipse { c, major, minor, arc } => DrawingCurve::Ellipse { c, major, minor, start: arc.map(|x| x.0), end: arc.map(|x| x.1) },
            Curve2d::BSpline { degree, poles, weights, knots } => {
                let weights = weights.iter().any(|w| (w - 1.0).abs() > 1e-12).then_some(weights);
                DrawingCurve::Bspline { poles, degree, knots, weights }
            }
        })
        .collect())
}

/// El IGES viaja crudo en el cuerpo; devuelve sus curvas para un sketch.
#[tauri::command]
pub async fn cad_iges_drawing(request: tauri::ipc::Request<'_>) -> Result<Vec<DrawingCurve>, String> {
    require_occt()?;
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Falta el IGES".to_string());
    };
    let bytes = bytes.clone();
    tauri::async_runtime::spawn_blocking(move || iges_drawing(&bytes)).await.map_err(|e| e.to_string())?
}

/// Suelda los vértices repetidos por cara (el teselado parte las aristas
/// vivas para las normales) y promedia las normales, como un STL importado:
/// para Reparar y Fabricar la malla tiene que quedar cerrada.
fn weld_scene(scene: &mut Scene) {
    for mesh in &mut scene.meshes {
        for prim in &mut mesh.primitives {
            let Some(positions) = prim.attributes.iter().find_map(|a| match a {
                VertexAttribute::Positions(p) => Some(p.clone()),
                _ => None,
            }) else {
                continue;
            };
            let Some(IndexData::U32(indices)) = &prim.indices else { continue };
            let mut index: HashMap<[u32; 3], u32> = HashMap::new();
            let mut welded: Vec<[f32; 3]> = Vec::new();
            let remap: Vec<u32> = positions
                .iter()
                .map(|p| {
                    *index.entry(p.map(f32::to_bits)).or_insert_with(|| {
                        welded.push(*p);
                        (welded.len() - 1) as u32
                    })
                })
                .collect();
            let indices: Vec<u32> = indices.iter().map(|&i| remap[i as usize]).collect();
            let mut normals = vec![[0.0f32; 3]; welded.len()];
            for t in indices.chunks_exact(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| welded[i as usize]);
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                // Producto vectorial sin normalizar: pesa por el área
                let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                for &i in t {
                    for k in 0..3 {
                        normals[i as usize][k] += n[k];
                    }
                }
            }
            for n in &mut normals {
                let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if len > 1e-12 {
                    *n = n.map(|x| x / len);
                }
            }
            prim.attributes = vec![VertexAttribute::Positions(welded), VertexAttribute::Normals(normals)];
            prim.indices = Some(IndexData::U32(indices));
        }
    }
}

/// Resultado de `cad_part_to_model`
#[derive(Serialize)]
pub struct PartModel {
    /// Se cargó una malla nueva (`false`: la pieza no cambió desde `known`)
    pub changed: bool,
    /// Huella de la malla de la pieza (texto: un u64 no entra entero en JS)
    pub hash: String,
    pub info: Option<MeshInfo>,
}

/// La malla de una pieza del diseño pasa a ser el modelo del objeto activo.
/// `studio` es la pestaña de la pieza (falta = la 0, la de los proyectos de
/// antes). `known` es la huella de la última vez: si la pieza no cambió no hace nada.
/// El esqueleto del objeto se conserva (como al importar un modelo sin rig);
/// lo demás derivado de la malla se descarta y lo rehace la interfaz.
#[tauri::command]
pub async fn cad_part_to_model(
    app: AppHandle,
    part: cad_model::PartId,
    studio: Option<TabId>,
    known: Option<String>,
    on_progress: Channel<Progress>,
) -> Result<PartModel, String> {
    require_occt()?;
    in_background(app, move |state| part_to_model_impl(state, part, studio.unwrap_or(0), known, &on_progress)).await
}

pub(crate) fn part_to_model_impl(
    state: &AppState,
    part: cad_model::PartId,
    studio: TabId,
    known: Option<String>,
    progress: &Channel<Progress>,
) -> Result<PartModel, String> {
    let mut scene = tab_parts_scene(state, Some(studio), "Pieza", Some(part))?;
    weld_scene(&mut scene);
    let hash = format!("{:016x}", scene_hash(&scene));
    if known.as_deref() == Some(hash.as_str()) && state.mesh.is_loaded() {
        return Ok(PartModel { changed: false, hash, info: None });
    }
    let name = scene.meshes.first().map(|m| m.name.clone()).unwrap_or_else(|| "Pieza".into());
    let info = load_scene(scene, name, "CAD".into(), progress, state)?;
    Ok(PartModel { changed: true, hash, info: Some(info) })
}

// ═══════════════════════════════════════════════════════════════════════════
// ESCANEO → CAD
// ═══════════════════════════════════════════════════════════════════════════

fn scene_hash(scene: &Scene) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for prim in scene.world_primitives() {
        prim.positions.len().hash(&mut h);
        for p in &prim.positions {
            for v in p {
                v.to_bits().hash(&mut h);
            }
        }
    }
    h.finish()
}

/// Corre `f` con la malla del escaneo lista para escaneo → CAD (Z arriba, mm):
/// el objeto elegido con `cad_scan_use` (guardado o activo) o, si no hay, el
/// activo. Se prepara una vez y queda en caché mientras no cambie.
fn with_scan<T>(state: &AppState, f: impl FnOnce(&ScanCache) -> Result<T, String>) -> Result<T, String> {
    let object = *state.cad_scan_object.lock().unwrap();
    let stored = object.and_then(|id| crate::project::stored_object_hash(state, id).map(|h| (id, h)));
    let hash = match stored {
        // Otro número que el de una escena activa con la misma huella
        Some((id, h)) => h ^ id.rotate_left(32) ^ 0x5ca1,
        None => scene_hash(state.scene.lock().unwrap().as_ref().ok_or("No hay un modelo cargado para tomar medidas")?),
    };
    let mut cache = state.cad_scan.lock().unwrap();
    if cache.as_ref().is_none_or(|c| c.scene_hash != hash) {
        let scene = match stored {
            Some((id, _)) => crate::project::stored_object_scene(state, id).ok_or("El escaneo elegido ya no está")??,
            None => state.scene.lock().unwrap().clone().ok_or("No hay un modelo cargado para tomar medidas")?,
        };
        let mm = scene.meters_per_unit * 1000.0;
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        for prim in scene.world_primitives_z_up() {
            let base = vertices.len() as u32;
            vertices.extend(prim.positions.iter().map(|p| [p[0] as f64 * mm, p[1] as f64 * mm, p[2] as f64 * mm]));
            triangles.extend(prim.triangles.iter().map(|t| t.map(|i| i + base)));
        }
        *cache = Some(ScanCache { scene_hash: hash, mesh: ScanMesh::new(&vertices, &triangles), mm_per_unit: mm, fits: Mutex::default(), paths: Mutex::default(), zones: Mutex::default(), bodies: Mutex::default() });
    }
    f(cache.as_ref().unwrap())
}

/// Qué objeto de la escena es el escaneo (`None`: el activo).
#[tauri::command]
pub fn cad_scan_use(object: Option<u64>, state: tauri::State<'_, AppState>) {
    *state.cad_scan_object.lock().unwrap() = object;
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ScanPickOptions {
    pub angle_threshold: Option<f64>,
    pub tolerance: Option<f64>,
    /// Simplificación de contornos (mm)
    pub outline_tolerance: Option<f64>,
}

impl ScanPickOptions {
    fn pick(&self) -> PickOptions {
        let d = PickOptions::default();
        PickOptions { angle_threshold: self.angle_threshold.unwrap_or(d.angle_threshold), tolerance: self.tolerance, ..d }
    }

    fn outline(&self, mesh: &ScanMesh) -> OutlineOptions {
        OutlineOptions { tolerance: self.outline_tolerance.unwrap_or(mesh.diagonal() * 0.002), ..Default::default() }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScanPick {
    Plane {
        #[serde(flatten)]
        pick: PlanePick,
        /// Espesor del material bajo la zona, si se pudo medir
        depth: Option<f64>,
    },
    Cylinder {
        #[serde(flatten)]
        pick: CylinderPick,
    },
    Cone {
        #[serde(flatten)]
        pick: cad_scan::ConePick,
    },
    Torus {
        #[serde(flatten)]
        pick: cad_scan::TorusPick,
    },
}

/// Elige una zona del modelo con un clic (`triangle` = índice del triángulo en
/// la malla del visor) y le ajusta un plano o un cilindro.
#[tauri::command]
pub async fn cad_scan_pick(app: AppHandle, kind: String, triangle: u32, options: Option<ScanPickOptions>) -> Result<ScanPick, String> {
    in_background(app, move |state| scan_pick_impl(state, &kind, triangle, options.unwrap_or_default())).await
}

fn scan_pick_impl(state: &AppState, kind: &str, triangle: u32, options: ScanPickOptions) -> Result<ScanPick, String> {
    {
        with_scan(state, |scan| match kind {
            "plane" => {
                let pick = cad_scan::pick_plane(&scan.mesh, triangle, &options.pick()).map_err(|e| e.to_string())?;
                let depth = pick.depth(&scan.mesh);
                Ok(ScanPick::Plane { pick, depth })
            }
            "cylinder" => {
                let pick = cad_scan::pick_cylinder(&scan.mesh, triangle, &options.pick()).map_err(|e| e.to_string())?;
                Ok(ScanPick::Cylinder { pick })
            }
            "cone" => Ok(ScanPick::Cone { pick: cad_scan::pick_cone(&scan.mesh, triangle, &options.pick()).map_err(|e| e.to_string())? }),
            "torus" => Ok(ScanPick::Torus { pick: cad_scan::pick_torus(&scan.mesh, triangle, &options.pick()).map_err(|e| e.to_string())? }),
            other => Err(format!("Tipo de zona desconocido: {other}")),
        })
    }
}

/// Detecta todas las zonas planas, cilíndricas y esféricas del modelo.
#[tauri::command]
pub async fn cad_scan_detect(app: AppHandle, options: Option<ScanPickOptions>) -> Result<Vec<Detection>, String> {
    in_background(app, move |state| scan_detect_impl(state, options.unwrap_or_default())).await
}

fn scan_detect_impl(state: &AppState, options: ScanPickOptions) -> Result<Vec<Detection>, String> {
    {
        with_scan(state, |scan| {
            let d = DetectOptions::default();
            let opts = DetectOptions {
                angle_threshold: options.angle_threshold.unwrap_or(d.angle_threshold),
                tolerance: options.tolerance,
                ..d
            };
            Ok(cad_scan::detect_all(&scan.mesh, &opts))
        })
    }
}

/// Corte del modelo por un plano (coordenadas del plano, mm).
#[tauri::command]
pub async fn cad_scan_slice(app: AppHandle, plane: Plane) -> Result<Vec<Section>, String> {
    in_background(app, move |state| with_scan(state, |scan| Ok(cad_scan::slice(&scan.mesh, &plane)))).await
}

/// Corte del escaneo por el plano de un sketch: las polilíneas (guía y
/// anclajes) y el contorno ya pasado a sketch (líneas y círculos reconocidos,
/// con paralelas y perpendiculares) para «Usar el corte».
#[derive(Debug, Clone, Serialize)]
pub struct ScanOutline {
    pub sections: Vec<Section>,
    pub sketch: Sketch,
}

#[tauri::command]
pub async fn cad_scan_outline(app: AppHandle, plane: Plane) -> Result<ScanOutline, String> {
    in_background(app, move |state| scan_outline_impl(state, &plane)).await
}

fn scan_outline_impl(state: &AppState, plane: &Plane) -> Result<ScanOutline, String> {
    with_scan(state, |scan| {
        let sections = cad_scan::slice(&scan.mesh, plane);
        let loops: Vec<Vec<[f64; 2]>> = sections.iter().filter(|s| s.closed).map(|s| s.points.clone()).collect();
        let sketch = cad_scan::outline_sketch(&loops, &ScanPickOptions::default().outline(&scan.mesh));
        Ok(ScanOutline { sections, sketch })
    })
}

/// Qué agregar al diseño desde el escaneo.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScanFeature {
    /// Sketch con el contorno de una zona plana y, si `extrude`, su extrusión
    /// hacia adentro con la profundidad medida (o `depth`).
    PlaneOutline { triangle: u32, extrude: bool, depth: Option<f64>, op: Option<BodyOp> },
    /// Cilindro ajustado: agujero (resta) o tetón (une).
    Cylinder { triangle: u32 },
    /// Cono (tronco) ajustado: macizo (une) o hueco (resta).
    Cone { triangle: u32 },
    /// Toro ajustado.
    Torus { triangle: u32 },
    /// Sketch con el corte del modelo por un plano.
    Slice { plane: Plane },
    /// Plano de referencia (sketch vacío) sobre una zona plana.
    WorkPlane { triangle: u32 },
    /// Referencias ligadas al escaneo (lo siguen si se mueve o se repara):
    /// plano de la zona plana, plano por tres puntos, eje del cilindro y un
    /// punto de la superficie. `at` = el punto del clic (mm).
    RefPlane { triangle: u32, at: P3 },
    /// Eje por la normal de la piel en el punto (para apoyar piezas ahí)
    RefNormal { triangle: u32, at: P3 },
    /// Plano para dibujar sobre la piel en el punto («Sketch aquí»)
    RefSurface { triangle: u32, at: P3 },
    RefPlanePoints { points: Vec<(u32, P3)> },
    RefAxis { triangle: u32, at: P3 },
    RefPoint { triangle: u32, at: P3 },
    /// Superficie libre ajustada a la zona suave del clic (`close`: cara plana del escaneo contra la que cerrar el sólido)
    FreeSurface { triangle: u32, at: P3, angle: f64, thickness: f64, close: Option<(u32, P3)> },
    /// Curva por el camino más corto sobre la piel entre los puntos tocados
    PathCurve { points: Vec<(u32, P3)>, closed: bool },
}

/// Si el escaneo elegido tiene fallas que impiden usarlo como sólido en el
/// diseño (el motivo), o `None` si está sano.
#[tauri::command]
pub async fn cad_scan_faults(app: AppHandle) -> Result<Option<String>, String> {
    in_background(app, move |state| with_scan(state, |scan| Ok(scan_mesh_faults(scan)))).await
}

/// Dónde caen sobre el escaneo unos puntos (mm): el lugar de la piel más
/// cercano a cada uno, como lo guardan las referencias del escaneo.
#[tauri::command]
pub async fn cad_scan_seeds_near(app: AppHandle, points: Vec<P3>) -> Result<Vec<Option<cad_model::ScanSeed>>, String> {
    in_background(app, move |state| {
        with_scan(state, |scan| Ok(points.iter().map(|p| scan.mesh.closest(*p).and_then(|(t, _)| scan.mesh.seed(t, *p))).collect()))
    })
    .await
}

/// Toques del pincel sobre el escaneo (triángulo y punto en mm de cada uno).
#[tauri::command]
pub async fn cad_scan_dabs(app: AppHandle, points: Vec<(u32, P3)>) -> Result<Vec<cad_model::ScanDab>, String> {
    in_background(app, move |state| {
        with_scan(state, |scan| Ok(points.iter().filter_map(|(t, at)| scan.mesh.dab(*t, *at)).collect()))
    })
    .await
}

/// Molde de dos mitades alrededor del escaneo (ver [`cad_scan::add_mold`]).
#[tauri::command]
pub async fn cad_scan_mold(app: AppHandle, options: cad_scan::MoldOptions) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| scan_mold_impl(state, options)).await
}

fn scan_mold_impl(state: &AppState, o: cad_scan::MoldOptions) -> Result<CadResult, String> {
    let (lo, hi) = with_scan(state, |scan| Ok((scan.mesh.bbox_min, scan.mesh.bbox_max)))?;
    *state.cad_preview.lock().unwrap() = None;
    state.with_cad_doc(|doc| cad_scan::add_mold(doc, lo, hi, &o))??;
    evaluate(state)
}

/// Revolución del perfil del escaneo cortado por un plano que contiene el eje
/// (`origin`, `direction`): para piezas torneadas.
#[tauri::command]
pub async fn cad_scan_turned(app: AppHandle, origin: P3, direction: P3, op: Option<BodyOp>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| scan_turned_impl(state, origin, direction, op.unwrap_or(BodyOp::New))).await
}

fn scan_turned_impl(state: &AppState, origin: P3, direction: P3, op: BodyOp) -> Result<CadResult, String> {
    *state.cad_preview.lock().unwrap() = None;
    with_scan(state, |scan| {
        state.with_cad_doc(|doc| cad_scan::add_turned(doc, &scan.mesh, origin, direction, &ScanPickOptions::default().outline(&scan.mesh), op).map(|_| ()))?
    })?;
    evaluate(state)
}

/// Recubrimiento por `count` cortes paralelos, perpendiculares a `direction`.
#[tauri::command]
pub async fn cad_scan_skin(app: AppHandle, direction: P3, count: usize, ruled: Option<bool>, op: Option<BodyOp>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| scan_skin_impl(state, direction, count, ruled.unwrap_or(false), op.unwrap_or(BodyOp::New))).await
}

fn scan_skin_impl(state: &AppState, direction: P3, count: usize, ruled: bool, op: BodyOp) -> Result<CadResult, String> {
    *state.cad_preview.lock().unwrap() = None;
    with_scan(state, |scan| {
        state.with_cad_doc(|doc| cad_scan::add_skin(doc, &scan.mesh, direction, count, &ScanPickOptions::default().outline(&scan.mesh), ruled, op).map(|_| ()))?
    })?;
    evaluate(state)
}

/// Árbol de operaciones propuesto para reconstruir el escaneo (base, agujeros, tetones…).
#[tauri::command]
pub async fn cad_scan_propose(app: AppHandle, options: Option<ScanPickOptions>) -> Result<cad_scan::Proposal, String> {
    in_background(app, move |state| scan_propose_impl(state, options.unwrap_or_default())).await
}

fn scan_propose_impl(state: &AppState, options: ScanPickOptions) -> Result<cad_scan::Proposal, String> {
    with_scan(state, |scan| Ok(cad_scan::propose(&scan.mesh, &options.pick(), &options.outline(&scan.mesh))))
}

/// Agrega al diseño las operaciones de los pasos elegidos de la propuesta.
#[tauri::command]
pub async fn cad_scan_apply(app: AppHandle, steps: Vec<u32>, options: Option<ScanPickOptions>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| scan_apply_impl(state, steps, options.unwrap_or_default())).await
}

fn scan_apply_impl(state: &AppState, steps: Vec<u32>, options: ScanPickOptions) -> Result<CadResult, String> {
    *state.cad_preview.lock().unwrap() = None;
    with_scan(state, |scan| {
        state.with_cad_doc(|doc| cad_scan::apply_proposal(doc, &scan.mesh, &options.pick(), &options.outline(&scan.mesh), &steps).map(|_| ()))?
    })?;
    evaluate(state)
}

/// Convierte lo elegido en el escaneo en operaciones del diseño.
#[tauri::command]
pub async fn cad_scan_add(app: AppHandle, feature: ScanFeature, options: Option<ScanPickOptions>) -> Result<CadResult, String> {
    require_occt()?;
    in_background(app, move |state| scan_add_impl(state, feature, options.unwrap_or_default())).await
}

fn scan_add_impl(state: &AppState, feature: ScanFeature, options: ScanPickOptions) -> Result<CadResult, String> {
    {
        let kinds: Vec<(FeatureKind, Option<String>)> = with_scan(state, |scan| {
            let mesh = &scan.mesh;
            Ok(match &feature {
                ScanFeature::PlaneOutline { triangle, extrude, depth, op } => {
                    let pick = cad_scan::pick_plane(mesh, *triangle, &options.pick()).map_err(|e| e.to_string())?;
                    let mut v = vec![(pick.sketch_feature(&options.outline(mesh)), Some("Contorno escaneado".to_string()))];
                    if *extrude {
                        let d = depth.or_else(|| pick.depth(mesh)).ok_or("No se pudo medir la profundidad: indicarla a mano")?;
                        // El id del sketch se completa al agregar
                        v.push((cad_scan::extrude_into(cad_model::FeatureId(u32::MAX), d, op.unwrap_or_default()), None));
                    }
                    v
                }
                ScanFeature::Cylinder { triangle } => {
                    let pick = cad_scan::pick_cylinder(mesh, *triangle, &options.pick()).map_err(|e| e.to_string())?;
                    let name = if pick.hole { "Agujero escaneado" } else { "Cilindro escaneado" };
                    vec![(pick.feature(), Some(name.to_string()))]
                }
                ScanFeature::Cone { triangle } => {
                    let pick = cad_scan::pick_cone(mesh, *triangle, &options.pick()).map_err(|e| e.to_string())?;
                    let name = if pick.hole { "Cono hueco escaneado" } else { "Cono escaneado" };
                    vec![(pick.feature(), Some(name.to_string()))]
                }
                ScanFeature::Torus { triangle } => {
                    let pick = cad_scan::pick_torus(mesh, *triangle, &options.pick()).map_err(|e| e.to_string())?;
                    vec![(pick.feature(), Some("Toro escaneado".to_string()))]
                }
                ScanFeature::Slice { plane } => {
                    let loops: Vec<Vec<[f64; 2]>> =
                        cad_scan::slice(mesh, plane).into_iter().filter(|s| s.closed).map(|s| s.points).collect();
                    if loops.is_empty() {
                        return Err("El plano no corta el modelo en contornos cerrados".into());
                    }
                    let sketch = cad_scan::outline_sketch(&loops, &options.outline(mesh));
                    vec![(
                        FeatureKind::Sketch { plane: PlaneSpec::Custom { plane: *plane }, offset: 0.0, sketch },
                        Some("Corte escaneado".to_string()),
                    )]
                }
                ScanFeature::RefPlane { triangle, at }
                | ScanFeature::RefAxis { triangle, at }
                | ScanFeature::RefNormal { triangle, at }
                | ScanFeature::RefSurface { triangle, at }
                | ScanFeature::RefPoint { triangle, at } => {
                    let seed = mesh.seed(*triangle, *at).ok_or("Ese lugar no es del escaneo")?;
                    let (fit, name) = match &feature {
                        ScanFeature::RefPlane { .. } => (cad_model::ScanFit::Zone { seed }, "Plano del escaneo"),
                        ScanFeature::RefAxis { .. } => (cad_model::ScanFit::Cylinder { seed }, "Eje del escaneo"),
                        ScanFeature::RefNormal { .. } => (cad_model::ScanFit::Normal { seed }, "Normal de la piel"),
                        ScanFeature::RefSurface { .. } => (cad_model::ScanFit::Surface { seed }, "Plano en la pieza"),
                        _ => (cad_model::ScanFit::Point { seed }, "Punto del escaneo"),
                    };
                    let geom = cad_scan::fit_reference(mesh, &fit, &options.pick()).map_err(|e| e.to_string())?;
                    vec![(scan_reference(fit, geom), Some(name.to_string()))]
                }
                ScanFeature::RefPlanePoints { points } => {
                    let seeds: Vec<_> = points.iter().filter_map(|(t, at)| mesh.seed(*t, *at)).collect();
                    let seeds: [cad_model::ScanSeed; 3] = seeds.try_into().map_err(|_| "Hacen falta tres puntos del escaneo")?;
                    let fit = cad_model::ScanFit::Points { seeds };
                    let geom = cad_scan::fit_reference(mesh, &fit, &options.pick()).map_err(|e| e.to_string())?;
                    vec![(scan_reference(fit, geom), Some("Plano del escaneo".to_string()))]
                }
                ScanFeature::FreeSurface { triangle, at, angle, thickness, close } => {
                    let seed = mesh.seed(*triangle, *at).ok_or("Ese lugar no es del escaneo")?;
                    let mut zone = mesh.free_zone(*triangle, *angle, 150).ok_or("La zona no tiene un borde cerrado: elegir una zona suave rodeada de aristas vivas o del borde del escaneo")?;
                    zone.fit_surface(mesh).ok_or("No se pudo ajustar una superficie a esa zona")?;
                    let close_seed = close.as_ref().and_then(|(t, a)| mesh.seed(*t, *a));
                    let close_plane = match &close_seed {
                        Some(sd) => Some(cad_scan::pick_plane(mesh, sd.triangle, &options.pick()).map_err(|e| e.to_string())?.plane),
                        None => None,
                    };
                    let surface = cad_model::ScanSurface {
                        seed,
                        angle: *angle,
                        thickness: *thickness,
                        close: close_seed,
                        op: BodyOp::New,
                        boundary: zone.boundary,
                        interior: zone.interior,
                        close_plane,
                        grid: zone.grid,
                    };
                    vec![(FeatureKind::ScanSurface(surface), Some("Superficie libre del escaneo".to_string()))]
                }
                ScanFeature::PathCurve { points, closed } => {
                    let seeds: Vec<_> = points.iter().filter_map(|(t, at)| mesh.seed(*t, *at)).collect();
                    if seeds.len() < 2 || seeds.len() != points.len() || (*closed && seeds.len() < 3) {
                        return Err("Hacen falta al menos dos puntos del escaneo (tres si la curva es cerrada)".into());
                    }
                    let stops = points.to_vec();
                    let traced = mesh.geodesic(&stops, *closed).ok_or("No se pudo trazar el camino sobre la piel")?;
                    vec![(
                        FeatureKind::Curve { def: cad_model::CurveDef::ScanPath { seeds, closed: *closed, points: traced } },
                        Some("Camino sobre el escaneo".to_string()),
                    )]
                }
                ScanFeature::WorkPlane { triangle } => {
                    let pick = cad_scan::pick_plane(mesh, *triangle, &options.pick()).map_err(|e| e.to_string())?;
                    vec![(
                        FeatureKind::Sketch { plane: PlaneSpec::Custom { plane: pick.plane }, offset: 0.0, sketch: Sketch::new() },
                        Some("Plano escaneado".to_string()),
                    )]
                }
            })
        })?;
        *state.cad_preview.lock().unwrap() = None;
        state.with_cad_doc(|doc| {
            let mut last_sketch = None;
            for (mut kind, name) in kinds {
                if let FeatureKind::Extrude(e) = &mut kind
                    && let Some(s) = last_sketch
                {
                    e.sketch = s;
                }
                let is_sketch = matches!(kind, FeatureKind::Sketch { .. });
                // Los puntos sobre la piel con nombre corto y seguido (P1, P2…): así se usan en las cotas
                let point = matches!(kind, FeatureKind::Point { def: PointSpec::Scan { .. } });
                let name = if point { Some(next_point_name(doc)) } else { name };
                let id = doc.add(kind);
                if let Some(n) = name {
                    doc.get_mut(id).unwrap().name = n;
                }
                if is_sketch {
                    last_sketch = Some(id);
                }
            }
        })?;
        evaluate(state)
    }
}

/// El primer nombre «P<n>» libre para un punto sobre la piel.
fn next_point_name(doc: &Document) -> String {
    let used: Vec<u32> = doc.features.iter().filter_map(|f| f.name.strip_prefix('P').and_then(|n| n.parse().ok())).collect();
    format!("P{}", (1..).find(|k| !used.contains(k)).unwrap_or(1))
}

/// Operación de referencia (plano, eje o punto) ligada al escaneo
fn scan_reference(fit: cad_model::ScanFit, geom: cad_scan::ScanGeom) -> FeatureKind {
    match geom {
        cad_scan::ScanGeom::Plane(plane) => FeatureKind::Plane { def: PlaneDef::Scan { fit, plane } },
        cad_scan::ScanGeom::Axis { origin, direction } => FeatureKind::Axis { def: AxisDef::Scan { fit, origin, direction } },
        cad_scan::ScanGeom::Point(point) => FeatureKind::Point { def: PointSpec::Scan { fit, point } },
    }
}

/// mm por unidad de la escena: el visor convierte el sketch (mm) a sus unidades.
#[tauri::command]
pub fn cad_mm_per_unit(state: tauri::State<'_, AppState>) -> f64 {
    mm_per_unit(&state)
}

/// Errores de recálculo legibles (para avisos).
pub fn errors_text(result: &CadResult, doc: &Document) -> Vec<String> {
    let names: HashMap<_, _> = doc.features.iter().map(|f| (f.id, f.name.clone())).collect();
    result
        .status
        .iter()
        .filter_map(|s| match &s.state {
            FeatureState::Error { message, .. } => Some(format!("{}: {message}", names.get(&s.id).cloned().unwrap_or_default())),
            _ => None,
        })
        .collect()
}

/// Los comandos CAD sin Tauri, para probar el frontend en un navegador con el
/// backend real (ver `examples/cad_http.rs`).
pub mod bridge {
    use super::*;
    use serde_json::{json, Value};

    pub enum Reply {
        Json(Value),
        Bytes(Vec<u8>),
    }

    fn arg<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
        serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null)).map_err(|e| format!("argumento {name}: {e}"))
    }

    fn ok<T: Serialize>(v: T) -> Result<Reply, String> {
        serde_json::to_value(v).map(Reply::Json).map_err(|e| e.to_string())
    }

    /// Ejecuta un comando por nombre. Los que no conoce devuelven `null`, así
    /// la app arranca igual en el navegador.
    pub fn dispatch(state: &AppState, cmd: &str, args: &Value) -> Result<Reply, String> {
        try_dispatch(state, cmd, args).unwrap_or(Ok(Reply::Json(json!(null))))
    }

    /// Como [`dispatch`], pero `None` si el comando no existe (el conector MCP
    /// avisa en vez de seguir con un `null`).
    pub fn try_dispatch(state: &AppState, cmd: &str, args: &Value) -> Option<Result<Reply, String>> {
        try_dispatch_with(state, cmd, args, &|_, _| {})
    }

    /// Como [`try_dispatch`], con el avance de los comandos largos (fracción
    /// de 0 a 1 y qué está haciendo) en `progress`
    pub fn try_dispatch_with(state: &AppState, cmd: &str, args: &Value, progress: &(dyn Fn(f64, &str) + Sync)) -> Option<Result<Reply, String>> {
        let out = if REPORTS_PROGRESS.contains(&cmd) {
            // El `Channel` de Tauri pide algo `'static`: el comando corre en otro
            // hilo y este le pasa a `progress` lo que va mandando
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::scope(|s| {
                let worker = s.spawn(move || run(state, cmd, args, &Ticks(Some(tx))));
                for (fraction, message) in rx {
                    progress(fraction, &message);
                }
                worker.join().unwrap_or_else(|p| std::panic::resume_unwind(p))
            })
        } else {
            run(state, cmd, args, &Ticks(None))
        };
        match out {
            Err(e) if e == UNKNOWN => None,
            r => Some(r),
        }
    }

    /// Comandos que avisan su avance por un `Channel`
    const REPORTS_PROGRESS: &[&str] = &["slice_plate", "slice_calibration", "resin_slice", "import_model", "cad_part_to_model", "remesh_preview", "remesh_apply", "repair_mesh", "unwrap_original_mesh", "ray_render_view", "scan_mesh_file"];

    /// Hacia dónde va el avance de un comando (`None`: no se usa)
    struct Ticks(Option<std::sync::mpsc::Sender<(f64, String)>>);

    impl Ticks {
        fn channel(&self) -> Channel<Progress> {
            let Some(tx) = self.0.clone() else { return Channel::new(|_| Ok(())) };
            Channel::new(move |body| {
                if let tauri::ipc::InvokeResponseBody::Json(text) = body
                    && let Ok(p) = serde_json::from_str::<Value>(&text)
                {
                    let message = p["message"].as_str().filter(|m| !m.is_empty()).or(p["stage"].as_str()).unwrap_or("").to_string();
                    let _ = tx.send((p["percent"].as_f64().unwrap_or(0.0) / 100.0, message));
                }
                Ok(())
            })
        }
    }

    /// Error de `run` para un comando que no existe (no lo puede dar un comando real)
    const UNKNOWN: &str = "\u{0}comando desconocido";

    fn run(state: &AppState, cmd: &str, args: &Value, ticks: &Ticks) -> Result<Reply, String> {
        match cmd {
            "cad_status" => ok(status_impl(state)),
            "cad_new" => ok(new_impl(state)?),
            "cad_close" => {
                state.set_cad_tabs(cad_model::Tabs::default());
                ok(())
            }
            "cad_get_document" => ok(state.cad_doc()),
            "cad_tabs" => ok(tabs_view(&state.cad_tabs.lock().unwrap())),
            "cad_tab_document" => {
                let id: TabId = arg(args, "id")?;
                ok(state.cad_tabs.lock().unwrap().design(id).cloned())
            }
            "cad_tab_raw" => {
                let id: TabId = arg(args, "id")?;
                ok(state.cad_tabs.lock().unwrap().get(id).cloned())
            }
            "cad_tabs_sync" => {
                let replace: Option<Vec<cad_model::Tab>> = arg(args, "replace")?;
                ok(tabs_sync_impl(state, arg(args, "layout")?, arg(args, "full")?, replace.unwrap_or_default())?)
            }
            "cad_tabs_merge" => ok(tabs_merge_impl(state, arg(args, "replace")?, arg(args, "add")?)?),
            "cad_tab_parts" => ok(tab_parts_impl(state, arg(args, "id")?)?),
            "cad_tab_add" => ok(tab_add_impl(state, arg(args, "kind")?, arg(args, "name")?)?),
            "cad_tab_rename" => {
                let (id, name): (TabId, String) = (arg(args, "id")?, arg(args, "name")?);
                ok(change_tabs(state, |t| t.rename(id, &name))?)
            }
            "cad_tab_duplicate" => {
                let id: TabId = arg(args, "id")?;
                ok(change_tabs(state, |t| t.duplicate(id).map(|_| ()))?)
            }
            "cad_tab_delete" => {
                let id: TabId = arg(args, "id")?;
                ok(change_tabs(state, |t| t.remove(id).map(|_| ()))?)
            }
            "cad_tab_move" => {
                let (id, to): (TabId, usize) = (arg(args, "id")?, arg(args, "to")?);
                ok(change_tabs(state, |t| t.move_to(id, to))?)
            }
            "cad_tab_activate" => {
                let id: TabId = arg(args, "id")?;
                ok(change_tabs(state, |t| t.activate(id))?)
            }
            "cad_set_document" => ok(set_document_impl(state, arg(args, "document")?)?),
            // El documento de una pestaña dada: la activa y lo guarda en el mismo paso
            // (el conector MCP no depende de cuál quedó activa en la ventana)
            "cad_set_tab_document" => {
                let id: TabId = arg(args, "tab")?;
                change_tabs(state, |t| t.activate(id))?;
                ok(set_document_impl(state, arg(args, "document")?)?)
            }
            "cad_preview" => ok(preview_impl(state, arg(args, "document")?)?),
            "cad_evaluate" => ok(evaluate(state)?),
            "cad_solve_sketch" => ok(solve_sketch_impl(arg(args, "sketch")?, arg(args, "drag")?)?),
            "cad_sketch_drag" => ok(sketch_drag_impl(arg(args, "token")?, arg(args, "sketch")?, arg(args, "op")?)?),
            "cad_sketch_suggest" => ok(arg::<Sketch>(args, "sketch")?.suggest().map_err(|e| e.to_string())?),
            "cad_gear_info" => ok(cad_gear_info(arg(args, "part")?)),
            "cad_gear_design" => ok(cad_gear_design(arg(args, "source")?, arg(args, "kind")?, arg(args, "ratio")?, arg(args, "distance")?)?),
            "cad_tooth_forms" => ok(cad_tooth_forms()),
            "cad_drive_length" => ok(cad_drive_length(arg(args, "form")?, arg(args, "teeth_a")?, arg(args, "teeth_b")?, arg(args, "center")?)?),
            "cad_planetary_plan" => ok(cad_planetary_plan(arg(args, "module")?, arg(args, "sun_teeth")?, arg(args, "planet_teeth")?, arg(args, "ring_teeth")?, arg(args, "planets")?, arg(args, "pressure_angle")?)?),
            "cad_gear_materials" => ok(cad_gear_materials()),
            "cad_gear_strength" => ok(cad_gear_strength(arg(args, "first")?, arg(args, "second")?, arg(args, "input")?)?),
            "cad_gear_block" => ok(cad_gear_block(arg(args, "part")?)?),
            "cad_sketch_define" => ok(arg::<Sketch>(args, "sketch")?.auto_define(arg(args, "relations")?).map_err(|e| e.to_string())?),
            "cad_sketch_relations" => ok(arg::<Sketch>(args, "sketch")?.detect_relations().map_err(|e| e.to_string())?),
            "cad_mesh" => mesh_impl(state).map(Reply::Bytes),
            "cad_tool_mesh" => tool_mesh_impl(state, arg(args, "feature")?).map(Reply::Bytes),
            "cad_flat_pattern" => ok(flat_pattern_impl(state, arg::<Option<cad_model::PartId>>(args, "part").unwrap_or(None))?),
            "cad_edge_seat" => ok(edge_seat_impl(state, arg(args, "edge")?)?),
            "cad_library_catalog" => ok(cad_model::library::catalog()),
            "cad_library_purchased" => ok(library_purchased_impl(state, arg(args, "part")?)?),
            "cad_compare" => compare_impl(state, &arg::<Document>(args, "document")?).map(Reply::Bytes),
            "cad_face_ref" => ok(face_ref_impl(state, arg(args, "face")?)?),
            "cad_edge_ref" => ok(edge_ref_impl(state, arg(args, "edge")?)?),
            "cad_vertex_spec" => ok(vertex_spec_impl(state, arg(args, "point")?)?),
            "cad_face_info" => ok(face_info_impl(state, arg(args, "face")?)?),
            "cad_geometry" => ok(geometry_impl(state)?),
            "cad_assembly_geometry" => ok(assembly_geometry_impl(state)?),
            "cad_face_edges" => ok(face_edges_impl(state, arg(args, "face")?)?),
            "cad_feature_faces" => ok(feature_faces_impl(state, arg(args, "feature")?)?),
            "cad_deviation" => deviation_impl(state, arg(args, "tolerance")?).map(Reply::Bytes),
            "cad_assembly_mesh" => assembly_mesh_impl(state, arg::<Option<f64>>(args, "explode")?.unwrap_or(0.0)).map(Reply::Bytes),
            "cad_assembly_faces" => ok(assembly_faces_impl(state)?),
            "cad_assembly_connector" => ok(assembly_connector_impl(state, AsmPoint { face: Some(arg(args, "face")?), ..Default::default() })?),
            "cad_assembly_connector_at" => ok(assembly_connector_impl(state, arg(args, "at")?)?),
            "cad_assembly_in_context" => ok(assembly_in_context_impl(state, arg(args, "instance")?)?),
            "cad_assembly_mate_faces" => ok(assembly_mate_faces_impl(state, arg(args, "mate")?)?),
            "cad_assembly_drag" => ok(assembly_drag_impl(state, arg(args, "instance")?, arg(args, "grab")?, arg(args, "target")?)?),
            "cad_assembly_hole_pattern" => ok(assembly_hole_pattern_impl(state, arg(args, "instance")?)?),
            "cad_assembly_fasten" => ok(assembly_fasten_impl(state, arg(args, "faces")?, arg(args, "nut")?, arg(args, "washer")?, arg(args, "eye")?)?),
            "cad_assembly_sweep" => ok(assembly_sweep_impl(state, arg(args, "steps")?, arg(args, "fps")?)?),
            "cad_assembly_first_clash" => ok(assembly_first_clash_impl(state, arg(args, "mate")?, arg(args, "var")?, arg(args, "from")?, arg(args, "to")?, arg(args, "frames")?)?),
            "cad_assembly_interference" => ok(assembly_interference_impl(state)?),
            "cad_assembly_clearance" => ok(assembly_clearance_impl(state, arg::<Option<f64>>(args, "min_gap")?)?),
            "cad_assembly_suggest" => ok(assembly_suggest_impl(state)?),
            "cad_part_interference" => ok(part_interference_impl(state, arg::<Option<f64>>(args, "min_gap")?)?),
            "cad_assembly_gear_warnings" => ok(assembly_gear_warnings_impl(state)?),
            "cad_drawing_info" => ok(drawing_info_impl(state, arg::<Option<bool>>(args, "exploded")?.unwrap_or(false))?),
            "cad_drawing" => ok(drawing_impl(state, &arg::<Vec<DrawingViewSpec>>(args, "views")?, arg::<Option<bool>>(args, "exploded")?.unwrap_or(false))?),
            "cad_write_pdf" => {
                let (path, svg): (String, String) = (arg(args, "path")?, arg(args, "svg")?);
                let bytes = svg_to_pdf(&svg)?;
                std::fs::write(&path, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
                ok(bytes.len() as u64)
            }
            "cad_write_bytes" => {
                let (path, bytes): (String, Vec<u8>) = (arg(args, "path")?, arg(args, "bytes")?);
                std::fs::write(&path, &bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
                ok(bytes.len() as u64)
            }
            "cad_write_text" => {
                let (path, content): (String, String) = (arg(args, "path")?, arg(args, "content")?);
                std::fs::write(&path, content.as_bytes()).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
                ok(content.len() as u64)
            }
            "cad_parts_at" => ok(parts_at_impl(state, arg(args, "document")?, arg(args, "index")?)?),
            "cad_measure" => ok(measure_impl(state, &arg::<Vec<cad_model::MeasureItem>>(args, "items")?)?),
            "cad_sketch_x" => ok(sketch_x_impl(state, arg(args, "feature")?, arg::<Option<cad_model::AxisSpec>>(args, "x_axis")?.as_ref())?),
            "cad_resolve_refs" => {
                let (faces, edges): (Vec<FaceRef>, Vec<EdgeRef>) = (arg(args, "faces")?, arg(args, "edges")?);
                ok(resolve_refs_impl(state, &faces, &edges)?)
            }
            "cad_mm_per_unit" => ok(mm_per_unit(state)),
            "cad_project_edge" => ok(project_edge_impl(state, arg(args, "edge")?, &arg::<cad_model::Plane>(args, "plane")?)?),
            "cad_project_face" => ok(project_face_impl(state, arg(args, "face")?, &arg::<cad_model::Plane>(args, "plane")?)?),
            "cad_project_model" => {
                let what: String = arg(args, "what")?;
                ok(project_model_impl(state, arg(args, "document")?, arg(args, "index")?, &arg::<cad_model::Plane>(args, "plane")?, &what)?)
            }
            "cad_project_sketch" => ok(project_sketch_impl(state, arg(args, "feature")?, &arg::<cad_model::Plane>(args, "plane")?)?),
            "cad_export" => {
                let (path, format): (String, String) = (arg(args, "path")?, arg(args, "format")?);
                ok(export_impl(state, &path, &format, arg::<Option<cad_model::PartId>>(args, "part")?, arg::<Option<bool>>(args, "assembly")?.unwrap_or(false), arg::<Option<bool>>(args, "compensate")?.unwrap_or(false))?)
            }
            "cad_export_tabs" => {
                let (path, format): (String, String) = (arg(args, "path")?, arg(args, "format")?);
                ok(export_tabs_impl(state, &path, &format, arg(args, "tab")?)?)
            }
            "cad_export_assembly_animation" => ok(export_assembly_animation_impl(
                state,
                &arg::<String>(args, "path")?,
                arg(args, "mate")?,
                arg(args, "var")?,
                arg(args, "from")?,
                arg(args, "to")?,
                arg::<Option<usize>>(args, "frames")?.unwrap_or(30),
                arg::<Option<f64>>(args, "fps")?.unwrap_or(30.0),
                arg(args, "steps")?,
            )?),
            "cad_eval_expr" => ok(eval_expr_impl(state, &arg::<String>(args, "expr")?, arg(args, "parameters")?)?),
            "cad_variables" => ok(variables_view(state)),
            "cad_set_variables" => ok(set_variables_impl(state, arg(args, "variables")?)?),
            "cad_scan_pick" => {
                let kind: String = arg(args, "kind")?;
                ok(scan_pick_impl(state, &kind, arg(args, "triangle")?, arg::<Option<ScanPickOptions>>(args, "options")?.unwrap_or_default())?)
            }
            "cad_scan_detect" => ok(scan_detect_impl(state, arg::<Option<ScanPickOptions>>(args, "options")?.unwrap_or_default())?),
            "cad_scan_slice" => {
                let plane: Plane = arg(args, "plane")?;
                ok(with_scan(state, |scan| Ok(cad_scan::slice(&scan.mesh, &plane)))?)
            }
            "cad_scan_dabs" => {
                let points: Vec<(u32, P3)> = arg(args, "points")?;
                ok(with_scan(state, |scan| Ok(points.iter().filter_map(|(t, at)| scan.mesh.dab(*t, *at)).collect::<Vec<_>>()))?)
            }
            "cad_scan_turned" => ok(scan_turned_impl(state, arg(args, "origin")?, arg(args, "direction")?, arg::<Option<BodyOp>>(args, "op")?.unwrap_or(BodyOp::New))?),
            "cad_scan_skin" => ok(scan_skin_impl(
                state,
                arg(args, "direction")?,
                arg(args, "count")?,
                arg::<Option<bool>>(args, "ruled")?.unwrap_or(false),
                arg::<Option<BodyOp>>(args, "op")?.unwrap_or(BodyOp::New),
            )?),
            "cad_scan_propose" => ok(scan_propose_impl(state, arg::<Option<ScanPickOptions>>(args, "options")?.unwrap_or_default())?),
            "cad_scan_apply" => ok(scan_apply_impl(state, arg(args, "steps")?, arg::<Option<ScanPickOptions>>(args, "options")?.unwrap_or_default())?),
            "cad_scan_mold" => ok(scan_mold_impl(state, arg(args, "options")?)?),
            "cad_scan_add" => ok(scan_add_impl(state, arg(args, "feature")?, arg::<Option<ScanPickOptions>>(args, "options")?.unwrap_or_default())?),
            "import_model" => {
                let channel = ticks.channel();
                ok(crate::commands::import_model_impl(arg(args, "path")?, vec![], &channel, state)?)
            }
            "get_mesh_data" => crate::commands::get_mesh_data_impl(state).map(|d| Reply::Bytes(d.to_bytes())),
            "cad_scan_outline" => ok(scan_outline_impl(state, &arg(args, "plane")?)?),
            "cad_scan_use" => {
                *state.cad_scan_object.lock().unwrap() = arg(args, "object")?;
                ok(())
            }
            // Unidades del modelo (grilla y cámara) y materiales, como en la app
            "get_scene_structure" => {
                let scene = state.scene.lock().unwrap();
                ok(crate::structure::scene_structure(scene.as_ref().ok_or("No hay escena cargada")?))
            }
            "get_scene_materials" => {
                let scene = state.scene.lock().unwrap();
                let scene = scene.as_ref().ok_or("No hay escena cargada")?;
                ok(scene.materials.iter().map(crate::structure::material_info).collect::<Vec<_>>())
            }
            "cad_part_to_model" => {
                let channel = ticks.channel();
                let studio: Option<TabId> = arg(args, "studio")?;
                ok(part_to_model_impl(state, arg(args, "part")?, studio.unwrap_or(0), arg(args, "known")?, &channel)?)
            }
            "object_activate" => ok(crate::project::activate_impl(state, arg(args, "id")?)?),
            "object_remove" => ok(crate::project::remove_impl(state, arg(args, "id")?)),
            "object_adopt" => ok(crate::project::adopt_impl(state, arg(args, "id")?)),
            "object_mesh_data" => crate::project::object_mesh_bytes(state, arg(args, "id")?).map(Reply::Bytes),
            "objects_info" => ok(crate::project::objects_info_impl(state, &arg::<Vec<u64>>(args, "ids")?)?),
            "export_objects" => ok(crate::project::export_objects_impl(
                state,
                &arg::<Vec<u64>>(args, "ids")?,
                &arg::<Vec<String>>(args, "names")?,
                &arg::<String>(args, "path")?,
                &arg::<String>(args, "format")?,
                arg::<Option<f64>>(args, "spacing").unwrap_or(None),
            )?),
            "take_snapshot" => ok(crate::project::take_snapshot_impl(state)),
            "swap_snapshot" => ok(crate::project::swap_snapshot_impl(state, arg(args, "id")?)?),
            "drop_snapshot" => {
                state.undo_snapshots.lock().unwrap().remove(arg(args, "id")?);
                ok(())
            }
            "analyze_print3d" => ok(crate::commands::analyze_print3d_impl(state)?),
            "scale_mesh_for_print" => ok(crate::commands::scale_mesh_for_print_impl(arg(args, "params")?, state)?),
            "undo_print_scale" => ok(crate::commands::undo_print_scale_impl(state)?),
            "subdivide_mesh" => ok(crate::commands::subdivide_mesh_impl(arg(args, "config")?, state)?),
            "get_placement_info" => ok(crate::placement::placement_info(state)?),
            "apply_placement" => ok(crate::placement::apply_placement_impl(state, arg(args, "matrix")?)?),
            // Apoyar en la cara de normal `down` (Y arriba): gira, apoya y centra
            "placement_floor" => {
                let matrix = crate::placement::floor_matrix(state, arg(args, "down")?)?;
                ok(crate::placement::apply_placement_impl(state, matrix)?)
            }
            "get_supported_formats" => ok(crate::commands::get_supported_formats()),
            "remesh_preview" => ok(crate::remesh::preview_impl(state, arg(args, "params")?, &ticks.channel())?),
            "get_remesh_preview_data" => crate::remesh::preview_bytes(state).map(Reply::Bytes),
            "remesh_discard" => {
                *state.remesh_preview.lock().unwrap() = None;
                ok(())
            }
            "remesh_apply" => {
                let options = args.get("options").cloned().map(serde_json::from_value).transpose().map_err(|e| e.to_string())?;
                ok(crate::remesh::apply_impl(state, arg(args, "params")?, options.unwrap_or_default(), &ticks.channel())?)
            }
            "remesh_info" => ok(crate::remesh::info_impl(state)?),
            "export_model" => ok(crate::commands::export_model_impl(arg(args, "config")?, state)?),
            "ray_render_view" => crate::ray_render::render_view_impl(state, arg(args, "view")?, &ticks.channel()).map(Reply::Bytes),
            "scan_mesh_file" => {
                let path: String = arg(args, "path")?;
                let (info, points) = crate::scan_cloud::mesh_cloud_file_impl(state, std::path::Path::new(&path), arg(args, "settings")?, &ticks.channel())?;
                ok(json!({ "info": info, "points": points }))
            }
            "mcp_model_mesh" => crate::mcp::model::view_bytes(state, &arg::<String>(args, "what")?).map(Reply::Bytes),
            "analyze_mesh" => ok(crate::commands::analyze_mesh_impl(state, &arg(args, "config")?)?),
            "repair_mesh" => ok(crate::commands::repair_mesh_impl(state, &arg(args, "config")?, &ticks.channel())?),
            "get_repair_diagnostics" => {
                let diagnostics = state.diagnostics.lock().unwrap();
                ok(crate::commands::diagnostics_to_info(diagnostics.as_ref().ok_or("No hay diagnósticos disponibles")?))
            }
            "unwrap_original_mesh" => ok(crate::commands::unwrap_original_impl(state, &arg(args, "config")?, ticks.channel())?),
            "get_uv_info" => ok(crate::commands::uv_info_impl(state)),
            "export_print3d_piece" => ok(crate::commands::export_print3d_piece_impl(arg(args, "pieceIndex")?, arg(args, "path")?, state)?),
            "get_print_presets" => ok(crate::print_prep::get_print_presets()),
            "get_fab_tolerances" => ok(crate::print_prep::get_fab_tolerances(arg(args, "printer")?, arg(args, "material")?)),
            "check_print_readiness" => ok(crate::print_prep::check_print_readiness_impl(state, &arg(args, "printer")?, &arg(args, "material")?)?),
            "suggest_print_orientation" => ok(crate::print_prep::suggest_print_orientation_impl(state, &arg(args, "printer")?, &arg(args, "material")?)?),
            "articulated_band_at" => {
                let width: Option<f64> = args.get("widthMm").and_then(Value::as_f64);
                ok(crate::articulated::articulated_band_at_impl(state, arg(args, "point")?, arg(args, "normal")?, width)?)
            }
            "articulated_apply" => {
                let in_place = args.get("inPlace").and_then(Value::as_bool).unwrap_or(false);
                let inlays: Vec<crate::articulated::InlayInput> = match args.get("inlays") {
                    Some(v) if !v.is_null() => serde_json::from_value(v.clone()).map_err(|e| format!("inlays: {e}"))?,
                    _ => Vec::new(),
                };
                ok(crate::articulated::articulated_apply_impl(state, &arg::<Vec<crate::articulated::JointInput>>(args, "joints")?, &inlays, arg(args, "clearance")?, arg(args, "minWall")?, in_place)?)
            }
            "articulated_rig" => ok(crate::articulated::articulated_rig_impl(state)?),
            "bricks_fit_scale" => ok(crate::bricks::bricks_fit_scale_impl(state, arg(args, "system")?, arg(args, "target")?)?),
            "bricks_best_offset" => ok(crate::bricks::bricks_best_offset_impl(state, arg(args, "system")?, arg(args, "scale")?)?),
            "bricks_plan" => ok(crate::bricks::bricks_plan_impl(state, arg(args, "job")?, arg(args, "scale")?)?),
            "bricks_build" => ok(crate::bricks::bricks_build_impl(state)?),
            "bricks_mixed_split" => ok(crate::bricks::bricks_mixed_split_impl(state, arg(args, "job")?, arg(args, "scale")?, arg(args, "specials")?, arg(args, "folder")?, args.get("symmetric").and_then(|v| v.as_bool()).unwrap_or(false))?),
            "bricks_open_piece" => ok(crate::bricks::bricks_open_piece_impl(state, arg(args, "id")?, arg(args, "known")?)?),
            "bricks_fix_piece" => ok(crate::bricks::bricks_fix_piece_impl(state, arg(args, "id")?, arg(args, "tab")?)?),
            "bricks_release_piece" => ok(crate::bricks::bricks_release_piece_impl(state, arg(args, "id")?)?),
            "bricks_plates" => ok(crate::bricks::bricks_plates_impl(state, arg(args, "includeStandard")?)?),
            "bricks_parts" => ok(crate::bricks::bricks_parts_impl(state)?),
            "bricks_booklet" => ok(crate::bricks::bricks_booklet_impl(state, arg(args, "path")?, arg(args, "text")?, arg(args, "maxPieces")?)?),
            "bricks_parts_csv" => ok(crate::bricks::bricks_parts_csv_impl(state, arg(args, "path")?)?),
            "bricks_steps" => ok(crate::bricks::bricks_steps_impl(state, arg(args, "maxPieces")?)?),
            "bricks_fit_strip" => ok(crate::bricks::bricks_fit_strip_impl(state, arg(args, "system")?, arg(args, "resin")?, arg(args, "add")?, arg(args, "contour")?)?),
            "bricks_solve_contour" => ok(crate::bricks::bricks_solve_contour_impl(state, arg(args, "system")?, arg(args, "measured")?, arg(args, "printedWith")?, arg(args, "target")?)?),
            "bricks_fit_check" => ok(crate::bricks::bricks_fit_check_impl(state, arg(args, "system")?, arg(args, "fit")?)?),
            "bricks_sizes" => ok(crate::bricks::bricks_sizes_impl(state, arg(args, "job")?, arg(args, "widths")?)?),
            "bricks_fab_colors" => ok(crate::bricks::fab_colors_impl(state)),
            "bricks_solve_fit_round" => ok(crate::bricks::bricks_solve_fit_round_impl(state, arg(args, "system")?, arg(args, "resin")?, arg(args, "fit")?, arg(args, "chosen")?, arg(args, "target")?)?),
            "bricks_solve_fit" => ok(crate::bricks::bricks_solve_fit_impl(state, arg(args, "system")?, arg(args, "resin")?, arg(args, "chosen")?, arg(args, "holeComp")?, arg(args, "target")?)?),
            "articulated_suggest" => ok(crate::articulated::articulated_suggest_impl(state)?),
            "articulated_bend_all" => ok(crate::articulated::articulated_bend_all_impl(state)?),
            "articulated_pose_check" => ok(crate::articulated::articulated_pose_check_impl(state, &arg::<Vec<crate::articulated::PoseTurn>>(args, "pose")?)?),
            "articulated_sheet" => ok(crate::articulated::articulated_sheet_impl(state, &arg::<String>(args, "path")?)?),
            "add_print_joints" => {
                let fit: Option<crate::print_prep::FitInput> = arg(args, "fit")?;
                ok(crate::print_prep::add_print_joints_impl(state, &arg(args, "config")?, fit.as_ref())?)
            }
            "estimate_print_material" => ok(crate::print_prep::estimate_print_material_impl(state, &arg(args, "material")?, arg(args, "infill")?, arg(args, "hollowWall")?)?),
            "preview_print_plates" => ok(crate::print_prep::preview_print_plates_impl(state, arg(args, "input")?)?),
            "export_print_plates" => ok(crate::print_prep::export_print_plates_impl(state, arg(args, "input")?)?),
            "prepare_for_printing" => ok(crate::print_all::prepare_for_printing_impl(state, arg(args, "input")?)?),
            "skin_library" => ok(crate::print_skin::library(state)),
            "skin_import_image" => ok(crate::print_skin::import_image(state, &arg::<String>(args, "path")?)?),
            "skin_zone_select" => ok(crate::print_skin::select_zone(state, &arg(args, "criteria")?)?),
            "skin_protect_holes" => {
                let kinds: Option<Vec<String>> = args.get("kinds").cloned().map(serde_json::from_value).transpose().map_err(|e| e.to_string())?;
                let kinds = crate::print_skin::fastener_kinds(&kinds.unwrap_or_else(|| vec!["hole".into()]))?;
                ok(crate::print_skin::protect_fasteners(state, arg(args, "minMm")?, arg(args, "maxMm")?, &kinds)?)
            }
            "skin_estimate" => ok(crate::print_skin::estimate(state, &arg(args, "params")?)?),
            "apply_print_skin" => ok(crate::print_skin::apply_skin_impl(state, &arg(args, "params")?)?),
            "printer_info" => ok(crate::printers::info(&arg(args, "conn")?)?),
            "printer_status" => ok(crate::printers::status_impl(&arg(args, "conn")?)?),
            "printer_details" => ok(crate::printers::details(&arg(args, "conn")?)?),
            "printer_control" => crate::printers::control_impl(&arg(args, "conn")?, &arg(args, "control")?).map(|_| Reply::Json(json!(null))),
            "printer_send_file" => ok(crate::printers::send_file(&arg(args, "conn")?, &arg::<String>(args, "path")?, arg(args, "start")?, arg(args, "slot")?)?),
            "slicer_presets" => ok(crate::slicer::slicer_presets_impl()),
            "slicer_config" => ok(crate::slicer::slicer_config(arg(args, "printer")?, arg(args, "process")?, arg(args, "filament")?)?),
            "slice_plate" => ok(crate::slicer::slice_plate_impl(state, arg(args, "input")?, arg(args, "plate")?, arg(args, "settings")?, &ticks.channel())?),
            "save_gcode" => ok(crate::slicer::save_gcode(arg(args, "path")?)?),
            "slice_calibration" => ok(crate::slicer::slice_calibration_impl(
                arg(args, "settings")?,
                arg::<Option<crate::calibrations::CalTarget>>(args, "calibration")?.as_ref(),
                &arg::<String>(args, "test")?,
                &arg::<Option<pinocchio_slicer::calib::CalibRange>>(args, "range")?.unwrap_or_default(),
                &ticks.channel(),
            )?),
            "calibration_get" => ok(crate::calibrations::calibration_get(arg(args, "target")?)?),
            "calibration_save" => ok(crate::calibrations::calibration_save(arg(args, "target")?, arg(args, "key")?, arg(args, "value")?, arg(args, "test")?, arg(args, "note")?)?),
            "calibration_clear" => ok(crate::calibrations::calibration_clear(arg(args, "target")?, arg(args, "key")?)?),
            "resin_presets" => ok(crate::resin::resin_presets()),
            "resin_slice" => ok(crate::resin::resin_slice_impl(
                state,
                arg(args, "input")?,
                arg(args, "plate")?,
                &arg::<String>(args, "printer")?,
                &arg(args, "settings")?,
                &arg(args, "prepare")?,
                arg::<Option<Vec<pinocchio_slicer::sla_supports::SupportPoint>>>(args, "points")?.as_deref(),
                arg(args, "tilt")?,
                &ticks.channel(),
            )?),
            "resin_tilts" => ok(crate::resin::resin_tilts_impl(state, &arg(args, "input")?, arg(args, "plate")?, &arg::<String>(args, "printer")?, arg(args, "layerHeight")?, arg(args, "overhangAngle")?)?),
            "save_resin" => ok(crate::resin::save_resin(arg(args, "path")?)?),
            "save_resin_probe" => ok(crate::resin::save_resin_probe(arg(args, "path")?, arg(args, "settings")?)?),
            "resin_calibration" => ok(crate::resin::calibration(&arg::<String>(args, "printer")?, &arg(args, "settings")?)?),
            "save_resin_calibration" => ok(crate::resin::save_resin_calibration(arg(args, "dir")?, arg(args, "exposures")?)?),
            "remesh_voxel_grid" => ok(crate::remesh::voxel_grid_impl(state, arg(args, "voxelMm")?)?),
            "new_project" => ok(crate::project::new_project_impl(state)?),
            "workspace_summary" => ok(crate::project::workspace_summary(state)),
            "open_project" => ok(crate::project::open_project_impl(state, &arg::<String>(args, "path")?)?),
            "save_project" => ok(crate::project::save_project_impl(
                state,
                &arg::<String>(args, "path")?,
                &arg::<Option<String>>(args, "ui")?.unwrap_or_else(|| "{}".into()),
                arg::<Option<bool>>(args, "onlyIfChanged")?.unwrap_or(false),
                false,
                arg::<Option<cad_model::Document>>(args, "design")?,
            )?),
            "project_mark_saved" => ok(crate::project::project_mark_saved_impl(state, &arg::<String>(args, "ui")?)?),
            _ => Err(UNKNOWN.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Placa de 15×15 celdas (1125 entidades, como el banco de U4)
    fn plate() -> Sketch {
        let mut s = Sketch::new();
        for i in 0..15 {
            for j in 0..15 {
                let (x, y) = (i as f64 * 12.0, j as f64 * 12.0);
                s.rectangle([x, y], [x + 10.0, y + 10.0]);
                s.circle([x + 5.0, y + 5.0], 3.0);
            }
        }
        s
    }

    /// El arrastre manda solo lo que cambió y da lo mismo que resolver el
    /// sketch entero en cada paso
    #[test]
    fn drag_sends_only_what_changed() {
        let s = plate();
        let corner = match s.entities[0].geometry {
            cad_model::Geometry::Line { start, .. } => start,
            _ => unreachable!(),
        };
        let first = sketch_drag_impl(7, Some(s.clone()), DragOp::Point { point: corner, target: [-1.0, -1.0] }).unwrap();
        // El rectángulo de esa esquina se acomoda; el resto no se toca
        assert!(!first.points.is_empty() && first.points.len() <= 4, "{:?}", first.points);
        assert!(first.report.as_ref().unwrap().quick);
        let second = sketch_drag_impl(7, None, DragOp::Point { point: corner, target: [-2.0, -1.5] }).unwrap();
        let full = solve_sketch_impl(s.clone(), Some((corner, [-1.0, -1.0]))).unwrap();
        let full = solve_sketch_impl(full.sketch, Some((corner, [-2.0, -1.5]))).unwrap();
        for (id, x, y) in &second.points {
            let p = full.sketch.point(*id).unwrap();
            assert!((p[0] - x).abs() < 1e-9 && (p[1] - y).abs() < 1e-9, "{id}: {p:?} vs ({x}, {y})");
        }
        // Lo que viaja por pedido: antes el sketch dos veces (ida y vuelta) y las regiones
        let before = serde_json::to_string(&s).unwrap().len() + serde_json::to_string(&full).unwrap().len();
        let now = serde_json::to_string(&second).unwrap().len() + 64;
        eprintln!("arrastre de un punto, bytes por paso: antes {before}, ahora {now}");
        assert!(now * 100 < before, "{now} vs {before}");
        assert!(second.regions.is_none(), "con 1125 entidades las regiones van al soltar");
        // Un sketch chico trae sus regiones en cada paso (el relleno sigue al arrastre)
        let mut small = Sketch::new();
        small.rectangle([0.0, 0.0], [10.0, 10.0]);
        let p = small.points[0].id;
        let d = sketch_drag_impl(9, Some(small), DragOp::Point { point: p, target: [-1.0, -1.0] }).unwrap();
        assert_eq!(d.regions.map(|r| r.len()), Some(1));
        // Una curva entera: corrida desde donde estaba al empezar; un círculo cambia el radio
        let line = s.entities[0].id;
        let moved = sketch_drag_impl(8, Some(s.clone()), DragOp::Entity { entity: line, delta: [0.0, -0.5], radius: None }).unwrap();
        assert!(moved.points.len() >= 2, "{:?}", moved.points);
        let circle = s.entities[4].id;
        let grown = sketch_drag_impl(8, None, DragOp::Entity { entity: circle, delta: [0.0, 0.0], radius: Some(4.0) }).unwrap();
        assert_eq!(grown.radii, vec![(circle, 4.0)]);
        // Lo del paso anterior (la línea corrida) vuelve a su lugar: el corrimiento es desde el comienzo
        assert!(grown.points.len() >= 2, "{:?}", grown.points);
        // Un token viejo no sirve
        assert!(sketch_drag_impl(7, None, DragOp::Point { point: corner, target: [0.0, 0.0] }).is_err());
    }

    fn box_doc() -> Document {
        let mut doc = Document::new();
        doc.add(FeatureKind::Primitive(cad_model::Primitive {
            shape: cad_model::PrimitiveShape::Box { dx: 10.0, dy: 20.0, dz: 30.0, centered: false, centered_z: false },
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
            op: BodyOp::Join,
            link: None, on: None,
        }));
        doc
    }

    #[test]
    fn iges_export_import_and_drawing() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        evaluate(&state).unwrap();
        let dir = tempfile::tempdir().unwrap();
        for format in ["iges", "iges-caras"] {
            let path = dir.path().join(format!("{format}.igs"));
            export_impl(&state, path.to_str().unwrap(), format, None, false, false).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert!(looks_like_iges(&bytes), "{format}");
            let (shape, info) = cad_model::Shape::from_iges(&bytes).unwrap();
            assert_eq!(info.solids, 1, "{format}: {info:?}");
            assert!((shape.mass().unwrap().volume - 6000.0).abs() < 1e-3);
            // Visto desde arriba: un rectángulo (las verticales son puntos; arriba y abajo coinciden)
            let curves = iges_drawing(&bytes).unwrap();
            assert_eq!(curves.len(), 4, "{curves:?}");
            assert!(curves.iter().all(|c| matches!(c, DrawingCurve::Line { .. })));
        }
        assert!(!looks_like_iges(b"ISO-10303-21;\nHEADER;"));
        assert!(iges_drawing(b"0\nSECTION\n").is_err());
    }

    #[test]
    fn evaluate_caches_and_reports() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        let r = evaluate(&state).unwrap();
        let body = r.body.unwrap();
        assert!((body.volume - 6000.0).abs() < 1e-6);
        assert_eq!(body.faces, 6);
        assert!(body.valid);
        let v = r.version;
        // Sin cambios: misma versión (caché)
        assert_eq!(evaluate(&state).unwrap().version, v);
        assert!(errors_text(&evaluate(&state).unwrap(), &box_doc()).is_empty());
    }

    #[test]
    fn drawing_svg_to_pdf() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="297mm" height="210mm" viewBox="0 0 297 210"><rect x="10" y="10" width="277" height="190" fill="none" stroke="#000"/><text x="20" y="30" font-size="5">Plano ñandú</text></svg>"##;
        let pdf = svg_to_pdf(svg).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        // A4 apaisada: 297 × 210 mm = 841,89 × 595,28 pt
        let text = String::from_utf8_lossy(&pdf);
        let mb = text.find("MediaBox").map(|i| text[i..i + 60].to_string());
        assert!(text.contains("841.8") && text.contains("595.2"), "tamaño de página: {mb:?}");
    }

    #[test]
    fn compare_with_an_older_version() {
        if !cad_model::occt::available() {
            return;
        }
        // Antes 10×20×30; ahora 10×20×40: se agregaron 2000 mm³ y no se quitó nada
        let old = box_doc();
        let mut now = box_doc();
        if let FeatureKind::Primitive(p) = &mut now.features[0].kind {
            p.shape = cad_model::PrimitiveShape::Box { dx: 10.0, dy: 20.0, dz: 40.0, centered: false, centered_z: false };
        }
        now.versions.push(cad_model::NamedVersion { name: "v1".into(), created: "2026-10-08T10:00:00Z".into(), note: None, document: old.clone() });
        let h = doc_hash(&now);
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(now)));
        let out = compare_impl(&state, &old).unwrap();
        let f = |i: usize| f64::from_le_bytes(out[i..i + 8].try_into().unwrap());
        assert!((f(0) - 2000.0).abs() < 1e-6, "agregado {}", f(0));
        assert!(f(8).abs() < 1e-6, "quitado {}", f(8));
        // Las versiones no cambian el diseño
        let mut doc = state.cad_doc().unwrap();
        doc.versions.clear();
        assert_eq!(doc_hash(&doc), h);
    }

    #[test]
    fn seat_on_a_clearance_hole() {
        if !cad_model::occt::available() {
            return;
        }
        // Placa de 40×40×10 con un agujero pasante de 6,6 (M6)
        let mut doc = Document::new();
        for (shape, op) in [
            (cad_model::PrimitiveShape::Box { dx: 40.0, dy: 40.0, dz: 10.0, centered: true, centered_z: false }, BodyOp::Join),
            (cad_model::PrimitiveShape::Cylinder { radius: 3.3, height: 20.0 }, BodyOp::Cut),
        ] {
            let origin = if op == BodyOp::Cut { [0.0, 0.0, -5.0] } else { [0.0; 3] };
            doc.add(FeatureKind::Primitive(cad_model::Primitive { shape, origin, z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0], op, link: None, on: None }));
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(doc)));
        evaluate(&state).unwrap();
        let edges = {
            let cache = state.cad_cache.lock().unwrap();
            let body = cache.as_ref().unwrap().eval.body.clone().unwrap();
            body.edges().unwrap()
        };
        let rim = |zv: f64| edges.iter().position(|e| e.circle.is_some_and(|(c, _, _)| (c[2] - zv).abs() < 1e-6)).unwrap();
        let top = edge_seat_impl(&state, rim(10.0)).unwrap();
        assert_eq!(top.size, "M6");
        assert!((top.diameter - 6.6).abs() < 1e-9 && (top.z[2] - 1.0).abs() < 1e-9);
        assert!((top.depth.unwrap() - 10.0).abs() < 1e-3, "{:?}", top.depth);
        // Del otro lado sale hacia abajo
        let bottom = edge_seat_impl(&state, rim(0.0)).unwrap();
        assert!((bottom.z[2] + 1.0).abs() < 1e-9 && bottom.origin[2].abs() < 1e-9);
    }

    #[test]
    fn exports_compensated_for_printing() {
        if !cad_model::occt::available() {
            return;
        }
        use pinocchio_print3d::{Fit, MaterialProfile, PrinterProfile};
        // Una arandela M6 (agujero de 6,4 y 1,6 de alto) con una PLA de 0,3 % de contracción
        let mut doc = Document::new();
        doc.add(FeatureKind::Primitive(cad_model::Primitive {
            shape: cad_model::PrimitiveShape::Washer { size: "M6".into() },
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
            op: BodyOp::Join,
            link: None, on: None,
        }));
        doc.fabrication = Some(cad_model::Fabrication {
            printer: PrinterProfile::new("t", [200.0; 3], 0.4, 0.2),
            material: MaterialProfile::presets().remove(0),
            fit: Fit::Normal,
            compensate_all: false,
        });
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(doc)));
        evaluate(&state).unwrap();
        let dir = std::env::temp_dir().join("pinocchio_cad_comp");
        std::fs::create_dir_all(&dir).unwrap();
        let volume = |compensate: bool, ext: &str| -> f64 {
            let path = dir.join(format!("w_{compensate}.{ext}"));
            export_impl(&state, path.to_str().unwrap(), ext, None, false, compensate).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).ok();
            cad_model::Shape::from_step(&bytes).unwrap().mass().unwrap().volume
        };
        let m = cad_model::standard::size("M6").unwrap();
        let ring = |hole: f64| std::f64::consts::PI * (m.washer_d2 * m.washer_d2 - hole * hole) / 4.0 * m.washer_h;
        let plain = volume(false, "step");
        assert!((plain - ring(m.washer_d1)).abs() < 1e-6 * plain, "{plain}");
        // Agujero 0,2 más ancho y todo agrandado por 1 / (1 − 0,003) en los tres ejes
        let s = 1.0 / (1.0 - 0.003);
        let comp = volume(true, "step");
        assert!((comp - ring(m.washer_d1 + 0.2) * s * s * s).abs() < 1e-5 * comp, "{comp} vs {}", ring(m.washer_d1 + 0.2) * s * s * s);
        // Sin impresora no hay con qué compensar
        state.cad_tabs.lock().unwrap().active_design_mut().unwrap().fabrication = None;
        assert!(export_impl(&state, dir.join("x.step").to_str().unwrap(), "step", None, false, true).is_err());
    }

    #[test]
    fn material_and_folders_do_not_recalculate() {
        let mut doc = box_doc();
        let h = doc_hash(&doc);
        doc.material = Some(cad_model::Material { name: "PLA".into(), density: 1240.0 });
        doc.folders = vec![cad_model::Folder { name: "Base".into(), first: doc.features[0].id, last: doc.features[0].id, collapsed: true }];
        assert_eq!(doc_hash(&doc), h);
        doc.rollback = Some(0);
        assert_ne!(doc_hash(&doc), h);
    }

    #[test]
    fn preview_leaves_document_alone() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        let base = evaluate(&state).unwrap();
        // Borrador con la caja más alta
        let mut draft = box_doc();
        if let FeatureKind::Primitive(p) = &mut draft.features[0].kind {
            p.shape = cad_model::PrimitiveShape::Box { dx: 10.0, dy: 20.0, dz: 60.0, centered: false, centered_z: false };
        }
        let r = preview_impl(&state, Some(draft)).unwrap();
        assert!((r.body.unwrap().volume - 12000.0).abs() < 1e-6);
        assert_eq!(state.cad_doc().as_ref(), Some(&box_doc()));
        // Exportar usa el documento, no el borrador
        let scene = body_scene(&state, "Diseño").unwrap();
        let max_y = scene.world_primitives()[0].positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        assert!((max_y - 30.0).abs() < 1e-4);
        // Cancelar vuelve al recálculo anterior
        let back = preview_impl(&state, None).unwrap();
        assert_eq!(back.version, base.version);
        assert!((back.body.unwrap().volume - 6000.0).abs() < 1e-6);
        // Guardar un documento descarta el borrador
        preview_impl(&state, Some(Document::new())).unwrap();
        set_document_impl(&state, box_doc()).unwrap();
        assert!(state.cad_preview.lock().unwrap().is_none());
    }

    #[test]
    fn resolve_refs_finds_and_misses() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        evaluate(&state).unwrap();
        let (face, edge) = (face_ref_impl(&state, 2).unwrap(), edge_ref_impl(&state, 5).unwrap());
        let far = FaceRef { point: [500.0, 500.0, 500.0], normal: [0.3, 0.3, 0.9], ..Default::default() };
        let r = resolve_refs_impl(&state, &[face, far], &[edge]).unwrap();
        assert_eq!(r.faces, vec![Some(2), None]);
        assert_eq!(r.edges, vec![Some(5)]);
    }

    #[test]
    fn tool_mesh_of_a_feature() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let doc = box_doc();
        let id = doc.features[0].id;
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(doc)));
        let tool = tool_mesh_impl(&state, id).unwrap();
        let triangles = u32::from_le_bytes(tool[4..8].try_into().unwrap());
        assert_eq!(triangles, 12, "la caja como herramienta");
        let none = tool_mesh_impl(&state, cad_model::FeatureId(99)).unwrap();
        assert_eq!(none, vec![0; 16]);
    }

    #[test]
    fn part_model_is_closed() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        let mut scene = body_scene(&state, "Diseño").unwrap();
        weld_scene(&mut scene);
        let prims = scene.world_primitives();
        assert_eq!(prims[0].positions.len(), 8, "un cubo soldado tiene 8 vértices");
        let mesh = crate::commands::scene_to_pinocchio_mesh(&scene).unwrap();
        assert!(pinocchio_print3d::is_mesh_closed(&mesh));
        // La caja de 10 × 20 × 30 mm
        assert!((pinocchio_print3d::compute_volume(&mesh).abs() - 6000.0).abs() < 1e-3);
    }

    #[test]
    fn part_to_model_skips_unchanged_parts() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        let channel = Channel::new(|_| Ok(()));
        let part = cad_model::PartId { feature: state.cad_doc().as_ref().unwrap().features[0].id, index: 0 };
        let first = part_to_model_impl(&state, part, 0, None, &channel).unwrap();
        assert!(first.changed);
        let again = part_to_model_impl(&state, part, 0, Some(first.hash.clone()), &channel).unwrap();
        assert!(!again.changed, "misma pieza: no recarga");
        state.cad_tabs.lock().unwrap().active_design_mut().unwrap().features[0].kind = FeatureKind::Primitive(cad_model::Primitive {
            shape: cad_model::PrimitiveShape::Box { dx: 40.0, dy: 20.0, dz: 30.0, centered: false, centered_z: false },
            origin: [0.0; 3],
            z: [0.0, 0.0, 1.0],
            x: [1.0, 0.0, 0.0],
            op: BodyOp::Join,
            link: None, on: None,
        });
        let changed = part_to_model_impl(&state, part, 0, Some(first.hash), &channel).unwrap();
        assert!(changed.changed, "la pieza cambió: malla nueva");
    }

    fn box_tab(dx: f64) -> cad_model::TabKind {
        let mut doc = box_doc();
        if let FeatureKind::Primitive(p) = &mut doc.features[0].kind {
            p.shape = cad_model::PrimitiveShape::Box { dx, dy: 20.0, dz: 30.0, centered: false, centered_z: false };
        }
        cad_model::TabKind::Design { document: Box::new(doc) }
    }

    /// Cambiar de pestaña muestra su diseño y guarda el recálculo de la otra
    #[test]
    fn switching_tabs_keeps_each_evaluation() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(Tabs::from_legacy(Some(box_doc())));
        let first = evaluate(&state).unwrap();
        assert!((first.body.as_ref().unwrap().volume - 6000.0).abs() < 1e-6);
        let view = change_tabs(&state, |t| {
            t.add(box_tab(40.0), Some("Larga".into()));
            Ok(())
        })
        .unwrap();
        assert_eq!((view.tabs.len(), view.active, view.tabs[1].name.as_str(), view.tabs[1].kind), (2, Some(1), "Larga", "design"));
        let second = evaluate(&state).unwrap();
        assert!((second.body.unwrap().volume - 24000.0).abs() < 1e-6);
        // Vuelta a la primera: su recálculo de antes (misma versión, sin recalcular)
        change_tabs(&state, |t| t.activate(0)).unwrap();
        assert_eq!(state.cad_cache.lock().unwrap().as_ref().unwrap().doc_hash, doc_hash(&box_doc()));
        assert_eq!(evaluate(&state).unwrap().version, first.version);
        // set_document cambia solo la activa
        let mut doc = box_doc();
        doc.parameters.push(cad_model::Parameter { name: "x".into(), expr: "1".into() });
        set_document_impl(&state, doc.clone()).unwrap();
        assert_eq!(state.cad_tabs.lock().unwrap().design(0), Some(&doc));
        assert_ne!(state.cad_tabs.lock().unwrap().design(1), Some(&doc));
        // Borrar la otra suelta su recálculo
        change_tabs(&state, |t| t.remove(1).map(|_| ())).unwrap();
        assert!(state.cad_tab_caches.lock().unwrap().is_empty());
        // Un ensamble activo se ve como un diseño sin operaciones (y no las recibe)
        change_tabs(&state, |t| {
            t.add_assembly(None);
            Ok(())
        })
        .unwrap();
        assert!(state.cad_doc().unwrap().features.is_empty());
        assert!(state.with_cad_doc(|_| ()).is_err());
        assert!(status_impl(&state).has_document);
    }

    /// Un molde que resta la pieza de otra pestaña sigue al original al volver a él
    #[test]
    fn derived_part_follows_its_tab() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(Tabs::from_legacy(Some(box_doc())));
        change_tabs(&state, |t| {
            t.add(box_tab(40.0), Some("Molde".into()));
            Ok(())
        })
        .unwrap();
        let derived = |studio| FeatureKind::Derived(cad_model::Derived { studio, parts: vec![], configuration: None, op: BodyOp::Cut, placement: None, context: None, source: Default::default() });
        state.with_cad_doc(|d| d.add(derived(0))).unwrap();
        let r = evaluate(&state).unwrap();
        assert!(r.status.iter().all(|s| matches!(s.state, cad_model::FeatureState::Ok)), "{:?}", r.status);
        assert!((r.body.unwrap().volume - 18000.0).abs() < 1e-6);
        assert_eq!(tabs_view(&state.cad_tabs.lock().unwrap()).tabs[0].used_by, [1]);
        let parts = tab_parts_impl(&state, 0).unwrap();
        assert_eq!((parts.len(), parts[0].name.as_str()), (1, "Pieza 1"));
        // Cambia el original en su pestaña y se vuelve al molde
        change_tabs(&state, |t| t.activate(0)).unwrap();
        let mut longer = box_doc();
        let FeatureKind::Primitive(p) = &mut longer.features[0].kind else { panic!() };
        p.shape = cad_model::PrimitiveShape::Box { dx: 25.0, dy: 20.0, dz: 30.0, centered: false, centered_z: false };
        set_document_impl(&state, longer).unwrap();
        change_tabs(&state, |t| t.activate(1)).unwrap();
        let r = evaluate(&state).unwrap();
        assert!((r.body.unwrap().volume - 9000.0).abs() < 1e-6);
        // Que el molde traiga de sí mismo: ciclo
        state.with_cad_doc(|d| d.features[1].kind = derived(1)).unwrap();
        let r = evaluate(&state).unwrap();
        assert!(matches!(&r.status[1].state, cad_model::FeatureState::Error { message, .. } if message.contains("ciclo")), "{:?}", r.status[1]);
    }

    /// Una pestaña de ensamble ve las piezas de todos los diseños y guarda cada
    /// instancia con su pestaña
    #[test]
    fn assembly_tab_uses_parts_of_every_design() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let mut tabs = Tabs::from_legacy(Some(box_doc()));
        let long = tabs.add(box_tab(40.0), Some("Larga".into()));
        let asm = tabs.add_assembly(None);
        state.set_cad_tabs(tabs);
        // Lo que ve la interfaz: un diseño sin operaciones, sin sólido propio, con las piezas de los dos diseños
        let r = evaluate(&state).unwrap();
        assert!(r.body.is_none());
        let volumes: Vec<f64> = r.parts.iter().map(|p| p.volume.round()).collect();
        assert_eq!(volumes, [6000.0, 24000.0]);
        assert_ne!(r.parts[0].id, r.parts[1].id, "la misma operación de dos pestañas: piezas distintas");
        // Insertar las dos como lo hace la interfaz (con los ids que vio) y guardar
        let inst = |id, part, x: f64| cad_model::Instance { id, studio: 0, configuration: None, part, name: format!("I{id}"), position: [x, 0.0, 0.0], rotation: [0.0; 3], fixed: id == 1, ..Default::default() };
        let mut doc = state.cad_doc().unwrap();
        doc.assembly = Some(cad_model::Assembly { instances: vec![inst(1, r.parts[0].id, 0.0), inst(2, r.parts[1].id, 50.0)], next_id: 3, ..Default::default() });
        let saved = set_document_impl(&state, doc).unwrap();
        assert_eq!(saved.assembly.unwrap().solution.poses.len(), 2);
        {
            let tabs = state.cad_tabs.lock().unwrap();
            let cad_model::TabKind::Assembly { assembly, .. } = &tabs.get(asm).unwrap().kind else { panic!() };
            let feature = tabs.design(long).unwrap().features[0].id;
            assert_eq!((assembly.instances[1].studio, assembly.instances[1].part.feature), (long, feature), "su pestaña y su operación de siempre");
            assert_eq!(tabs.users(long), [asm]);
        }
        // Las formas del ensamble: una caja de cada diseño, y su malla
        let (_, shapes) = assembly_shapes(&state).unwrap();
        let mut v: Vec<f64> = shapes.iter().map(|(_, s)| s.mass().unwrap().volume.round()).collect();
        v.sort_by(f64::total_cmp);
        assert_eq!(v, [6000.0, 24000.0]);
        assert!(!assembly_mesh_impl(&state, 0.0).unwrap().is_empty());
        // Un ensamble no recibe operaciones
        assert!(state.with_cad_doc(|_| ()).is_err());
        // Cambiar un diseño cambia el ensamble al volver
        change_tabs(&state, |t| t.activate(long)).unwrap();
        let mut d = state.cad_doc().unwrap();
        if let FeatureKind::Primitive(p) = &mut d.features[0].kind {
            p.shape = cad_model::PrimitiveShape::Box { dx: 50.0, dy: 20.0, dz: 30.0, centered: false, centered_z: false };
        }
        set_document_impl(&state, d).unwrap();
        change_tabs(&state, |t| t.activate(asm)).unwrap();
        assert_eq!(evaluate(&state).unwrap().parts[1].volume.round(), 30000.0);
    }

    /// Un ensamble dentro de otro: una pieza rígida con sus instancias en su lugar
    #[test]
    fn subassembly_is_a_rigid_part() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let mut tabs = Tabs::from_legacy(Some(box_doc()));
        let sub = tabs.add_assembly(Some("Bisagra".into()));
        let top = tabs.add_assembly(Some("Puerta".into()));
        let box_part = cad_model::PartId { feature: tabs.design(0).unwrap().features[0].id, index: 0 };
        let inst = |id, studio, part, x: f64| cad_model::Instance { id, studio, configuration: None, part, name: format!("I{id}"), position: [x, 0.0, 0.0], rotation: [0.0; 3], fixed: id == 1, ..Default::default() };
        let set = |tabs: &mut Tabs, id, list| {
            let cad_model::TabKind::Assembly { assembly, .. } = &mut tabs.get_mut(id).unwrap().kind else { panic!() };
            assembly.instances = list;
            assembly.next_id = 9;
        };
        set(&mut tabs, sub, vec![inst(1, 0, box_part, 0.0), inst(2, 0, box_part, 20.0)]);
        set(&mut tabs, top, vec![inst(1, sub, cad_model::SUBASSEMBLY_PART, 0.0), inst(2, sub, cad_model::SUBASSEMBLY_PART, 100.0), inst(3, 0, box_part, 300.0)]);
        state.set_cad_tabs(tabs);
        let r = evaluate(&state).unwrap();
        let sub_view = r.parts.iter().find(|p| p.name == "Bisagra").expect("el subensamble es una pieza con su nombre");
        assert_eq!(sub_view.volume.round(), 12000.0);
        let (_, shapes) = assembly_shapes(&state).unwrap();
        assert_eq!(shapes.iter().map(|(_, s)| s.mass().unwrap().volume).sum::<f64>().round(), 2.0 * 12000.0 + 6000.0);
        let info = drawing_info_impl(&state, false).unwrap();
        assert!((info.max[0] - 310.0).abs() < 1e-6 && (info.min[0]).abs() < 1e-6, "{:?}", info.max);
        // Mover algo adentro del subensamble cambia al que lo lleva
        let before = r.version;
        {
            let mut tabs = state.cad_tabs.lock().unwrap();
            let cad_model::TabKind::Assembly { assembly, .. } = &mut tabs.get_mut(sub).unwrap().kind else { panic!() };
            assembly.instances[1].position[0] = 40.0;
        }
        let r = evaluate(&state).unwrap();
        assert_ne!(r.version, before);
        assert!((drawing_info_impl(&state, false).unwrap().max[0] - 310.0).abs() < 1e-6);
        assert!((drawing_info_impl(&state, false).unwrap().items.iter().find(|i| i.instance == 2).unwrap().center[0] - (100.0 + 25.0)).abs() < 1e-6, "centro del subensamble corrido");
        // Ciclo: la bisagra lleva a la puerta; la puerta ya no puede llevarla (queda sin pieza)
        {
            let mut tabs = state.cad_tabs.lock().unwrap();
            let cad_model::TabKind::Assembly { assembly, .. } = &mut tabs.get_mut(sub).unwrap().kind else { panic!() };
            assembly.instances.push(inst(5, top, cad_model::SUBASSEMBLY_PART, 0.0));
        }
        let r = evaluate(&state).unwrap();
        assert!(r.parts.iter().all(|p| p.name != "Bisagra"));
        assert_eq!(assembly_shapes(&state).unwrap().1.len(), 1, "solo la caja suelta");
    }

    /// Las variables del proyecto las ven todos los diseños; un parámetro propio manda
    #[test]
    fn project_variables_reach_every_design() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let with_binding = |dx: Option<&str>| {
            let mut d = box_doc();
            let id = d.features[0].id.0;
            d.bindings.insert(format!("{id}.kind.shape.dx"), "largo".into());
            if let Some(v) = dx {
                d.parameters.push(cad_model::Parameter { name: "largo".into(), expr: v.into() });
            }
            d
        };
        let mut tabs = Tabs::from_legacy(Some(with_binding(None)));
        let own = tabs.add(cad_model::TabKind::Design { document: Box::new(with_binding(Some("5"))) }, Some("Propia".into()));
        tabs.activate(0).unwrap();
        state.set_cad_tabs(tabs);
        // Sin la variable, la fórmula no tiene con qué
        assert!(evaluate(&state).unwrap().bindings.iter().any(|b| b.error.is_some()));
        let vars = vec![cad_model::Parameter { name: "base".into(), expr: "20".into() }, cad_model::Parameter { name: "largo".into(), expr: "base * 2".into() }];
        let r = set_variables_impl(&state, vars).unwrap();
        assert_eq!(r.body.unwrap().volume.round(), 40.0 * 600.0);
        assert_eq!(variables_view(&state).values.iter().map(|v| v.value).collect::<Vec<_>>(), [Some(20.0), Some(40.0)]);
        assert_eq!(eval_expr_impl(&state, "largo + 1", vec![]).unwrap(), 41.0);
        assert_eq!(eval_expr_impl(&state, "largo + 1", vec![cad_model::Parameter { name: "largo".into(), expr: "1".into() }]).unwrap(), 2.0);
        // La otra pestaña tiene su «largo»: manda el suyo
        change_tabs(&state, |t| t.activate(own)).unwrap();
        assert_eq!(evaluate(&state).unwrap().body.unwrap().volume.round(), 5.0 * 600.0);
        // Cambiar la variable cambia el diseño que la usa, al volver a él
        set_variables_impl(&state, vec![cad_model::Parameter { name: "largo".into(), expr: "30".into() }]).unwrap();
        change_tabs(&state, |t| t.activate(0)).unwrap();
        assert_eq!(evaluate(&state).unwrap().body.unwrap().volume.round(), 30.0 * 600.0);
        // El documento guardado no las copia
        assert!(state.cad_doc().unwrap().parameters.is_empty());
    }

    /// Exportar cualquier pestaña sin cambiar la activa, o todos los diseños en un archivo
    #[test]
    fn export_every_tab() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let mut tabs = Tabs::from_legacy(Some(box_doc()));
        let long = tabs.add(box_tab(40.0), Some("Larga".into()));
        let asm = tabs.add_assembly(None);
        state.set_cad_tabs(tabs);
        let r = evaluate(&state).unwrap();
        let inst = |id, part, x: f64| cad_model::Instance { id, studio: 0, configuration: None, part, name: format!("I{id}"), position: [x, 0.0, 0.0], rotation: [0.0; 3], fixed: true, ..Default::default() };
        let mut doc = state.cad_doc().unwrap();
        doc.assembly = Some(cad_model::Assembly { instances: vec![inst(1, r.parts[0].id, 0.0), inst(2, r.parts[1].id, 50.0), inst(3, r.parts[1].id, 100.0)], next_id: 4, ..Default::default() });
        set_document_impl(&state, doc).unwrap();
        change_tabs(&state, |t| t.activate(0)).unwrap();
        let shown = evaluate(&state).unwrap().version;
        let volume = |items: &[(cad_model::Shape, String, Option<[f64; 3]>)]| items.iter().map(|(s, _, _)| s.mass().unwrap().volume).sum::<f64>().round();
        // Un diseño: sus piezas; un ensamble: sus instancias en su lugar, con su nombre
        assert_eq!(volume(&tab_export_items(&state, long).unwrap()), 24000.0);
        let items = tab_export_items(&state, asm).unwrap();
        assert_eq!(items.iter().map(|(_, n, _)| n.as_str()).collect::<Vec<_>>(), ["I1", "I2", "I3"]);
        assert_eq!(volume(&items), 6000.0 + 2.0 * 24000.0);
        assert!(tab_export_items(&state, 99).is_err());
        // A archivo: cada pestaña y todos los diseños juntos (con el nombre de su pestaña)
        let dir = std::env::temp_dir().join("pinocchio_cad_tabs");
        std::fs::create_dir_all(&dir).unwrap();
        for (tab, ext) in [(Some(asm), "step"), (Some(long), "stl"), (None, "step")] {
            let path = dir.join(format!("t_{tab:?}.{ext}"));
            assert!(export_tabs_impl(&state, path.to_str().unwrap(), ext, tab).unwrap() > 0);
        }
        let all = std::fs::read_to_string(dir.join("t_None.step")).unwrap();
        assert!(all.contains("Larga") && all.contains("Pieza 1"), "nombres con su pestaña");
        // Lo que muestra el visor no cambió
        assert_eq!(evaluate(&state).unwrap().version, shown);
    }

    /// Una instancia en otra configuración de su diseño trae esa variante de la pieza
    #[test]
    fn instance_uses_its_configuration() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let mut design = box_doc();
        design.parameters.push(cad_model::Parameter { name: "largo".into(), expr: "10".into() });
        design.bindings.insert(format!("{}.kind.shape.dx", design.features[0].id.0), "largo".into());
        design.configurations.push(cad_model::Configuration { name: "Larga".into(), values: [("largo".to_string(), "50".to_string())].into(), suppressed: vec![] });
        let mut tabs = Tabs::from_legacy(Some(design));
        tabs.add_assembly(None);
        state.set_cad_tabs(tabs);
        let r = evaluate(&state).unwrap();
        let part = r.parts[0].id;
        let inst = |id, cfg: Option<&str>, x: f64| cad_model::Instance { id, studio: 0, configuration: cfg.map(Into::into), part, name: format!("I{id}"), position: [x, 0.0, 0.0], rotation: [0.0; 3], fixed: true, ..Default::default() };
        let mut doc = state.cad_doc().unwrap();
        doc.assembly = Some(cad_model::Assembly { instances: vec![inst(1, None, 0.0), inst(2, Some("Larga"), 50.0)], next_id: 3, ..Default::default() });
        set_document_impl(&state, doc).unwrap();
        let r = evaluate(&state).unwrap();
        let named: Vec<(String, f64)> = r.parts.iter().map(|p| (p.name.clone(), p.volume.round())).collect();
        assert_eq!(named, [("Pieza 1".to_string(), 6000.0), ("Pieza 1 (Larga)".to_string(), 30000.0)]);
        let (_, shapes) = assembly_shapes(&state).unwrap();
        let mut v: Vec<(u32, f64)> = shapes.iter().map(|(id, s)| (*id, s.mass().unwrap().volume.round())).collect();
        v.sort_by_key(|x| x.0);
        assert_eq!(v, [(1, 6000.0), (2, 30000.0)]);
        // La del diseño sigue en la de base
        change_tabs(&state, |t| t.activate(0)).unwrap();
        assert_eq!(evaluate(&state).unwrap().parts[0].volume.round(), 6000.0);
    }

    /// El plano de una pestaña de ensamble dibuja las instancias en su lugar y se guarda en ella
    #[test]
    fn assembly_tab_keeps_its_drawing() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let mut tabs = Tabs::from_legacy(Some(box_doc()));
        tabs.add(box_tab(40.0), Some("Larga".into()));
        let asm = tabs.add_assembly(None);
        state.set_cad_tabs(tabs);
        let r = evaluate(&state).unwrap();
        let inst = |id, part, x: f64| cad_model::Instance { id, studio: 0, configuration: None, part, name: format!("I{id}"), position: [x, 0.0, 0.0], rotation: [0.0; 3], fixed: true, ..Default::default() };
        let mut doc = state.cad_doc().unwrap();
        doc.assembly = Some(cad_model::Assembly { instances: vec![inst(1, r.parts[0].id, 0.0), inst(2, r.parts[1].id, 50.0)], next_id: 3, ..Default::default() });
        let sheets = serde_json::json!({ "sheets": [{ "id": 1, "name": "Plano 1", "bom": true }], "next_id": 2 });
        doc.drawing = Some(sheets.clone());
        set_document_impl(&state, doc).unwrap();
        // Caja y centros de las instancias en su lugar
        let info = drawing_info_impl(&state, false).unwrap();
        assert!((info.min[0] - 0.0).abs() < 1e-6 && (info.max[0] - 90.0).abs() < 1e-6, "{:?} {:?}", info.min, info.max);
        let mut centers: Vec<(u32, f64)> = info.items.iter().map(|i| (i.instance, i.center[0])).collect();
        centers.sort_by_key(|c| c.0);
        assert_eq!(centers, [(1, 5.0), (2, 70.0)]);
        // La vista de frente va de una punta del ensamble a la otra; el corte se raya por pieza
        let front = DrawingViewSpec { eye: [0.0, -1.0, 0.0], xdir: [1.0, 0.0, 0.0], section: Some(DrawingSection { origin: [0.0, 10.0, 0.0], normal: [0.0, 1.0, 0.0] }), cut: vec![], shaded: false };
        let v = drawing_impl(&state, std::slice::from_ref(&front), false).unwrap().remove(0);
        let xs = v.lines.iter().flat_map(|l| l.points.iter().map(|p| p[0]));
        let (lo, hi) = xs.fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), x| (a.min(x), b.max(x)));
        assert!(lo.abs() < 1e-3 && (hi - 90.0).abs() < 1e-3, "{lo} {hi}");
        let mut which = v.hatch_part.clone();
        which.dedup();
        assert_eq!(which, [0, 1], "cada instancia con la pieza de la que viene");
        // Varias vistas a la vez (en paralelo con OCCT 8, cada una con su copia):
        // lo mismo que de a una
        let views = [
            DrawingViewSpec { cut: vec![], ..front.clone() },
            DrawingViewSpec { eye: [0.0, 0.0, 1.0], xdir: [1.0, 0.0, 0.0], section: None, cut: vec![], shaded: true },
            DrawingViewSpec { eye: [1.0, 0.0, 0.0], xdir: [0.0, 1.0, 0.0], section: None, cut: vec![], shaded: false },
            DrawingViewSpec { eye: [1.0, -1.0, 1.0], xdir: [1.0, 1.0, 0.0], section: None, cut: vec![], shaded: false },
        ];
        let all = drawing_impl(&state, &views, false).unwrap();
        for (v, got) in views.iter().zip(&all) {
            let one = drawing_impl(&state, std::slice::from_ref(v), false).unwrap().remove(0);
            let sum = |r: &DrawingViewResult| r.lines.iter().map(|l| l.points.len()).sum::<usize>();
            assert_eq!((got.lines.len(), sum(got), got.hatch.len(), got.hatch_part.clone()), (one.lines.len(), sum(&one), one.hatch.len(), one.hatch_part.clone()));
            assert_eq!(got.mesh.as_ref().map(|m| m.indices.len()), one.mesh.as_ref().map(|m| m.indices.len()));
        }
        // El plano queda en la pestaña y vuelve al volver a ella
        change_tabs(&state, |t| t.activate(0)).unwrap();
        assert!(state.cad_doc().unwrap().drawing.is_none());
        change_tabs(&state, |t| t.activate(asm)).unwrap();
        assert_eq!(state.cad_doc().unwrap().drawing, Some(sheets));
    }

    /// La malla de una pieza de otra pestaña sale sin cambiar lo que muestra el visor
    #[test]
    fn part_of_another_tab_becomes_a_model() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        let mut tabs = Tabs::from_legacy(Some(box_doc()));
        let other = tabs.add(box_tab(40.0), None);
        tabs.activate(0).unwrap();
        state.set_cad_tabs(tabs);
        let shown = evaluate(&state).unwrap().version;
        let part = cad_model::PartId { feature: state.cad_doc().unwrap().features[0].id, index: 0 };
        let channel = Channel::new(|_| Ok(()));
        let made = part_to_model_impl(&state, part, other, None, &channel).unwrap();
        let info = made.info.unwrap();
        // Caja de 40×20×30 (la de la pestaña activa es de 10×20×30): el lado más largo es el doble del más corto
        let size: Vec<f32> = (0..3).map(|i| info.bounding_box.max[i] - info.bounding_box.min[i]).collect();
        let (lo, hi) = size.iter().fold((f32::INFINITY, 0.0f32), |(lo, hi), &x| (lo.min(x), hi.max(x)));
        assert!((hi / lo - 2.0).abs() < 1e-3, "{size:?}");
        assert_eq!(evaluate(&state).unwrap().version, shown, "el visor no se tocó");
        assert!(part_to_model_impl(&state, part, 7, None, &channel).is_err());
    }

    #[test]
    fn body_scene_is_y_up_in_mm() {
        if !cad_model::occt::available() {
            return;
        }
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        let scene = body_scene(&state, "Diseño").unwrap();
        assert!((scene.meters_per_unit - 0.001).abs() < 1e-12);
        let prims = scene.world_primitives();
        let max_y = prims[0].positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        assert!((max_y - 30.0).abs() < 1e-4, "la altura (Z del CAD) queda en Y: {max_y}");
        // Y vuelve a Z arriba al pedirla así
        let z = scene.world_primitives_z_up()[0].positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        assert!((z - 30.0).abs() < 1e-4);
    }

    #[test]
    fn scan_pick_from_scene() {
        if !cad_model::occt::available() {
            return;
        }
        // El sólido como "escaneo": su cara superior se elige y mide 30 de profundidad
        let state = AppState::new();
        state.set_cad_tabs(cad_model::Tabs::from_legacy(Some(box_doc())));
        let scene = body_scene(&state, "Escaneo").unwrap();
        *state.scene.lock().unwrap() = Some(scene);
        let top = with_scan(&state, |scan| {
            Ok((0..scan.mesh.face_count()).find(|&f| scan.mesh.face_normals[f][2] > 0.99).unwrap() as u32)
        })
        .unwrap();
        let pick = with_scan(&state, |scan| {
            let p = cad_scan::pick_plane(&scan.mesh, top, &PickOptions::default()).map_err(|e| e.to_string())?;
            Ok((p.plane.origin[2], p.depth(&scan.mesh)))
        })
        .unwrap();
        assert!((pick.0 - 30.0).abs() < 1e-3);
        assert!((pick.1.unwrap() - 30.0).abs() < 1e-3);
    }
}

#[cfg(test)]
mod library_tests {
    use super::*;
    use cad_model::library::LibraryPart;

    fn primitive(shape: cad_model::PrimitiveShape, x: f64) -> FeatureKind {
        FeatureKind::Primitive(cad_model::Primitive { shape, origin: [x, 0.0, 0.0], z: [0.0, 0.0, 1.0], x: [1.0, 0.0, 0.0], op: BodyOp::New, link: None, on: None })
    }

    /// Una pieza de la biblioteca para un ensamble va a «Piezas compradas» (una sola pestaña,
    /// sin cambiar la que se ve) y una igual se reusa
    #[test]
    fn purchased_parts_live_in_their_tab() {
        let state = AppState::new();
        let mut tabs = cad_model::Tabs::default();
        let asm = tabs.add_assembly(None);
        state.set_cad_tabs(tabs);
        let magnet = LibraryPart::new("magnet_disc", "10x3");
        let a = library_purchased_impl(&state, magnet.clone()).unwrap();
        let b = library_purchased_impl(&state, magnet).unwrap();
        assert_eq!(a.part, b.part, "la misma pieza se reusa");
        let c = library_purchased_impl(&state, LibraryPart::new("nema17", "48")).unwrap();
        assert_ne!(a.part, c.part);
        assert_eq!(a.name, "Imán de disco · Ø10 × 3 mm");
        let tabs = state.cad_tabs.lock().unwrap();
        assert_eq!(tabs.tabs.len(), 2);
        assert_eq!(tabs.active, asm, "sigue en el ensamble");
        let doc = tabs.design(a.studio).unwrap();
        assert_eq!(doc.features.len(), 2);
        let (_, f) = cad_model::split_tab_feature(a.part.feature);
        assert!(doc.is_purchased(cad_model::PartId { feature: f, index: 0 }));
        assert!(library_purchased_impl(&state, LibraryPart::new("no_existe", "")).is_err());
    }

    /// Lo comprado no se manda a fabricar; pedido a propósito, sí
    #[test]
    fn purchased_parts_are_not_exported() {
        if !cad_model::occt::available() {
            return;
        }
        let mut doc = Document::default();
        let caja = doc.add(primitive(cad_model::PrimitiveShape::Box { dx: 10.0, dy: 10.0, dz: 10.0, centered: true, centered_z: false }, 0.0));
        let placa = doc.add(primitive(cad_model::PrimitiveShape::Library(LibraryPart::new("arduino_uno", "")), 100.0));
        let eval = doc.evaluate();
        assert_eq!(eval.parts.len(), 2);
        let all = parts_scene_of(&doc, &eval, "x", None).unwrap();
        assert_eq!(all.meshes.len(), 1, "solo la caja");
        let only = parts_scene_of(&doc, &eval, "x", Some(cad_model::PartId { feature: placa, index: 0 })).unwrap();
        assert_eq!(only.meshes.len(), 1);
        assert!(!doc.is_purchased(cad_model::PartId { feature: caja, index: 0 }));
        // Marcada a mano como fabricada, sale
        doc.parts.push(cad_model::PartProps { part: cad_model::PartId { feature: placa, index: 0 }, name: None, color: None, opacity: None, hidden: false, material: None, purchased: Some(false) });
        assert_eq!(parts_scene_of(&doc, &eval, "x", None).unwrap().meshes.len(), 2);
        // Oculta con el ojo: no sale, salvo que se pida esa pieza
        doc.parts.last_mut().unwrap().hidden = true;
        assert_eq!(parts_scene_of(&doc, &eval, "x", None).unwrap().meshes.len(), 1);
        assert_eq!(parts_scene_of(&doc, &eval, "x", Some(cad_model::PartId { feature: placa, index: 0 })).unwrap().meshes.len(), 1);
    }
}
