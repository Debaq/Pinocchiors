//! Articulados (PLAN_ARTICULADOS): franjas donde van las articulaciones
//!
//! La lógica vive en `pinocchio_print3d::articulated` (Z arriba, milímetros).
//! Aquí se traduce desde la escena (Y arriba, unidades de la escena) y vuelta.

use crate::commands::{in_background, mm_per_unit};
use crate::print_prep::to_print_space;
use crate::state::AppState;
use pinocchio_math::Vector3;
use pinocchio_print3d::{self as p3d, Band, LocalCutError, LocalRing};
use serde::{Deserialize, Serialize};
use tauri::AppHandle;

/// Escena → Z arriba en mm
fn point_in(p: [f64; 3], k: f64) -> [f64; 3] {
    [p[0] * k, -p[2] * k, p[1] * k]
}

fn dir_in(d: [f64; 3]) -> [f64; 3] {
    [d[0], -d[2], d[1]]
}

/// Z arriba en mm → escena
fn point_out(p: [f64; 3], k: f64) -> [f64; 3] {
    [p[0] / k, p[2] / k, -p[1] / k]
}

fn dir_out(d: [f64; 3]) -> [f64; 3] {
    [d[0], d[2], -d[1]]
}

/// Una franja como la maneja la interfaz: puntos y dirección en la escena, ancho en mm
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BandInput {
    pub center: [f64; 3],
    pub normal: [f64; 3],
    pub pick: [f64; 3],
    pub width_mm: f64,
}

impl BandInput {
    fn to_print(self, k: f64) -> Band {
        Band { center: point_in(self.center, k), normal: dir_in(self.normal), width: self.width_mm, pick: point_in(self.pick, k) }
    }

    fn from_print(b: &Band, k: f64) -> Self {
        Self { center: point_out(b.center, k), normal: dir_out(b.normal), pick: point_out(b.pick, k), width_mm: b.width }
    }
}

/// Lo que se dibuja de una franja: sus dos anillos (contorno y huecos) y el espacio de adentro
#[derive(Debug, Clone, Serialize)]
pub struct BandView {
    pub band: BandInput,
    /// Contornos del corte de atrás y del de adelante (el primero de cada uno es el de afuera), en la escena
    pub rings: Vec<Vec<[f64; 3]>>,
    /// Área del corte (mm²)
    pub area_mm2: f64,
    /// Diámetro del círculo más grande que cabe adentro (mm): el tamaño máximo del mecanismo con pared 0
    pub inner_diameter_mm: f64,
    /// Centro de ese círculo, en la escena
    pub inner_center: [f64; 3],
    /// Si la franja no sirve tal como está, por qué
    pub issue: Option<LocalCutError>,
}

fn ring_points(ring: &LocalRing, k: f64) -> Vec<Vec<[f64; 3]>> {
    std::iter::once(&ring.outer).chain(ring.holes.iter()).map(|l| l.iter().map(|&p| point_out(p, k)).collect()).collect()
}

fn view(mesh: &pinocchio_mesh::Mesh, band: &Band, k: f64) -> BandView {
    let input = BandInput::from_print(band, k);
    match p3d::band_preview(mesh, band) {
        Ok(p) => {
            let mut rings = ring_points(&p.back, k);
            rings.extend(ring_points(&p.front, k));
            BandView {
                band: input,
                rings,
                area_mm2: p.back.area.min(p.front.area),
                inner_diameter_mm: 2.0 * p.inner_radius,
                inner_center: point_out(p.inner_center, k),
                issue: None,
            }
        }
        Err(issue) => {
            // Igual se muestra lo que se pueda: el anillo del medio
            let center = Vector3::new(band.center[0], band.center[1], band.center[2]);
            let n = Vector3::new(band.normal[0], band.normal[1], band.normal[2]);
            let pick = Vector3::new(band.pick[0], band.pick[1], band.pick[2]);
            let rings = p3d::local_ring(mesh, &p3d::Plane::new(center, n), pick).map(|r| ring_points(&r, k)).unwrap_or_default();
            BandView { band: input, rings, area_mm2: 0.0, inner_diameter_mm: 0.0, inner_center: input.center, issue: Some(issue) }
        }
    }
}

fn model_mm(state: &AppState) -> Result<(pinocchio_mesh::Mesh, f64), String> {
    let k = mm_per_unit(state);
    let mesh = state.mesh.lock().unwrap();
    let mesh = mesh.as_ref().ok_or("No hay malla cargada")?;
    Ok((to_print_space(mesh, k), k))
}

/// Franja propuesta al hacer clic en el modelo (punto y normal de la superficie, en la escena)
#[tauri::command]
pub async fn articulated_suggest_band(app: AppHandle, point: [f64; 3], normal: [f64; 3]) -> Result<BandView, String> {
    in_background(app, move |state| {
        let (mesh, k) = model_mm(state)?;
        let p = point_in(point, k);
        let d = dir_in(normal);
        let band = p3d::suggest_band(&mesh, Vector3::new(p[0], p[1], p[2]), Vector3::new(d[0], d[1], d[2])).map_err(|e| e.to_string())?;
        Ok(view(&mesh, &band, k))
    })
    .await
}

/// Vista previa de una franja (después de moverla, girarla o cambiarle el ancho)
#[tauri::command]
pub async fn articulated_preview_band(app: AppHandle, band: BandInput) -> Result<BandView, String> {
    in_background(app, move |state| {
        let (mesh, k) = model_mm(state)?;
        Ok(view(&mesh, &band.to_print(k), k))
    })
    .await
}

/// Una propuesta de franja sobre un hueso: de `from` a `to` (escena) y en qué fracciones del hueso
/// probar, en orden
#[derive(Debug, Clone, Deserialize)]
pub struct ProposalInput {
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub starts: Vec<f64>,
}

/// Franjas propuestas desde el esqueleto: en cada hueso, la primera posición donde la franja sirve
/// (o la última que se probó, con su aviso); `None` si el plano ni toca el modelo
#[tauri::command]
pub async fn articulated_propose(app: AppHandle, candidates: Vec<ProposalInput>) -> Result<Vec<Option<BandView>>, String> {
    in_background(app, move |state| {
        let (mesh, k) = model_mm(state)?;
        Ok(candidates.iter().map(|c| band_along(&mesh, k, c)).collect())
    })
    .await
}

/// La primera franja que sirve a lo largo de un hueso (o la última probada, con su aviso)
fn band_along(mesh: &pinocchio_mesh::Mesh, k: f64, c: &ProposalInput) -> Option<BandView> {
    let (a, b) = (point_in(c.from, k), point_in(c.to, k));
    let dir = Vector3::new(b[0] - a[0], b[1] - a[1], b[2] - a[2]);
    let mut last = None;
    for &t in &c.starts {
        let p = Vector3::new(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t);
        let Ok(band) = p3d::band_at(mesh, p, dir) else { continue };
        let v = view(mesh, &band, k);
        if v.issue.is_none() {
            return Some(v);
        }
        last = Some(v);
    }
    last
}

/// Endereza una franja en su lugar: la dirección donde el corte es más chico, sin cambiar el ancho
#[tauri::command]
pub async fn articulated_straighten_band(app: AppHandle, band: BandInput) -> Result<BandView, String> {
    in_background(app, move |state| {
        let (mesh, k) = model_mm(state)?;
        let next = p3d::straighten_band(&mesh, &band.to_print(k)).map_err(|e| e.to_string())?;
        Ok(view(&mesh, &next, k))
    })
    .await
}

// ═══════════════════════════════════════════════════════════════════════════
// MECANISMOS (A2)
// ═══════════════════════════════════════════════════════════════════════════

/// Una articulación como la manda la interfaz: su franja y su mecanismo
#[derive(Debug, Clone, Deserialize)]
pub struct JointInput {
    pub band: BandInput,
    pub kind: p3d::MechanismKind,
    /// Medida principal en mm (0 = automática)
    #[serde(default)]
    pub size_mm: f64,
    /// Bisagra: cuánto se gira el eje alrededor de la franja (grados)
    #[serde(default)]
    pub hinge_turn_deg: f64,
    /// Rótula: afinar la parte que cuelga para doblar hasta este ángulo (0 = no)
    #[serde(default)]
    pub bevel_deg: f64,
    /// Bisagra: dobla hacia un solo lado
    #[serde(default)]
    pub hinge_one_way: bool,
    /// Bisagra: tope (grados; 0 = libre)
    #[serde(default)]
    pub hinge_max_deg: f64,
}

/// Una pieza encajada como la manda la interfaz: contorno y dirección en la escena, medidas en mm
#[derive(Debug, Clone, Deserialize)]
pub struct InlayInput {
    /// Contorno mirando de frente (puntos cerca de la superficie)
    pub outline: Vec<[f64; 3]>,
    /// Hacia afuera del modelo
    pub outward: [f64; 3],
    /// Cuánto se mete el rebaje (mm)
    #[serde(default)]
    pub depth_mm: f64,
    /// Diámetro de los pernos (mm; 0 = sin pernos)
    #[serde(default)]
    pub peg_mm: f64,
    /// Va en la pieza de esta articulación (número desde 1) aunque caiga sobre otras: se aparta
    /// antes de cortar para no estorbar el corte
    #[serde(default)]
    pub moves_with: Option<usize>,
    /// Con `moves_with`: queda soldada a esa pieza en vez de salir como pieza encajada
    #[serde(default)]
    pub welded: bool,
}

impl InlayInput {
    fn to_print(&self, k: f64) -> p3d::Inlay {
        // Escena (Y arriba, unidades) → impresión (Z arriba, mm): lo inverso de `point_out`
        let point = |p: &[f64; 3]| [p[0] * k, -p[2] * k, p[1] * k];
        p3d::Inlay { outline: self.outline.iter().map(point).collect(), outward: [self.outward[0], -self.outward[2], self.outward[1]], depth: self.depth_mm.max(0.0), peg: self.peg_mm.max(0.0) }
    }
}

impl JointInput {
    fn to_print(&self, k: f64, clearance: f64, min_wall: f64) -> (Band, p3d::MechanismParams) {
        let band = self.band.to_print(k);
        let hinge_axis = (self.kind == p3d::MechanismKind::Hinge).then(|| p3d::hinge_axis(band.normal, self.hinge_turn_deg));
        let params = p3d::MechanismParams {
            kind: self.kind,
            size: self.size_mm.max(0.0),
            clearance: clearance.max(0.0),
            min_wall: min_wall.max(0.4),
            hinge_axis,
            bevel_deg: self.bevel_deg.max(0.0),
            hinge_one_way: self.hinge_one_way,
            hinge_max_deg: self.hinge_max_deg.max(0.0),
            in_place: false,
            print_up: None,
        };
        (band, params)
    }
}

/// Cuánto dobla una articulación (sola, sobre el modelo entero): ángulo del primer choque hacia
/// cada lado
#[tauri::command]
pub async fn articulated_bend(app: AppHandle, joint: JointInput, clearance: f64, min_wall: f64) -> Result<Vec<p3d::BendLimit>, String> {
    in_background(app, move |state| {
        let (mesh, k) = model_mm(state)?;
        let (band, params) = joint.to_print(k, clearance, min_wall);
        let built = p3d::build_joint(&mesh, &band, &params).map_err(|e| e.to_string())?;
        p3d::bend_range(&built).map_err(|e| e.to_string())
    })
    .await
}

/// Arma las articulaciones sobre el modelo y deja el resultado como piezas de Fabricar (cuerpo,
/// cada parte que cuelga y los pasadores), igual que «Dividir en piezas»
#[tauri::command]
pub async fn articulated_apply(app: AppHandle, joints: Vec<JointInput>, clearance: f64, min_wall: f64, in_place: Option<bool>, inlays: Option<Vec<InlayInput>>) -> Result<ApplyResult, String> {
    in_background(app, move |state| articulated_apply_impl(state, &joints, &inlays.unwrap_or_default(), clearance, min_wall, in_place.unwrap_or(false))).await
}

/// Resultado de aplicar: las piezas (como al dividir) y los avisos
#[derive(Debug, Clone, Serialize)]
pub struct ApplyResult {
    #[serde(flatten)]
    pub pieces: crate::commands::SubdivideResultInfo,
    pub notes: Vec<String>,
    /// Quedó en una sola pieza para imprimir ya armada
    pub in_place: bool,
}

/// Holgura mínima para imprimir ya armado (mm): con menos, las partes se pegan al imprimir
const IN_PLACE_CLEARANCE: f64 = 0.4;

pub(crate) fn articulated_apply_impl(state: &AppState, joints: &[JointInput], inlays: &[InlayInput], clearance: f64, min_wall: f64, in_place: bool) -> Result<ApplyResult, String> {
    if joints.is_empty() && inlays.is_empty() {
        return Err("No hay articulaciones para aplicar".into());
    }
    let (mesh, k) = model_mm(state)?;
    let clearance = if in_place { clearance.max(IN_PLACE_CLEARANCE) } else { clearance };
    let list: Vec<(Band, p3d::MechanismParams)> = joints
        .iter()
        .map(|j| {
            let (band, mut params) = j.to_print(k, clearance, min_wall);
            // Ya armado se imprime de pie: arriba es el Z del modelo
            params.in_place = in_place;
            params.print_up = in_place.then_some([0.0, 0.0, 1.0]);
            (band, params)
        })
        .collect();
    // Partes pegadas que se mueven con otra pieza (orejas que van con la cabeza): salen del
    // modelo antes de cortar, para que no estorben el corte, y después se sueldan a su pieza
    let mut mesh = mesh;
    let mut flaps: Vec<(usize, p3d::Inlay, pinocchio_mesh::Mesh, bool)> = Vec::new();
    for (i, input) in inlays.iter().enumerate() {
        let Some(joint) = input.moves_with else { continue };
        // 0 = el cuerpo (la pieza de la que cuelgan las demás)
        if joint > joints.len() {
            return Err(format!("Parte pegada {}: no existe la articulación {joint}", i + 1));
        }
        let inlay = input.to_print(k);
        let (rest, flap) = p3d::flap_split(&mesh, &inlay).map_err(|e| format!("Parte pegada {}: {e}", i + 1))?;
        mesh = rest;
        flaps.push((joint, inlay, flap, input.welded));
    }
    let mut built = p3d::build_joints(&mesh, &list).map_err(|(i, e)| format!("Articulación {}: {e}", i + 1))?;
    let mut loose = Vec::new();
    for (n, (joint, inlay, flap, welded)) in flaps.iter().enumerate() {
        // Paso libre en las demás piezas: bastante más que la holgura, porque la parte gira encima
        let gap = (clearance * 3.0).max(1.0);
        for (j, part) in built.parts.iter_mut().enumerate() {
            *part = if j == *joint { p3d::flap_join(part, flap) } else { p3d::flap_clear(part, inlay, gap) }.map_err(|e| format!("Parte pegada {}: {e}", n + 1))?;
        }
        // Entera otra vez en su pieza: de ahí sale como pieza encajada, con su rebaje y sus pernos
        if !welded {
            let cut = p3d::inlay_cut(&built.parts[*joint], inlay, clearance).map_err(|e| format!("Pieza encajada {}: {e}", n + 1))?;
            built.parts[*joint] = cut.body;
            loose.push(cut.piece);
        }
    }
    built.parts.extend(loose);
    // Piezas encajadas (orejas, parches): cada una sale de la parte donde más material toma
    for (i, inlay) in inlays.iter().enumerate() {
        if inlay.moves_with.is_some() {
            continue;
        }
        let inlay = inlay.to_print(k);
        let mut best: Option<(usize, p3d::InlayCut)> = None;
        let mut why = None;
        for (j, part) in built.parts.iter().enumerate() {
            match p3d::inlay_cut(part, &inlay, clearance) {
                Ok(cut) if best.as_ref().is_none_or(|b| cut.volume > b.1.volume) => best = Some((j, cut)),
                Ok(_) => {}
                Err(e) => why = why.or(Some(e)),
            }
        }
        let (j, cut) = best.ok_or_else(|| format!("Pieza encajada {}: {}", i + 1, why.map_or("no toca el modelo".to_string(), |e| e.to_string())))?;
        built.parts[j] = cut.body;
        built.parts.push(cut.piece);
    }
    let notes = built.notes.clone();
    if in_place {
        // Todas las partes en una sola pieza (varias cáscaras): salen juntas, en su lugar
        let all: Vec<&pinocchio_mesh::Mesh> = built.parts.iter().chain(&built.extras).collect();
        let merged = merge_meshes(&all);
        let bbox = p3d::compute_bounding_box(&merged);
        let info = crate::commands::PieceInfo { index: 0, label: "1 Figura armada".into(), vertex_count: merged.num_vertices(), face_count: merged.num_faces(), dimensions: bbox.dimensions() };
        let scene = crate::print_prep::from_print_space(&merged, k);
        let c = p3d::compute_bounding_box(&scene).center();
        let piece = p3d::LabeledPiece { mesh: scene, id: 0, label: info.label.clone(), original_position: [c.x(), c.y(), c.z()], neighbors: Vec::new() };
        // Se imprime de pie (sin que la orientación automática la acueste)
        let sizes = vec![piece.mesh.num_vertices()];
        *state.articulated_rig.lock().unwrap() = Some(ArticulatedRig { joints: Vec::new(), owner: vec![None], sizes, ups: vec![Some([0.0, 0.0, 1.0])], checker: None });
        *state.print3d_pieces_plain.lock().unwrap() = Some(vec![piece.clone()]);
        *state.print3d_pieces.lock().unwrap() = Some(vec![piece]);
        return Ok(ApplyResult { pieces: crate::commands::SubdivideResultInfo { piece_count: 1, pieces: vec![info] }, notes, in_place: true });
    }
    let (parts, extras) = (built.parts, built.extras);
    let n_parts = parts.len();

    // Etiquetas numeradas (el número va en la lista, las placas y la hoja de armado)
    let mut labeled: Vec<(String, pinocchio_mesh::Mesh)> = Vec::new();
    for (i, m) in parts.into_iter().enumerate() {
        labeled.push((if i == 0 { "1 Cuerpo".to_string() } else { format!("{} Parte", i + 1) }, m));
    }
    for m in extras {
        labeled.push((format!("{} Pasador", labeled.len() + 1), m));
    }
    let mut pieces = Vec::new();
    let mut infos = Vec::new();
    for (i, (label, m)) in labeled.into_iter().enumerate() {
        let bbox = p3d::compute_bounding_box(&m);
        infos.push(crate::commands::PieceInfo { index: i, label: label.clone(), vertex_count: m.num_vertices(), face_count: m.num_faces(), dimensions: bbox.dimensions() });
        let scene = crate::print_prep::from_print_space(&m, k);
        let c = p3d::compute_bounding_box(&scene).center();
        let center = [c.x(), c.y(), c.z()];
        pieces.push(p3d::LabeledPiece { mesh: scene, id: i, label, original_position: center, neighbors: Vec::new() });
    }
    let piece_count = pieces.len();
    // El árbol, en la escena: los pasadores van con la pieza de la que cuelga su articulación
    let mut owner = vec![None; piece_count];
    let joints: Vec<RigJoint> = built
        .joints
        .iter()
        .map(|j| {
            for &e in &j.extras {
                owner[n_parts + e] = Some(j.parent);
            }
            RigJoint {
                kind: j.kind,
                parent: j.parent,
                child: j.child,
                pivot: point_out(j.pivot, k),
                axis: dir_out(j.axis),
                side: dir_out(j.side),
                pins: j.extras.iter().map(|&e| n_parts + e).collect(),
                size: j.size,
                reach: j.reach,
            }
        })
        .collect();
    let sizes = pieces.iter().map(|p| p.mesh.num_vertices()).collect();
    // Cómo conviene apoyar cada pieza: la que lleva copas de rótula, con la boca hacia arriba (si
    // sus copas miran más o menos al mismo lado); las demás, como decida la orientación automática
    let mut ups = vec![None; piece_count];
    for (i, up) in ups.iter_mut().enumerate() {
        let cups: Vec<Vector3> = built
            .joints
            .iter()
            .filter(|j| j.parent == i && matches!(j.kind, p3d::MechanismKind::Ball | p3d::MechanismKind::Link))
            .map(|j| Vector3::new(j.axis[0], j.axis[1], j.axis[2]))
            .collect();
        let sum = cups.iter().fold(Vector3::zero(), |a, &b| a + b);
        if !cups.is_empty() && sum.length() >= 0.7 * cups.len() as f64 {
            let d = sum.normalize();
            *up = Some([d.x(), d.y(), d.z()]);
        }
    }
    *state.articulated_rig.lock().unwrap() = Some(ArticulatedRig { joints, owner, sizes, ups, checker: None });
    *state.print3d_pieces_plain.lock().unwrap() = Some(pieces.clone());
    *state.print3d_pieces.lock().unwrap() = Some(pieces);
    Ok(ApplyResult { pieces: crate::commands::SubdivideResultInfo { piece_count, pieces: infos }, notes, in_place: false })
}

/// Varias mallas en una (cada una queda como su propia cáscara)
fn merge_meshes(list: &[&pinocchio_mesh::Mesh]) -> pinocchio_mesh::Mesh {
    let mut pos = Vec::new();
    let mut idx = Vec::new();
    for m in list {
        let base = pos.len();
        pos.extend(m.vertices.iter().map(|v| v.position));
        for &e0 in &m.faces {
            let e1 = m.edges[e0].next;
            let e2 = m.edges[e1].next;
            idx.push([base + m.edges[e0].vertex, base + m.edges[e1].vertex, base + m.edges[e2].vertex]);
        }
    }
    pinocchio_mesh::Mesh::from_triangles(&pos, &idx)
}

// ═══════════════════════════════════════════════════════════════════════════
// PROBAR EN PANTALLA (A4)
// ═══════════════════════════════════════════════════════════════════════════

/// Una articulación del modelo armado, en la escena
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RigJoint {
    pub kind: p3d::MechanismKind,
    pub parent: usize,
    pub child: usize,
    pub pivot: [f64; 3],
    pub axis: [f64; 3],
    pub side: [f64; 3],
    /// Piezas sueltas de esta articulación (el pasador de la bisagra)
    #[serde(default)]
    pub pins: Vec<usize>,
    /// Medida principal y radio donde se miran choques (mm), para medir cuánto dobla
    #[serde(default)]
    pub size: f64,
    #[serde(default)]
    pub reach: f64,
}

/// Qué pieza cuelga de cuál, para mover las piezas en pantalla
pub struct ArticulatedRig {
    pub joints: Vec<RigJoint>,
    /// Pieza de la que depende cada pieza suelta (pasador); `None` en las demás
    pub owner: Vec<Option<usize>>,
    /// Vértices de cada pieza: si cambian, las piezas ya no son las que se armaron
    sizes: Vec<usize>,
    /// Hacia dónde conviene que mire arriba cada pieza al imprimir (mm, Z arriba)
    ups: Vec<Option<[f64; 3]>>,
    /// Sólidos para revisar choques (en mm, Z arriba), armados la primera vez
    checker: Option<p3d::PoseChecker>,
}

impl ArticulatedRig {
    /// Sin articulaciones: solo cómo apoyar cada pieza (Z arriba, mm) al ponerlas en placas
    /// (la usan los ladrillos para imprimir con los botones hacia arriba)
    pub(crate) fn only_ups(pieces: &[p3d::LabeledPiece], ups: Vec<Option<[f64; 3]>>) -> Self {
        Self { joints: Vec::new(), owner: vec![None; pieces.len()], sizes: pieces.iter().map(|p| p.mesh.num_vertices()).collect(), ups, checker: None }
    }
}

/// El árbol como se guarda en el proyecto (los sólidos para choques se rehacen)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RigDto {
    pub joints: Vec<RigJoint>,
    pub owner: Vec<Option<usize>>,
    pub sizes: Vec<usize>,
    pub ups: Vec<Option<[f64; 3]>>,
}

impl From<&ArticulatedRig> for RigDto {
    fn from(r: &ArticulatedRig) -> Self {
        Self { joints: r.joints.clone(), owner: r.owner.clone(), sizes: r.sizes.clone(), ups: r.ups.clone() }
    }
}

impl From<RigDto> for ArticulatedRig {
    fn from(d: RigDto) -> Self {
        Self { joints: d.joints, owner: d.owner, sizes: d.sizes, ups: d.ups, checker: None }
    }
}

/// Hacia dónde conviene apoyar las piezas articuladas, por etiqueta (vacío si no hay articulados
/// o las piezas cambiaron)
pub(crate) fn print_ups(state: &AppState) -> std::collections::HashMap<String, [f64; 3]> {
    with_rig(state, |r, pieces| Ok(pieces.iter().zip(&r.ups).filter_map(|(p, u)| u.map(|u| (p.label.clone(), u))).collect())).unwrap_or_default()
}

#[derive(Debug, Clone, Serialize)]
pub struct RigView {
    pub labels: Vec<String>,
    pub owner: Vec<Option<usize>>,
    pub joints: Vec<RigJoint>,
}

/// Corre `f` con el árbol, si las piezas siguen siendo las que se armaron
fn with_rig<T>(state: &AppState, f: impl FnOnce(&mut ArticulatedRig, &[p3d::LabeledPiece]) -> Result<T, String>) -> Result<T, String> {
    let pieces = state.print3d_pieces.lock().unwrap();
    let mut rig = state.articulated_rig.lock().unwrap();
    let stale = || "Las piezas cambiaron: vuelve a aplicar las articulaciones".to_string();
    let (Some(pieces), Some(r)) = (pieces.as_ref(), rig.as_mut()) else { return Err(stale()) };
    if pieces.len() != r.sizes.len() || pieces.iter().zip(&r.sizes).any(|(p, &n)| p.mesh.num_vertices() != n) {
        return Err(stale());
    }
    f(r, pieces)
}

/// El árbol de las piezas articuladas
#[tauri::command]
pub async fn articulated_rig(app: AppHandle) -> Result<RigView, String> {
    in_background(app, |state| articulated_rig_impl(state)).await
}

pub(crate) fn articulated_rig_impl(state: &AppState) -> Result<RigView, String> {
    with_rig(state, |r, pieces| Ok(RigView { labels: pieces.iter().map(|p| p.label.clone()).collect(), owner: r.owner.clone(), joints: r.joints.clone() }))
}

/// Franja en un punto con una dirección (escena), centrada en el anillo: para el conector con IA
pub(crate) fn articulated_band_at_impl(state: &AppState, point: [f64; 3], normal: [f64; 3], width_mm: Option<f64>) -> Result<BandView, String> {
    let (mesh, k) = model_mm(state)?;
    let p = point_in(point, k);
    let d = dir_in(normal);
    let mut band = p3d::band_at(&mesh, Vector3::new(p[0], p[1], p[2]), Vector3::new(d[0], d[1], d[2])).map_err(|e| e.to_string())?;
    if let Some(w) = width_mm.filter(|w| *w > 0.0) {
        band.width = w;
    }
    Ok(view(&mesh, &band, k))
}

/// Las piezas para el visor, cada una aparte: cantidad y, por pieza, vértices y triángulos
/// (u32), posiciones (f32 × 3, escena) e índices (u32 × 3)
#[tauri::command]
pub async fn articulated_rig_mesh(app: AppHandle) -> Result<tauri::ipc::Response, String> {
    in_background(app, |state| {
        with_rig(state, |_, pieces| {
            let mut out: Vec<u8> = Vec::new();
            out.extend((pieces.len() as u32).to_le_bytes());
            for p in pieces {
                let m = &p.mesh;
                out.extend((m.vertices.len() as u32).to_le_bytes());
                out.extend((m.faces.len() as u32).to_le_bytes());
                for v in &m.vertices {
                    for c in [v.position.x(), v.position.y(), v.position.z()] {
                        out.extend((c as f32).to_le_bytes());
                    }
                }
                for &e0 in &m.faces {
                    let e1 = m.edges[e0].next;
                    let e2 = m.edges[e1].next;
                    for e in [e0, e1, e2] {
                        out.extend((m.edges[e].vertex as u32).to_le_bytes());
                    }
                }
            }
            Ok(tauri::ipc::Response::new(out))
        })
    })
    .await
}

/// Pares de piezas que se pisan con estas transformaciones (matrices 4×4 de la escena, por
/// columnas, una por pieza). Los pasadores no cuentan
#[tauri::command]
pub async fn articulated_check_pose(app: AppHandle, transforms: Vec<[f64; 16]>) -> Result<Vec<[usize; 2]>, String> {
    in_background(app, move |state| {
        let k = mm_per_unit(state);
        with_rig(state, |r, pieces| {
            // Escena → mm con Z arriba: A' = R·A·Rᵀ, t' = k·R·t, con R(x, y, z) = (x, −z, y)
            let rot = |v: [f64; 3]| [v[0], -v[2], v[1]];
            let to_print = |m: &[f64; 16]| -> [f64; 12] {
                let col = |c: usize| rot([m[4 * c], m[4 * c + 1], m[4 * c + 2]]);
                // Columnas de R·A·R⁻¹: R⁻¹ manda X→X, Y→−Z, Z→Y
                let (cx, cy, cz) = (col(0), {
                    let c = col(2);
                    [-c[0], -c[1], -c[2]]
                }, col(1));
                let t = rot([m[12], m[13], m[14]]);
                [cx[0], cx[1], cx[2], cy[0], cy[1], cy[2], cz[0], cz[1], cz[2], k * t[0], k * t[1], k * t[2]]
            };
            let mats: Vec<[f64; 12]> = transforms.iter().map(to_print).collect();
            Ok(colliding_print(r, pieces, k, &mats)?.into_iter().map(|(a, b)| [a, b]).collect())
        })
    })
    .await
}

/// Pares de piezas que se pisan con matrices en mm, Z arriba (sin los pasadores)
fn colliding_print(r: &mut ArticulatedRig, pieces: &[p3d::LabeledPiece], k: f64, mats: &[[f64; 12]]) -> Result<Vec<(usize, usize)>, String> {
    if r.checker.is_none() {
        let meshes: Vec<pinocchio_mesh::Mesh> = pieces.iter().map(|p| to_print_space(&p.mesh, k)).collect();
        r.checker = Some(p3d::PoseChecker::new(&meshes).map_err(|e| e.to_string())?);
    }
    let solid: Vec<usize> = (0..pieces.len()).filter(|&i| r.owner[i].is_none()).collect();
    let pairs: Vec<(usize, usize)> = solid.iter().enumerate().flat_map(|(n, &a)| solid[n + 1..].iter().map(move |&b| (a, b))).collect();
    r.checker.as_ref().unwrap().colliding(mats, &pairs).map_err(|e| e.to_string())
}

// ═══════════════════════════════════════════════════════════════════════════
// PARA LA IA: PROPONER, MEDIR, PROBAR UNA POSE Y HOJA DE ARMADO
// ═══════════════════════════════════════════════════════════════════════════

/// Una articulación que conviene poner, sacada del esqueleto
#[derive(Debug, Clone, Serialize)]
pub struct Suggested {
    /// Articulación del esqueleto y su hija
    pub bone: String,
    pub child: String,
    pub kind: p3d::MechanismKind,
    /// La franja encontrada (escena), con su ancho en mm
    pub band: BandInput,
    /// Bisagra: giro del eje automático para que doble como el esqueleto (grados)
    pub hinge_turn_deg: f64,
    /// Lugar para el mecanismo (mm)
    pub room_mm: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SuggestResult {
    pub joints: Vec<Suggested>,
    /// Huesos donde no se puso (muy finos o no se pudo cortar), con el motivo
    pub skipped: Vec<(String, String)>,
}

/// Qué tipo de articulación va en una cadena del esqueleto, por el nombre de sus huesos
enum ChainRole {
    /// Rótula en la base y bisagras en las del medio (patas, brazos, alas)
    Limb,
    /// Eslabones en todas (colas, tentáculos, trompas)
    Chain,
    /// Rótula en la base (cuello y cabeza)
    Head,
    /// Nada (dedos, orejas, ojos…)
    Skip,
}

fn chain_role(names: &[&str]) -> ChainRole {
    let has = |words: &[&str]| names.iter().any(|n| {
        let n = n.to_lowercase();
        words.iter().any(|w| n.contains(w))
    });
    if has(&["finger", "thumb", "toe", "digit", "dedo", "pulgar", "ear", "oreja", "eye", "ojo", "jaw", "mandib", "mouth", "boca", "antenna", "antena", "horn", "cuerno", "fang", "colmillo"]) {
        ChainRole::Skip
    } else if has(&["tail", "cola", "tentacle", "tentac", "trunk", "trompa", "abdomen"]) {
        ChainRole::Chain
    } else if has(&["head", "cabeza", "neck", "cuello", "skull"]) {
        ChainRole::Head
    } else {
        ChainRole::Limb
    }
}

/// Cadenas sin ramas que salen de una ramificación (o de la raíz) y terminan en una punta: cada
/// una es (articulaciones de la base a la punta). Como `analyzeBody` de la app, más simple
fn skeleton_chains(bones: &[crate::commands::BoneData]) -> Vec<Vec<usize>> {
    let n = bones.len();
    let mut children = vec![Vec::new(); n];
    for (i, b) in bones.iter().enumerate() {
        if let Some(p) = b.parent.filter(|&p| p < n) {
            children[p].push(i);
        }
    }
    let starts: Vec<usize> = (0..n).filter(|&i| bones[i].parent.is_some_and(|p| p < n && (children[p].len() >= 2 || bones[p].parent.is_none()))).collect();
    starts
        .into_iter()
        .map(|s| {
            let mut chain = vec![s];
            let mut cur = s;
            while children[cur].len() == 1 {
                cur = children[cur][0];
                chain.push(cur);
            }
            chain
        })
        .filter(|c| c.len() >= 2)
        .collect()
}

/// Propone articulaciones desde el esqueleto del modelo (como «Proponer desde el esqueleto»)
pub(crate) fn articulated_suggest_impl(state: &AppState) -> Result<SuggestResult, String> {
    let skel = crate::commands::skeleton_data_impl(state).map_err(|_| "El modelo no tiene esqueleto: ponle uno en la sección Esqueleto".to_string())?;
    let bones = &skel.bones;
    let (mesh, k) = model_mm(state)?;
    let pos = |i: usize| bones[i].position;
    let sub = |a: [f64; 3], b: [f64; 3]| Vector3::new(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    let mut out = SuggestResult { joints: Vec::new(), skipped: Vec::new() };
    let try_add = |chain: &[usize], at: usize, kind: p3d::MechanismKind, starts: &[f64], axis: Option<Vector3>, out: &mut SuggestResult| {
        let (j, c) = (chain[at], chain[at + 1]);
        let input = ProposalInput { from: pos(j), to: pos(c), starts: starts.to_vec() };
        let name = bones[j].name.clone();
        let Some(v) = band_along(&mesh, k, &input) else {
            out.skipped.push((name, "el plano no toca el modelo".into()));
            return;
        };
        if let Some(issue) = &v.issue {
            out.skipped.push((name, issue.to_string()));
            return;
        }
        let room = v.inner_diameter_mm - 2.0 * 1.6;
        if room < 3.0 {
            out.skipped.push((name, "muy delgado para un mecanismo".into()));
            return;
        }
        // Encima de otra ya propuesta (a menos de un cuarto del hueso): no
        let bone_len = sub(pos(c), pos(j)).length();
        if out.joints.iter().any(|s| sub(s.band.center, v.band.center).length() < 0.25 * bone_len) {
            return;
        }
        // Eje de la bisagra (escena) → giro del eje automático (en mm, Z arriba)
        let hinge_turn_deg = axis
            .map(|a| {
                let a = dir_in([a.x(), a.y(), a.z()]);
                let n = dir_in(v.band.normal);
                let (x, y) = (p3d::hinge_axis(n, 0.0), p3d::hinge_axis(n, 90.0));
                let dot = |u: [f64; 3]| u[0] * a[0] + u[1] * a[1] + u[2] * a[2];
                dot(y).atan2(dot(x)).to_degrees().round()
            })
            .unwrap_or(0.0);
        out.joints.push(Suggested { bone: name, child: bones[c].name.clone(), kind, band: v.band, hinge_turn_deg, room_mm: room });
    };
    for chain in skeleton_chains(bones) {
        let names: Vec<&str> = chain.iter().map(|&i| bones[i].name.as_str()).collect();
        match chain_role(&names) {
            ChainRole::Skip => {}
            ChainRole::Head => try_add(&chain, 0, p3d::MechanismKind::Ball, &[0.0, 0.15, 0.3], None, &mut out),
            ChainRole::Chain => {
                for at in 0..chain.len() - 1 {
                    try_add(&chain, at, p3d::MechanismKind::Link, &[0.0, 0.15, 0.3], None, &mut out);
                }
            }
            ChainRole::Limb => {
                try_add(&chain, 0, p3d::MechanismKind::Ball, &[0.0, 0.12, 0.25, 0.4], None, &mut out);
                for at in 1..chain.len() - 1 {
                    let din = sub(pos(chain[at]), pos(chain[at - 1]));
                    let dout = sub(pos(chain[at + 1]), pos(chain[at]));
                    let bend = din.cross(&dout);
                    // Dobla en el plano del hueso doblado; si está recto, de lado a lado (X del modelo)
                    let axis = if bend.length() > 0.05 * din.length() * dout.length() { bend.normalize() } else { Vector3::new(1.0, 0.0, 0.0) };
                    try_add(&chain, at, p3d::MechanismKind::Hinge, &[0.0, 0.1, 0.2, 0.3], Some(axis), &mut out);
                }
            }
        }
    }
    Ok(out)
}

/// Cuánto dobla cada articulación armada
#[derive(Debug, Clone, Serialize)]
pub struct JointBend {
    pub joint: usize,
    pub kind: p3d::MechanismKind,
    pub parent: String,
    pub child: String,
    pub limits: Vec<p3d::BendLimit>,
}

/// Mide cuánto dobla cada articulación de las piezas armadas (la pieza que cuelga contra su madre)
pub(crate) fn articulated_bend_all_impl(state: &AppState) -> Result<Vec<JointBend>, String> {
    let k = mm_per_unit(state);
    with_rig(state, |r, pieces| {
        if r.joints.is_empty() {
            return Err("La figura está armada en una sola pieza: aplica las articulaciones sin «ya armada» para medir".into());
        }
        r.joints
            .iter()
            .enumerate()
            .map(|(i, j)| {
                let built = p3d::JointBuild {
                    parent: to_print_space(&pieces[j.parent].mesh, k),
                    child: to_print_space(&pieces[j.child].mesh, k),
                    extras: Vec::new(),
                    size: if j.size > 0.0 { j.size } else { 5.0 },
                    kind: j.kind,
                    pivot: point_in(j.pivot, k),
                    axis: dir_in(j.axis),
                    side: dir_in(j.side),
                    reach: if j.reach > 0.0 { j.reach } else { 30.0 },
                    notes: Vec::new(),
                };
                let limits = p3d::bend_range(&built).map_err(|e| e.to_string())?;
                Ok(JointBend { joint: i + 1, kind: j.kind, parent: pieces[j.parent].label.clone(), child: pieces[j.child].label.clone(), limits })
            })
            .collect()
    })
}

/// Giro de una articulación en una pose: cuánto dobla y hacia dónde (alrededor de la franja, 0 =
/// hacia el lado de referencia; en la bisagra, el signo dice hacia qué lado)
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PoseTurn {
    pub joint: usize,
    pub angle_deg: f64,
    #[serde(default)]
    pub toward_deg: f64,
}

/// Qué piezas chocan con la figura en esa pose (las articulaciones que no se nombran quedan rectas)
pub(crate) fn articulated_pose_check_impl(state: &AppState, pose: &[PoseTurn]) -> Result<Vec<[String; 2]>, String> {
    let k = mm_per_unit(state);
    with_rig(state, |r, pieces| {
        if r.joints.is_empty() {
            return Err("La figura está armada en una sola pieza: no se puede mover".into());
        }
        let v = |a: [f64; 3]| Vector3::new(a[0], a[1], a[2]);
        // Matriz 3×4 por columnas en mm, Z arriba; se compone madre · giro alrededor del centro
        type M = [[f64; 4]; 3];
        let ident: M = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
        let mul = |a: &M, b: &M| -> M {
            let mut o = [[0.0; 4]; 3];
            for i in 0..3 {
                for j in 0..4 {
                    o[i][j] = (0..3).map(|t| a[i][t] * b[t][j]).sum::<f64>() + if j == 3 { a[i][3] } else { 0.0 };
                }
            }
            o
        };
        let rot_about = |p: Vector3, axis: Vector3, deg: f64| -> M {
            let u = axis.normalize();
            let (s, c) = deg.to_radians().sin_cos();
            let t = 1.0 - c;
            let (x, y, z) = (u.x(), u.y(), u.z());
            let r3 = [[c + x * x * t, x * y * t - z * s, x * z * t + y * s], [y * x * t + z * s, c + y * y * t, y * z * t - x * s], [z * x * t - y * s, z * y * t + x * s, c + z * z * t]];
            let pv = [p.x(), p.y(), p.z()];
            let mut m = [[0.0; 4]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    m[i][j] = r3[i][j];
                }
                m[i][3] = pv[i] - (0..3).map(|j| r3[i][j] * pv[j]).sum::<f64>();
            }
            m
        };
        let mut mats: Vec<M> = vec![ident; pieces.len()];
        for (i, j) in r.joints.iter().enumerate() {
            let turn = pose.iter().find(|t| t.joint == i + 1);
            let local = match turn {
                Some(t) if t.angle_deg != 0.0 => {
                    let (pivot, z, x) = (v(point_in(j.pivot, k)), v(dir_in(j.axis)), v(dir_in(j.side)));
                    let axis = match j.kind {
                        p3d::MechanismKind::Hinge => x,
                        p3d::MechanismKind::Swivel => z,
                        _ => {
                            let a = t.toward_deg.to_radians();
                            let d = x * a.cos() + z.cross(&x) * a.sin();
                            z.cross(&d)
                        }
                    };
                    rot_about(pivot, axis, t.angle_deg)
                }
                _ => ident,
            };
            mats[j.child] = mul(&mats[j.parent], &local);
        }
        for (i, o) in r.owner.iter().enumerate() {
            if let Some(o) = o {
                mats[i] = mats[*o];
            }
        }
        let flat: Vec<[f64; 12]> = mats.iter().map(|m| [m[0][0], m[1][0], m[2][0], m[0][1], m[1][1], m[2][1], m[0][2], m[1][2], m[2][2], m[0][3], m[1][3], m[2][3]]).collect();
        let hits = colliding_print(r, pieces, k, &flat)?;
        Ok(hits.into_iter().map(|(a, b)| [pieces[a].label.clone(), pieces[b].label.clone()]).collect())
    })
}

/// Escribe la hoja de armado (HTML) de las piezas armadas
pub(crate) fn articulated_sheet_impl(state: &AppState, path: &str) -> Result<usize, String> {
    let html = with_rig(state, |r, pieces| {
        if r.joints.is_empty() {
            return Err("La figura está armada en una sola pieza: no hace falta hoja de armado".into());
        }
        let esc = |x: &str| x.replace('&', "&amp;").replace('<', "&lt;");
        let name = |i: usize| esc(&pieces[i].label);
        let steps: Vec<String> = r
            .joints
            .iter()
            .map(|j| {
                let (child, parent) = (name(j.child), name(j.parent));
                match j.kind {
                    p3d::MechanismKind::Hinge => {
                        let pin: Vec<String> = j.pins.iter().map(|&p| format!("«{}»", name(p))).collect();
                        if pin.is_empty() {
                            format!("Pon la lengüeta de «{child}» entre las dos mejillas de «{parent}» y pasa un pasador por los agujeros.")
                        } else {
                            format!("Pon la lengüeta de «{child}» entre las dos mejillas de «{parent}» y pasa {} por los agujeros (sirve también un trozo de filamento de 1,75 mm).", pin.join(", "))
                        }
                    }
                    p3d::MechanismKind::Swivel => format!("Empuja el eje de «{child}» en el agujero de «{parent}» hasta que la cabeza pase y quede girando."),
                    _ => format!("Empuja la bola de «{child}» en la copa de «{parent}» hasta que entre con un clic."),
                }
            })
            .collect();
        Ok(format!(
            "<!doctype html><html lang=\"es\"><head><meta charset=\"utf-8\"><title>Hoja de armado</title>\n<style>body{{font:16px/1.5 system-ui,sans-serif;max-width:720px;margin:2rem auto;padding:0 1rem;color:#222}}h1{{font-size:1.5rem}}li{{margin:.6rem 0}}.pieces{{columns:2;font-size:.95rem;color:#444}}</style></head><body>\n<h1>Hoja de armado</h1>\n<p>Cada pieza lleva un número. Arma en este orden; si una unión entra muy dura, lija un poco la bola o el eje.</p>\n<h2>Piezas</h2><ul class=\"pieces\">{}</ul>\n<h2>Pasos</h2><ol>{}</ol></body></html>",
            (0..pieces.len()).map(|i| format!("<li>{}</li>", name(i))).collect::<String>(),
            steps.iter().map(|s| format!("<li>{s}</li>")).collect::<String>()
        ))
    })?;
    std::fs::write(path, &html).map_err(|e| format!("No se pudo escribir la hoja de armado: {e}"))?;
    Ok(html.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::BoneData;

    fn bone(name: &str, position: [f64; 3], parent: Option<usize>) -> BoneData {
        BoneData { name: name.into(), position, parent, is_leaf: false }
    }

    #[test]
    fn cadenas_y_papeles_del_esqueleto() {
        let bones = vec![
            bone("hips", [0.0, 10.0, 0.0], None),
            bone("spine", [0.0, 13.0, 0.0], Some(0)),
            bone("neck", [0.0, 16.0, 0.0], Some(1)),
            bone("head", [0.0, 18.0, 0.0], Some(2)),
            bone("shoulder_l", [-2.0, 15.0, 0.0], Some(1)),
            bone("elbow_l", [-4.0, 12.0, 0.0], Some(4)),
            bone("hand_l", [-5.0, 9.0, 0.0], Some(5)),
            bone("finger_l", [-5.5, 8.0, 0.0], Some(6)),
            bone("thumb_l", [-5.0, 8.0, 0.5], Some(6)),
            bone("hip_l", [-1.0, 10.0, 0.0], Some(0)),
            bone("knee_l", [-1.0, 5.0, 0.4], Some(9)),
            bone("foot_l", [-1.0, 0.0, 0.0], Some(10)),
            bone("tail_1", [0.0, 10.0, -1.0], Some(0)),
            bone("tail_2", [0.0, 9.0, -3.0], Some(12)),
        ];
        let chains = skeleton_chains(&bones);
        let names: Vec<Vec<&str>> = chains.iter().map(|c| c.iter().map(|&i| bones[i].name.as_str()).collect()).collect();
        assert!(names.contains(&vec!["hip_l", "knee_l", "foot_l"]), "{names:?}");
        assert!(names.contains(&vec!["neck", "head"]), "{names:?}");
        // El brazo termina en la mano (ramifica en dedos); los dedos son cadenas aparte
        assert!(names.contains(&vec!["shoulder_l", "elbow_l", "hand_l"]), "{names:?}");
        assert!(names.contains(&vec!["tail_1", "tail_2"]), "{names:?}");
        assert!(matches!(chain_role(&["hip_l", "knee_l", "foot_l"]), ChainRole::Limb));
        assert!(matches!(chain_role(&["neck", "head"]), ChainRole::Head));
        assert!(matches!(chain_role(&["tail_1", "tail_2"]), ChainRole::Chain));
        assert!(matches!(chain_role(&["finger_l"]), ChainRole::Skip));
    }
}
