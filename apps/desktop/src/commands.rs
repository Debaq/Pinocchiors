//! Comandos Tauri para la aplicación Pinocchio
//!
//! Fase 1: Import/Export multi-formato usando converter-*
//! Fase 2: Retopología con QuadriFlow

use crate::animation;
use crate::state::{AppState, SkeletonTransformParams, SkeletonType};
use converter_scene::{IndexData, Scene, VertexAttribute};
use pinocchio_attachment::Attachment;
use pinocchio_core::{autorig_with_progress, transfer_weights, AutorigStage, PinocchioConfig, PinocchioOutput, SkeletonFit};
use pinocchio_mesh::Mesh;
use pinocchio_math::Vector3;
use pinocchio_skeleton::{
    BasicSkeleton, BirdSkeleton, Bone, CentaurSkeleton, HorseSkeleton, HumanSkeleton,
    MechSkeleton, QuadSkeleton, SerpentSkeleton, SpiderSkeleton, Skeleton,
};
use quadriflow_core::{remesh_with_callback, Rebuild, RemeshConfig, Symmetry};
use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tauri::{ipc::{Channel, Response}, AppHandle, Manager, State};

// Repair & Print3D
use pinocchio_repair::{self, AnalysisConfig as RepairAnalysisConfig, RepairConfig, HoleFillConfig};
use pinocchio_print3d::{self, SubdivideConfig, SubdivideStrategy};

// USDZ export
use converter_usda::{UsdaExportOptions, write_usdz};

// ═══════════════════════════════════════════════════════════════════════════
// TYPES
// ═══════════════════════════════════════════════════════════════════════════

/// Información de la malla cargada
#[derive(Debug, Clone, Serialize)]
pub struct MeshInfo {
    pub num_vertices: usize,
    pub num_faces: usize,
    pub num_meshes: usize,
    pub has_normals: bool,
    pub has_uvs: bool,
    pub has_materials: bool,
    pub bounding_box: BoundingBox,
    pub format: String,
    /// Esqueleto y animaciones que trae el archivo (glTF con skin)
    pub rig: Option<ImportedRigInfo>,
    /// Texturas sueltas que se pusieron en los materiales (`normales: x.png → Casco`)
    pub textures: Vec<String>,
    /// Texturas elegidas que no se usaron y por qué
    pub textures_skipped: Vec<String>,
}

/// Rig del archivo importado: el esqueleto y los pesos quedan en el estado
#[derive(Debug, Clone, Serialize)]
pub struct ImportedRigInfo {
    pub num_bones: usize,
    pub clips: Vec<crate::imported_rig::ClipDto>,
}

/// Bounding box serializable
#[derive(Debug, Clone, Serialize)]
pub struct BoundingBox {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// Datos de la malla para Three.js
#[derive(Debug, Clone)]
pub struct MeshData {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub indices: Vec<u32>,
    pub uvs: Option<Vec<f32>>,
    /// Rangos de índices por material: `[inicio, cantidad, material]`
    /// (`u32::MAX` = sin material)
    pub groups: Vec<[u32; 3]>,
    /// Nodo del archivo de cada grupo (`u32::MAX` = sin nodo), para el
    /// Outliner: ocultar, resaltar y elegir por nodo
    pub group_nodes: Vec<u32>,
    /// Caras de la malla de 4 índices (un triángulo repite el último), para
    /// el alambre sin diagonales; vacío si la escena no tiene quads
    pub quad_indices: Vec<u32>,
    /// Por grupo, 1 si las normales las calculó el programa (malla soldada:
    /// pieza del CAD, STL...) y no vienen del archivo: el visor suaviza
    /// solo hasta un ángulo, así las aristas vivas se ven vivas
    pub group_computed_normals: Vec<u32>,
    /// Por vértice, 1 si toca una arista viva (o de más de dos caras) de un
    /// grupo con normales calculadas: los triángulos que lo tocan se dibujan
    /// planos. Vacío si ningún grupo tiene normales calculadas
    pub creases: Vec<f32>,
}

/// Empaqueta una malla para el visor en binario (little-endian, todo en
/// palabras de 4 bytes para que el frontend lo lea con typed arrays sin
/// copiar). Con JSON, una malla de un millón de caras son decenas de MB de
/// texto que serializar y parsear en el hilo de la ventana.
///
/// Cabecera `u32 × 4`: vértices, índices, 1 si hay UVs, índices de quads.
/// Luego: posiciones `f32 × 3V`, normales `f32 × 3V`, UVs `f32 × 2V` (si
/// hay), índices `u32`, índices de quads `u32`.
fn pack_mesh(positions: &[f32], normals: &[f32], uvs: Option<&[f32]>, indices: &[u32], quad_indices: &[u32]) -> Vec<u8> {
    let words = 4 + positions.len() + normals.len() + uvs.map_or(0, |u| u.len()) + indices.len() + quad_indices.len();
    let mut out = Vec::with_capacity(words * 4);
    let header = [(positions.len() / 3) as u32, indices.len() as u32, uvs.is_some() as u32, quad_indices.len() as u32];
    for w in header {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for f in positions.iter().chain(normals).chain(uvs.unwrap_or(&[])) {
        out.extend_from_slice(&f.to_le_bytes());
    }
    for i in indices.iter().chain(quad_indices) {
        out.extend_from_slice(&i.to_le_bytes());
    }
    out
}

impl MeshData {
    /// [`pack_mesh`] y al final, si hay, los grupos por material: `u32`
    /// cantidad y luego `[inicio, cantidad, material]` por grupo; después, si
    /// hay, el nodo de cada grupo (`u32` por grupo)
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut out = pack_mesh(&self.positions, &self.normals, self.uvs.as_deref(), &self.indices, &self.quad_indices);
        append_groups(&mut out, &self.groups);
        if !self.groups.is_empty() && self.group_nodes.len() == self.groups.len() {
            for node in &self.group_nodes {
                out.extend_from_slice(&node.to_le_bytes());
            }
            // Y después, si están, las normales calculadas de cada grupo y
            // las aristas vivas por vértice (`f32` por vértice)
            if self.group_computed_normals.len() == self.groups.len() {
                for flag in &self.group_computed_normals {
                    out.extend_from_slice(&flag.to_le_bytes());
                }
                if self.creases.len() * 3 == self.positions.len() {
                    for c in &self.creases {
                        out.extend_from_slice(&c.to_le_bytes());
                    }
                }
            }
        }
        out
    }
}

/// Grupos por material al final de [`pack_mesh`] (nada si no hay)
fn append_groups(out: &mut Vec<u8>, groups: &[[u32; 3]]) {
    if !groups.is_empty() {
        out.extend_from_slice(&(groups.len() as u32).to_le_bytes());
        for w in groups.iter().flatten() {
            out.extend_from_slice(&w.to_le_bytes());
        }
    }
}

/// Preset de esqueleto
#[derive(Debug, Clone, Serialize)]
pub struct SkeletonPreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub num_bones: usize,
    /// Grupo en la lista: "primates", "mammals", "birds", "reptiles",
    /// "aquatic", "invertebrates", "fantasy", "other"
    pub category: String,
    /// Forma base del plan (para su dibujo), si viene de un plan
    pub shape: Option<String>,
}

/// Datos del esqueleto para visualización
#[derive(Debug, Clone, Serialize)]
pub struct SkeletonData {
    pub bones: Vec<BoneData>,
    pub edges: Vec<[usize; 2]>,
    /// Centro de escala y rotación del esqueleto visible, si está transformado
    /// (si no, el visor usa el centro de su caja, que es lo que se elegiría)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pivot: Option<[f64; 3]>,
}

/// Datos de un hueso
#[derive(Debug, Clone, Serialize)]
pub struct BoneData {
    pub name: String,
    pub position: [f64; 3],
    pub parent: Option<usize>,
    pub is_leaf: bool,
}

/// Configuración del autorig
#[derive(Debug, Clone, Deserialize)]
pub struct AutorigConfig {
    pub quality: String,
    pub diffusion_weight: Option<f64>,
    pub max_influences: Option<usize>,
}

/// Envía un mensaje de progreso (los errores de envío se ignoran: la
/// ventana puede haberse cerrado)
pub(crate) fn report(channel: &Channel<Progress>, stage: &str, percent: u32, message: impl Into<String>) {
    let _ = channel.send(Progress { stage: stage.to_string(), percent, message: message.into() });
}

/// Mensaje de progreso
#[derive(Debug, Clone, Serialize)]
pub struct Progress {
    pub stage: String,
    pub percent: u32,
    pub message: String,
}

/// Datos de los pesos para visualización
#[derive(Debug, Clone)]
pub struct WeightsData {
    pub num_vertices: usize,
    pub num_bones: usize,
    pub bone_names: Vec<String>,
    /// Por vértice, `max_influences` pares (hueso, peso)
    pub weights: Vec<f32>,
    pub max_influences: usize,
}

impl WeightsData {
    /// Binario little-endian: cabecera `u32 × 4` (vértices, huesos,
    /// influencias, bytes de nombres), nombres en UTF-8 separados por `\n` y
    /// rellenos a múltiplo de 4, y los pares `f32`.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut names = self.bone_names.join("\n").into_bytes();
        let names_len = names.len();
        names.resize(names_len.div_ceil(4) * 4, 0);
        let mut out = Vec::with_capacity(16 + names.len() + self.weights.len() * 4);
        for w in [self.num_vertices, self.num_bones, self.max_influences, names_len] {
            out.extend_from_slice(&(w as u32).to_le_bytes());
        }
        out.extend_from_slice(&names);
        for f in &self.weights {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out
    }
}

/// Configuración de exportación
#[derive(Debug, Clone, Deserialize)]
pub struct ExportConfig {
    pub format: String,
    pub path: String,
    pub include_skeleton: Option<bool>,
    /// Exportar el rig (esqueleto + pesos de skinning) del autorig
    pub include_weights: Option<bool>,
    /// Exportar la malla retopologizada en vez de la original
    pub use_retopology: Option<bool>,
    /// Reempaquetar el mapa UV lo más apretado posible y re-hornear sus
    /// texturas (se pinta sobre el mapa legible y se exporta el compacto)
    pub compact_uv: Option<bool>,
    pub texture_quality: Option<u8>,
    pub max_texture_size: Option<u32>,
    pub optimize_geometry: Option<bool>,
    pub generate_normals: Option<bool>,
    pub flatten_transforms: Option<bool>,
    pub scale_factor: Option<f64>,
    pub strip_unused: Option<bool>,
    pub export_animations: Option<bool>,
    /// Fracción de triángulos a conservar (0-1], solo glTF/GLB
    pub simplify_ratio: Option<f32>,
    /// Desviación máxima de la reducción, relativa al tamaño del modelo
    pub simplify_error: Option<f32>,
    /// Comprimir la geometría con Draco, solo glTF/GLB
    pub draco: Option<bool>,
    /// Nivel de compresión Draco 0-10
    pub draco_level: Option<u8>,
    /// Bits de cuantización de las posiciones (precisión de la geometría)
    pub draco_position_bits: Option<u8>,
    // USDZ y USDA
    pub arkit_compatible: Option<bool>,
    /// Separar la textura ORM en oclusión, rugosidad y metal
    pub split_orm_channels: Option<bool>,
    pub fps: Option<f64>,
    /// Animaciones de la línea de tiempo (solo con el rig)
    pub animations: Option<Vec<animation::AnimationClip>>,
    /// Exportar solo el esqueleto con sus animaciones, sin malla (glTF/GLB)
    pub skeleton_only: Option<bool>,
    /// Con `skeleton_only`: una figura por hueso para verlo en cualquier visor
    pub bone_shapes: Option<bool>,
    /// Huesos que no deforman: su peso pasa al primer ancestro que sí
    pub non_deforming: Option<Vec<usize>>,
    /// `extras` de glTF por nombre de nodo: límites de giro y datos del rig
    pub node_extras: Option<HashMap<String, serde_json::Value>>,
}

/// Resultado de exportación
#[derive(Debug, Clone, Serialize)]
pub struct ExportResult {
    pub success: bool,
    pub path: String,
    pub message: String,
    pub files_created: Vec<String>,
    /// Suma del tamaño de los archivos escritos, en bytes
    pub total_bytes: u64,
}

/// Formatos de importación soportados
#[derive(Debug, Clone, Serialize)]
pub struct SupportedFormats {
    pub import: Vec<FormatInfo>,
    pub export: Vec<FormatInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FormatInfo {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub description: String,
}

/// Configuración de retopología
#[derive(Debug, Clone, Deserialize)]
pub struct RetopologyConfig {
    /// Número objetivo de quads
    pub target_quads: usize,
    /// Preservar bordes agudos
    pub preserve_sharp: Option<bool>,
    /// Ángulo de detección de bordes agudos (grados)
    pub sharp_angle: Option<f32>,
    /// Iteraciones de suavizado de los campos por nivel
    pub smooth_iterations: Option<usize>,
    /// Reconstrucción de mallas rotas: "auto", "always" o "never"
    pub rebuild: Option<String>,
    /// Alineación a las direcciones de curvatura (0 = nada, 1 = completa)
    pub curvature_alignment: Option<f64>,
    /// Quads más chicos donde la pieza es más delgada que un quad
    pub adaptive_density: Option<bool>,
    /// Simetría espejo: "none", "x", "y" o "z"
    pub symmetry: Option<String>,
    /// Los quads siguen las costuras de UV (por defecto sí; solo si el
    /// modelo tiene UV)
    pub follow_seams: Option<bool>,
    /// Retopologizar cada objeto (material) por separado, con su parte de los
    /// quads (por defecto sí cuando hay más de uno)
    pub per_object: Option<bool>,
}

impl RetopologyConfig {
    fn to_remesh_config(&self) -> Result<RemeshConfig, String> {
        let defaults = RemeshConfig::default();
        let rebuild = match self.rebuild.as_deref() {
            None | Some("auto") => Rebuild::Auto,
            Some("always") => Rebuild::Always,
            Some("never") => Rebuild::Never,
            Some(other) => return Err(format!("Reconstrucción desconocida: {other}")),
        };
        let symmetry = match self.symmetry.as_deref() {
            None | Some("none") => Symmetry::None,
            Some("x") => Symmetry::X,
            Some("y") => Symmetry::Y,
            Some("z") => Symmetry::Z,
            Some(other) => return Err(format!("Simetría desconocida: {other}")),
        };
        Ok(RemeshConfig {
            target_faces: self.target_quads,
            preserve_sharp: self.preserve_sharp.unwrap_or(defaults.preserve_sharp),
            sharp_angle: self.sharp_angle.map_or(defaults.sharp_angle, |a| (a as f64).to_radians()),
            smooth_iterations: self.smooth_iterations.unwrap_or(defaults.smooth_iterations),
            rebuild,
            curvature_alignment: self.curvature_alignment.unwrap_or(defaults.curvature_alignment).clamp(0.0, 1.0),
            adaptive_density: self.adaptive_density.unwrap_or(defaults.adaptive_density),
            symmetry,
            preserve_seams: self.follow_seams.unwrap_or(true),
        })
    }
}

/// Calidad de la malla de quads (ver `quadriflow_core::QualityReport`)
#[derive(Debug, Clone, Serialize)]
pub struct QuadQuality {
    /// Porcentaje de vértices interiores con valencia distinta de 4
    pub irregular_percent: f64,
    /// Quads con una esquina plegada
    pub folded_quads: usize,
    /// Quads deformes (alguna esquina fuera de ~30°–150°)
    pub poor_quads: usize,
    /// Quads con un lado más de 5 veces el otro
    pub stretched_quads: usize,
    /// Desviación media de los ángulos respecto de 90°, en grados
    pub mean_angle_deviation: f64,
    /// Distancia máxima a la malla original, en % de su diagonal
    pub max_distance_percent: Option<f64>,
}

impl From<quadriflow_core::QualityReport> for QuadQuality {
    fn from(r: quadriflow_core::QualityReport) -> Self {
        Self {
            irregular_percent: r.irregular_percent(),
            folded_quads: r.folded_quads,
            poor_quads: r.poor_quads,
            stretched_quads: r.stretched_quads,
            mean_angle_deviation: r.mean_angle_deviation,
            max_distance_percent: r.max_distance.map(|d| 100.0 * d),
        }
    }
}

/// Información del resultado de retopología
#[derive(Debug, Clone, Serialize)]
pub struct QuadMeshInfo {
    pub num_vertices: usize,
    pub num_quads: usize,
    pub bounding_box: BoundingBox,
    pub quality: QuadQuality,
    /// Caras que cruzan una costura del mapa UV original; `None` si el modelo
    /// no tenía UV
    pub uv_seam_faces: Option<usize>,
    /// Había rig y pasó a la malla nueva (mismo esqueleto, pesos trasladados)
    pub rig_kept: bool,
    /// Un renglón por objeto si se retopologizó por objeto
    pub objects: Vec<RetopologyObject>,
}

/// Resultado de retopologizar un objeto
#[derive(Debug, Clone, Serialize)]
pub struct RetopologyObject {
    pub name: String,
    pub faces_in: usize,
    pub target: usize,
    pub quads: usize,
    /// Por qué el objeto no está en la malla nueva
    pub error: Option<String>,
}

/// Datos de la malla de quads para Three.js
/// Los quads se triangulan para renderizado
#[derive(Debug, Clone)]
pub struct QuadMeshData {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    /// UV por vértice si la malla tiene piel
    pub uvs: Option<Vec<f32>>,
    pub indices: Vec<u32>,
    /// Índices de quads originales (para visualización de wireframe)
    pub quad_indices: Vec<u32>,
    /// Con piel, los triángulos van ordenados por material de la piel:
    /// `[inicio, cantidad, material]` (`u32::MAX` = sin material)
    pub groups: Vec<[u32; 3]>,
}

/// Ejecuta `f` en un hilo de trabajo con acceso al estado.
///
/// Los comandos síncronos de Tauri corren en el hilo de la ventana: cualquier
/// trabajo pesado ahí congela la interfaz. Los comandos que tocan la malla
/// pasan por aquí.
pub(crate) async fn in_background<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppState) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let state_app = app.clone();
    match tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>())).await {
        Ok(r) => r,
        Err(e) => {
            // Un pánico: lo derivado del diseño pudo quedar a medias
            state_app.state::<AppState>().after_panic();
            Err(format!("La tarea terminó inesperadamente: {e}"))
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// IMPORT COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Lista los formatos soportados
#[tauri::command]
pub fn get_supported_formats() -> SupportedFormats {
    SupportedFormats {
        import: vec![
            FormatInfo {
                id: "gltf".to_string(),
                name: "glTF/GLB".to_string(),
                extensions: vec!["gltf".to_string(), "glb".to_string()],
                description: "GL Transmission Format (recomendado)".to_string(),
            },
            FormatInfo {
                id: "obj".to_string(),
                name: "Wavefront OBJ".to_string(),
                extensions: vec!["obj".to_string()],
                description: "Formato clásico con soporte MTL".to_string(),
            },
            FormatInfo {
                id: "stl".to_string(),
                name: "STL".to_string(),
                extensions: vec!["stl".to_string()],
                description: "Stereolithography (impresión 3D)".to_string(),
            },
            FormatInfo {
                id: "ply".to_string(),
                name: "PLY".to_string(),
                extensions: vec!["ply".to_string()],
                description: "Stanford Polygon (escaneos con color por vértice)".to_string(),
            },
        ],
        export: vec![
            FormatInfo {
                id: "glb".to_string(),
                name: "GLB".to_string(),
                extensions: vec!["glb".to_string()],
                description: "glTF binario (recomendado)".to_string(),
            },
            FormatInfo {
                id: "gltf".to_string(),
                name: "glTF".to_string(),
                extensions: vec!["gltf".to_string()],
                description: "glTF separado: JSON + .bin".to_string(),
            },
            FormatInfo {
                id: "obj".to_string(),
                name: "Wavefront OBJ".to_string(),
                extensions: vec!["obj".to_string()],
                description: "OBJ + MTL + texturas".to_string(),
            },
            FormatInfo {
                id: "stl".to_string(),
                name: "STL".to_string(),
                extensions: vec!["stl".to_string()],
                description: "Solo geometría (impresión 3D)".to_string(),
            },
            FormatInfo {
                id: "3mf".to_string(),
                name: "3MF".to_string(),
                extensions: vec!["3mf".to_string()],
                description: "Impresión 3D con unidades y colores".to_string(),
            },
            FormatInfo {
                id: "ply".to_string(),
                name: "PLY".to_string(),
                extensions: vec!["ply".to_string()],
                description: "Geometría con color por vértice (escaneo)".to_string(),
            },
            FormatInfo {
                id: "usdz".to_string(),
                name: "USDZ".to_string(),
                extensions: vec!["usdz".to_string()],
                description: "Universal Scene Description (Apple AR)".to_string(),
            },
            FormatInfo {
                id: "usda".to_string(),
                name: "USDA".to_string(),
                extensions: vec!["usda".to_string()],
                description: "Universal Scene Description en texto (con texturas al lado)".to_string(),
            },
            FormatInfo {
                id: "bvh".to_string(),
                name: "BVH".to_string(),
                extensions: vec!["bvh".to_string()],
                description: "Esqueleto y animación (captura de movimiento)".to_string(),
            },
            FormatInfo {
                id: "json".to_string(),
                name: "JSON (pesos)".to_string(),
                extensions: vec!["json".to_string()],
                description: "Pesos de skinning en JSON".to_string(),
            },
        ],
    }
}

/// Importa un modelo 3D (auto-detecta formato). `textures`: archivos
/// elegidos junto al modelo (imágenes de los mapas, el MTL de un OBJ); sin
/// ellos, se buscan texturas sueltas junto al modelo para los mapas que le faltan.
#[tauri::command]
pub async fn import_model(
    app: AppHandle,
    path: String,
    textures: Option<Vec<String>>,
    on_progress: Channel<Progress>,
) -> Result<MeshInfo, String> {
    in_background(app, move |state| import_model_impl(path, textures.unwrap_or_default(), &on_progress, state)).await
}

pub(crate) fn import_model_impl(path: String, extra: Vec<String>, progress: &Channel<Progress>, state: &AppState) -> Result<MeshInfo, String> {
    use converter_obj::maps;

    let path = Path::new(&path);
    report(progress, "reading", 5, "Leyendo archivo...");

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .ok_or("No se puede determinar el formato del archivo")?;

    let extra: Vec<PathBuf> = extra.into_iter().map(PathBuf::from).collect();
    let mtl = extra.iter().find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mtl")));
    let images: Vec<PathBuf> = extra.iter().filter(|p| maps::is_image(p)).cloned().collect();

    report(progress, "decoding", 10, "Decodificando la geometría...");
    // Import usando converter apropiado
    let mut scene = match ext.as_str() {
        "gltf" | "glb" => {
            converter_gltf_io::import_gltf(path)
                .map_err(|e| format!("Error importando glTF: {:?}", e))?
        }
        "obj" => {
            converter_obj::import_obj_with_mtl(path, mtl.map(PathBuf::as_path))
                .map_err(|e| format!("Error importando OBJ: {:?}", e))?
        }
        "stl" => {
            converter_stl::import_stl(path)
                .map_err(|e| format!("Error importando STL: {:?}", e))?
        }
        "ply" => converter_ply::import_ply(path).map_err(|e| format!("Error importando PLY: {e}"))?,
        _ => return Err(format!("Formato no soportado: .{}", ext)),
    };

    report(progress, "textures", 40, "Buscando texturas...");
    let model_name = path.file_stem().map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let attached = if !images.is_empty() {
        maps::attach_textures(&mut scene, &images, &model_name, true)
    } else if matches!(ext.as_str(), "gltf" | "glb" | "obj") {
        maps::attach_textures_from_folder(&mut scene, path)
    } else {
        maps::AttachReport::default()
    };

    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let info = load_scene(scene, name, ext.to_uppercase(), progress, state)?;
    Ok(MeshInfo { textures: attached.attached, textures_skipped: attached.skipped, ..info })
}

/// Deja `scene` como el modelo de trabajo (desde un archivo o el escáner)
pub(crate) fn load_scene(
    scene: Scene,
    name: String,
    format: String,
    progress: &Channel<Progress>,
    state: &AppState,
) -> Result<MeshInfo, String> {
    // Calcular estadísticas
    let (num_vertices, num_faces, has_normals, has_uvs) = calculate_scene_stats(&scene);
    let bbox = calculate_scene_bounds(&scene);

    let info = MeshInfo {
        num_vertices,
        num_faces,
        num_meshes: scene.meshes.len(),
        has_normals,
        has_uvs,
        has_materials: !scene.materials.is_empty(),
        bounding_box: bbox,
        format: format.clone(),
        rig: None,
        textures: Vec::new(),
        textures_skipped: Vec::new(),
    };

    // La malla de edición (half-edge) de un modelo grande tarda segundos y
    // pesa más de 1 GB; el visor no la necesita, así que según la
    // configuración se arma después. Con esqueleto se arma ya: el rig la usa
    let build = if scene.skeletons.is_empty() && num_faces >= crate::mesh_slot::DEFER_FROM_FACES {
        *state.mesh_build.lock().unwrap()
    } else {
        crate::mesh_slot::MeshBuild::Now
    };
    let mut eager = None;
    let rig = match build {
        crate::mesh_slot::MeshBuild::Now => {
            report(progress, "converting", 60, "Preparando malla de edición...");
            let mesh = scene_to_pinocchio_mesh(&scene)?;
            let rig = if scene.skeletons.is_empty() {
                None
            } else {
                report(progress, "rig", 75, "Leyendo esqueleto y animaciones...");
                crate::imported_rig::from_scene(&scene, mesh.num_vertices())
            };
            eager = Some(mesh);
            rig
        }
        _ => {
            report(progress, "converting", 60, "Preparando el visor...");
            if num_vertices == 0 || num_faces == 0 {
                return Err("Escena vacía o sin geometría".to_string());
            }
            None
        }
    };
    report(progress, "done", 90, "Modelo importado");

    // Guardar en estado; la copia del original va al proyecto y permite revertir
    *state.original_model.lock().unwrap() = Some(crate::state::OriginalModel { name, format, scene: scene.clone() });
    *state.last_saved_hash.lock().unwrap() = None;
    *state.last_recovery_hash.lock().unwrap() = None;
    match (eager, build) {
        (Some(mesh), _) => {
            state.mesh.clear();
            *state.mesh.lock().unwrap() = Some(mesh);
            *state.scene.lock().unwrap() = Some(scene);
        }
        (None, crate::mesh_slot::MeshBuild::Lazy) => {
            state.mesh.defer(scene.clone());
            *state.scene.lock().unwrap() = Some(scene);
        }
        (None, _) => {
            state.mesh.build_in_background(scene.clone());
            *state.scene.lock().unwrap() = Some(scene);
        }
    }

    // Descartar resultados, backups y piezas del modelo anterior
    state.reset_derived();

    // El rig del archivo reemplaza al esqueleto anterior; sin rig, el
    // esqueleto elegido se conserva para ajustarlo al modelo nuevo
    let info = match rig {
        Some(rig) => {
            let skeleton = SkeletonType::Custom(rig.skeleton);
            *state.skeleton.lock().unwrap() = Some(skeleton.clone());
            *state.original_skeleton.lock().unwrap() = Some(skeleton);
            *state.skeleton_preset.lock().unwrap() = None;
            *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
            state.rig_on_quad.store(false, std::sync::atomic::Ordering::SeqCst);
            let num_bones = rig.output.attachment.num_bones();
            *state.result.lock().unwrap() = Some(rig.output);
            MeshInfo { rig: Some(ImportedRigInfo { num_bones, clips: rig.clips }), ..info }
        }
        None => info,
    };

    Ok(info)
}

/// Vista previa liviana del modelo (ver [`scene_mesh_preview`]); vacía si el
/// modelo es chico y se carga entero de una vez
#[tauri::command]
pub async fn get_mesh_preview(app: AppHandle) -> Result<Response, String> {
    let bytes = in_background(app, |state| {
        let scene_lock = state.scene.lock().unwrap();
        let scene = scene_lock.as_ref().ok_or("No hay escena cargada")?;
        let (_, faces, _, _) = calculate_scene_stats(scene);
        Ok(if faces >= PREVIEW_FROM_FACES { scene_mesh_preview(scene).to_bytes() } else { Vec::new() })
    })
    .await?;
    Ok(Response::new(bytes))
}

/// Cuándo se arma la malla de edición de un modelo grande: `now`,
/// `background` o `lazy` (Configuración)
#[tauri::command]
pub fn set_mesh_build(app: AppHandle, mode: String) -> Result<(), String> {
    let mode = crate::mesh_slot::MeshBuild::parse(&mode).ok_or_else(|| format!("Modo desconocido: {mode}"))?;
    *app.state::<AppState>().mesh_build.lock().unwrap() = mode;
    Ok(())
}

/// La malla de edición del modelo ya está armada (si no, se arma en segundo plano)
#[tauri::command]
pub fn mesh_edit_ready(app: AppHandle) -> bool {
    app.state::<AppState>().mesh.is_ready()
}

/// Obtiene los datos de la malla para renderizar en Three.js
///
/// La geometría va en espacio mundo y en el mismo orden de vértices que la
/// malla de pinocchio (`scene_to_mesh`), así los pesos se aplican por índice.
#[tauri::command]
pub async fn get_mesh_data(app: AppHandle) -> Result<Response, String> {
    let bytes = in_background(app, |state| get_mesh_data_impl(state).map(|d| d.to_bytes())).await?;
    Ok(Response::new(bytes))
}

pub(crate) fn get_mesh_data_impl(state: &AppState) -> Result<MeshData, String> {
    let scene_lock = state.scene.lock().unwrap();
    let scene = scene_lock.as_ref().ok_or("No hay escena cargada")?;
    Ok(scene_mesh_data(scene))
}

pub(crate) fn scene_mesh_data(scene: &Scene) -> MeshData {
    use rayon::prelude::*;

    /// Lo del visor de una primitiva, con índices locales a ella
    struct PrimData {
        flag: bool,
        creases: Vec<f32>,
        normals: Vec<f32>,
        quads: Vec<u32>,
    }

    let prims = scene.world_primitives();
    let has_uvs = prims.iter().any(|p| p.uvs.is_some());
    let has_quads = scene.has_quads();

    // Cada primitiva se prepara por separado (las aristas vivas y las normales
    // son lo caro) y después se junta en orden
    let per_prim: Vec<PrimData> = prims
        .par_iter()
        .map(|prim| {
            // Normales calculadas, o aristas vivas con los vértices compartidos (un
            // STL arma así sus normales): el visor les marca las aristas vivas
            let sharp = sharp_edges(&prim.positions, &prim.triangles);
            let flag = prim.normals.is_none() || sharp.welded;
            let normals: Vec<f32> = match &prim.normals {
                Some(n) => n.iter().flatten().copied().collect(),
                None => compute_vertex_normals(&prim.positions, &prim.triangles).iter().flatten().copied().collect(),
            };
            let mut quads = Vec::new();
            if has_quads {
                for face in converter_scene::polygons(&prim.triangles, scene.quad_pairs(prim.mesh, prim.primitive)) {
                    let v = face.vertices();
                    quads.extend([v[0], v[1], v[2], v[v.len() - 1]]);
                }
            }
            PrimData { flag, creases: if flag { sharp.vertices } else { Vec::new() }, normals, quads }
        })
        .collect();

    let vertex_count: usize = prims.iter().map(|p| p.positions.len()).sum();
    let index_count: usize = prims.iter().map(|p| p.triangles.len() * 3).sum();
    let mut positions: Vec<f32> = Vec::with_capacity(vertex_count * 3);
    let mut normals: Vec<f32> = Vec::with_capacity(vertex_count * 3);
    let mut indices: Vec<u32> = Vec::with_capacity(index_count);
    let mut uvs: Vec<f32> = Vec::new();
    let mut groups: Vec<[u32; 3]> = Vec::new();
    let mut group_nodes: Vec<u32> = Vec::new();
    let mut quad_indices: Vec<u32> = Vec::new();
    let mut computed: Vec<u32> = Vec::new();
    let mut creases: Vec<f32> = Vec::new();
    if has_uvs {
        uvs.reserve(vertex_count * 2);
    }

    for (prim, data) in prims.iter().zip(per_prim) {
        let offset = (positions.len() / 3) as u32;
        groups.push([indices.len() as u32, (prim.triangles.len() * 3) as u32, prim.material.map_or(u32::MAX, |m| m as u32)]);
        group_nodes.push(prim.node.map_or(u32::MAX, |n| n as u32));
        positions.extend(prim.positions.iter().flatten());
        computed.push(data.flag as u32);
        if data.flag {
            creases.resize(offset as usize, 0.0);
            creases.extend(data.creases);
        }
        normals.extend(data.normals);

        // Si alguna primitiva tiene UVs, las demás se rellenan para mantener la alineación
        if has_uvs {
            match &prim.uvs {
                Some(uv) => uvs.extend(uv.iter().flatten()),
                None => uvs.extend(std::iter::repeat_n(0.0, prim.positions.len() * 2)),
            }
        }

        indices.extend(prim.triangles.iter().flatten().map(|&i| i + offset));
        quad_indices.extend(data.quads.into_iter().map(|i| i + offset));
    }

    if !creases.is_empty() {
        creases.resize(positions.len() / 3, 0.0);
    }
    MeshData {
        positions,
        normals,
        indices,
        uvs: if has_uvs { Some(uvs) } else { None },
        groups,
        group_nodes,
        quad_indices,
        group_computed_normals: computed,
        creases,
    }
}

/// Desde cuántas caras se muestra primero una vista previa liviana
pub(crate) const PREVIEW_FROM_FACES: usize = 100_000;
/// Celdas por lado de la grilla de la vista previa
const PREVIEW_GRID: f32 = 320.0;

/// Versión liviana del modelo para mostrarlo mientras llega el detalle:
/// los vértices de cada primitiva se agrupan en una grilla y cada celda queda
/// como un solo vértice. Conserva los grupos (material y nodo), así se ve con
/// sus colores y el Outliner ya funciona; no lleva quads ni aristas vivas.
pub(crate) fn scene_mesh_preview(scene: &Scene) -> MeshData {
    use rayon::prelude::*;
    use std::collections::HashMap;

    let prims = scene.world_primitives();
    let has_uvs = prims.iter().any(|p| p.uvs.is_some());
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in prims.iter().flat_map(|p| p.positions.iter()) {
        for k in 0..3 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    let extent = (0..3).map(|k| max[k] - min[k]).fold(0.0f32, f32::max).max(1e-12);
    let cell = extent / PREVIEW_GRID;

    struct Cluster {
        sum: [f32; 3],
        normal: [f32; 3],
        uv: [f32; 2],
        count: u32,
    }
    struct Out {
        positions: Vec<f32>,
        normals: Vec<f32>,
        uvs: Vec<f32>,
        indices: Vec<u32>,
    }

    let outs: Vec<Out> = prims
        .par_iter()
        .map(|prim| {
            let normals = match &prim.normals {
                Some(n) => n.clone(),
                None => compute_vertex_normals(&prim.positions, &prim.triangles),
            };
            let mut ids: HashMap<(i32, i32, i32), u32> = HashMap::new();
            let mut clusters: Vec<Cluster> = Vec::new();
            let remap: Vec<u32> = prim
                .positions
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let key = ((p[0] / cell).floor() as i32, (p[1] / cell).floor() as i32, (p[2] / cell).floor() as i32);
                    let id = *ids.entry(key).or_insert_with(|| {
                        clusters.push(Cluster { sum: [0.0; 3], normal: [0.0; 3], uv: [0.0; 2], count: 0 });
                        (clusters.len() - 1) as u32
                    });
                    let c = &mut clusters[id as usize];
                    for k in 0..3 {
                        c.sum[k] += p[k];
                        c.normal[k] += normals[i][k];
                    }
                    if let Some(uv) = prim.uvs.as_ref().and_then(|u| u.get(i)) {
                        c.uv[0] += uv[0];
                        c.uv[1] += uv[1];
                    }
                    c.count += 1;
                    id
                })
                .collect();
            let mut out = Out { positions: Vec::new(), normals: Vec::new(), uvs: Vec::new(), indices: Vec::new() };
            for c in &clusters {
                let n = c.count as f32;
                out.positions.extend(c.sum.map(|v| v / n));
                let l = (c.normal[0].powi(2) + c.normal[1].powi(2) + c.normal[2].powi(2)).sqrt().max(1e-20);
                out.normals.extend(c.normal.map(|v| v / l));
                out.uvs.extend(c.uv.map(|v| v / n));
            }
            for t in &prim.triangles {
                let [a, b, c] = t.map(|i| remap[i as usize]);
                if a != b && b != c && a != c {
                    out.indices.extend([a, b, c]);
                }
            }
            out
        })
        .collect();

    let mut data = MeshData {
        positions: Vec::new(),
        normals: Vec::new(),
        indices: Vec::new(),
        uvs: None,
        groups: Vec::new(),
        group_nodes: Vec::new(),
        quad_indices: Vec::new(),
        group_computed_normals: Vec::new(),
        creases: Vec::new(),
    };
    let mut uvs: Vec<f32> = Vec::new();
    for (prim, out) in prims.iter().zip(outs) {
        let offset = (data.positions.len() / 3) as u32;
        data.groups.push([data.indices.len() as u32, out.indices.len() as u32, prim.material.map_or(u32::MAX, |m| m as u32)]);
        data.group_nodes.push(prim.node.map_or(u32::MAX, |n| n as u32));
        // Normales del archivo, o calculadas por el visor al suavizar
        data.group_computed_normals.push(0);
        data.positions.extend(out.positions);
        data.normals.extend(out.normals);
        if has_uvs {
            uvs.extend(out.uvs);
        }
        data.indices.extend(out.indices.into_iter().map(|i| i + offset));
    }
    data.uvs = has_uvs.then_some(uvs);
    data
}

/// Aristas vivas de una primitiva
struct SharpEdges {
    /// Por vértice, 1 si toca una arista a más de [`CREASE_DEGREES`] o con más
    /// de dos caras
    vertices: Vec<f32>,
    /// ¿Al menos el 1 % de las aristas compartidas une caras a más de 60°? En
    /// esos vértices compartidos la normal es por fuerza un promedio
    welded: bool,
}

/// Ángulo entre caras desde el que una arista se dibuja viva
const CREASE_DEGREES: f32 = 40.0;

fn sharp_edges(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> SharpEdges {
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let (e1, e2) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-20);
        [n[0] / l, n[1] / l, n[2] / l]
    };
    let crease_cos = CREASE_DEGREES.to_radians().cos();
    let mut vertices = vec![0.0f32; positions.len()];
    // Arista → primera cara que la usa (`usize::MAX`: ya la usaron dos)
    let mut first: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::with_capacity(triangles.len() * 2);
    let (mut shared, mut sharp) = (0usize, 0usize);
    for (k, t) in triangles.iter().enumerate() {
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            let key = (a.min(b), a.max(b));
            match first.get(&key).copied() {
                Some(usize::MAX) => {
                    // Tercera cara o más: no manifold, se dibuja viva
                    vertices[a as usize] = 1.0;
                    vertices[b as usize] = 1.0;
                }
                Some(j) => {
                    first.insert(key, usize::MAX);
                    shared += 1;
                    let (n, m) = (normal(t), normal(&triangles[j]));
                    let cos = n[0] * m[0] + n[1] * m[1] + n[2] * m[2];
                    if cos < 0.5 {
                        sharp += 1;
                    }
                    if cos < crease_cos {
                        vertices[a as usize] = 1.0;
                        vertices[b as usize] = 1.0;
                    }
                }
                None => {
                    first.insert(key, k);
                }
            }
        }
    }
    SharpEdges { vertices, welded: shared > 0 && sharp * 100 >= shared }
}

/// Normales por vértice ponderadas por área
fn compute_vertex_normals(positions: &[[f32; 3]], triangles: &[[u32; 3]]) -> Vec<[f32; 3]> {
    let mut acc = vec![[0.0f32; 3]; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[i as usize]);
        let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
        let n = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        for &i in t {
            for k in 0..3 {
                acc[i as usize][k] += n[k];
            }
        }
    }
    acc.into_iter()
        .map(|n| {
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if len > 1e-12 { [n[0] / len, n[1] / len, n[2] / len] } else { [0.0, 1.0, 0.0] }
        })
        .collect()
}

// ═══════════════════════════════════════════════════════════════════════════
// EXPORT COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Exporta el modelo actual
#[tauri::command]
pub async fn export_model(app: AppHandle, config: ExportConfig) -> Result<ExportResult, String> {
    in_background(app, move |state| export_model_impl(config, state)).await
}

pub(crate) fn export_model_impl(config: ExportConfig, state: &AppState) -> Result<ExportResult, String> {
    if config.format == "json" {
        return export_weights_json(&config, state);
    }
    if config.format == "bvh" {
        return export_bvh(&config, state);
    }
    let skeleton_only = config.skeleton_only.unwrap_or(false);
    if skeleton_only && !matches!(config.format.as_str(), "glb" | "gltf") {
        return Err(format!("Solo el esqueleto se exporta en GLB, glTF o BVH, no en {}", config.format));
    }
    let export_scene =
        if skeleton_only { skeleton_scene(&config, state)? } else { build_export_scene(&config, state)? };
    let scene = &export_scene;

    let path = Path::new(&config.path);
    let mut files_created = Vec::new();

    match config.format.as_str() {
        "glb" | "gltf" => {
            let glb_opts = converter_gltf_io::GlbExportOptions {
                texture_quality: config.texture_quality,
                max_texture_size: config.max_texture_size,
                optimize_geometry: config.optimize_geometry.unwrap_or(false),
                generate_normals: config.generate_normals.unwrap_or(false),
                flatten_transforms: config.flatten_transforms.unwrap_or(false),
                scale_factor: config.scale_factor,
                export_animations: config.export_animations.unwrap_or(true),
                strip_unused: config.strip_unused.unwrap_or(false),
                simplify: config.simplify_ratio.filter(|&r| r < 1.0).map(|ratio| converter_gltf_io::Simplification {
                    ratio,
                    max_error: config.simplify_error.unwrap_or(0.01),
                }),
                draco: config.draco.unwrap_or(false).then(|| {
                    let defaults = converter_gltf_io::DracoOptions::default();
                    converter_gltf_io::DracoOptions {
                        compression_level: config.draco_level.unwrap_or(defaults.compression_level),
                        position_bits: config.draco_position_bits.unwrap_or(defaults.position_bits),
                        ..defaults
                    }
                }),
                node_extras: config.node_extras.clone().unwrap_or_default(),
            };
            if config.format == "gltf" {
                let bin = converter_gltf_io::export_gltf(scene, path, &glb_opts)
                    .map_err(|e| format!("Error exportando glTF: {e}"))?;
                files_created.push(config.path.clone());
                if bin.exists() {
                    files_created.push(bin.to_string_lossy().to_string());
                }
            } else {
                converter_gltf_io::export_glb(scene, path, &glb_opts)
                    .map_err(|e| format!("Error exportando GLB: {e}"))?;
                files_created.push(config.path.clone());
            }
        }
        "obj" => {
            converter_obj::export_obj(scene, path)
                .map_err(|e| format!("Error exportando OBJ: {:?}", e))?;
            files_created.push(config.path.clone());

            // OBJ también crea MTL y texturas
            let mtl_path = path.with_extension("mtl");
            if mtl_path.exists() {
                files_created.push(mtl_path.to_string_lossy().to_string());
            }
        }
        "stl" => {
            converter_stl::export_stl(scene, path)
                .map_err(|e| format!("Error exportando STL: {:?}", e))?;
            files_created.push(config.path.clone());
        }
        "ply" => {
            converter_ply::export_ply(scene, path).map_err(|e| format!("Error exportando PLY: {e}"))?;
            files_created.push(config.path.clone());
        }
        "3mf" => {
            converter_3mf::export_3mf(scene, path).map_err(|e| format!("Error exportando 3MF: {e}"))?;
            files_created.push(config.path.clone());
        }
        "usdz" => {
            write_usdz(scene, &usd_options(&config), path)
                .map_err(|e| format!("Error exportando USDZ: {:?}", e))?;
            files_created.push(config.path.clone());
        }
        "usda" => {
            let out = converter_usda::write_usda(scene, &usd_options(&config))
                .map_err(|e| format!("Error exportando USDA: {e:?}"))?;
            std::fs::write(path, out.usda.as_bytes()).map_err(|e| format!("Error exportando USDA: {e}"))?;
            files_created.push(config.path.clone());
            // Las texturas van al lado, en las rutas relativas que el USDA nombra
            let dir = path.parent().unwrap_or_else(|| Path::new("."));
            for tex in &out.textures {
                let target = dir.join(&tex.asset_path);
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| format!("Error exportando USDA: {e}"))?;
                }
                std::fs::write(&target, &tex.data).map_err(|e| format!("Error exportando USDA: {e}"))?;
                files_created.push(target.to_string_lossy().to_string());
            }
        }
        _ => return Err(format!("Formato de exportación no soportado: {}", config.format)),
    }

    let total_bytes = total_size(&files_created);
    Ok(ExportResult {
        success: true,
        path: config.path,
        message: "Exportación completada".to_string(),
        files_created,
        total_bytes,
    })
}

/// Opciones de USD (USDZ y USDA) según la configuración de la exportación
fn usd_options(config: &ExportConfig) -> UsdaExportOptions {
    UsdaExportOptions {
        scale_factor: config.scale_factor,
        max_texture_size: config.max_texture_size,
        split_orm_channels: config.split_orm_channels.unwrap_or(false),
        arkit_compatible: config.arkit_compatible.unwrap_or(false),
        fps: config.fps.unwrap_or(24.0),
        export_animations: config.export_animations.unwrap_or(true),
        keyframe_tolerance: 1e-4,
    }
}

/// Margen entre islas del mapa compactado al exportar (px)
const COMPACT_PADDING: u32 = 4;

/// Lado de las texturas del mapa compactado: el de las que ya tiene
pub(crate) fn skin_texture_size(textures: &[converter_scene::Texture]) -> u32 {
    textures
        .iter()
        .filter_map(|t| image::load_from_memory(&t.data).ok().map(|i| i.width().max(i.height())))
        .max()
        .unwrap_or(2048)
        .clamp(64, 8192)
}

fn total_size(files: &[String]) -> u64 {
    files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
}

/// Escena a exportar según las opciones: geometría original o retopologizada,
/// con o sin el rig del autorig.
pub(crate) fn build_export_scene(config: &ExportConfig, state: &AppState) -> Result<Scene, String> {
    let scene = state.scene.lock().unwrap().clone().ok_or("No hay escena para exportar")?;
    let use_retopology = config.use_retopology.unwrap_or(false);

    let compact = config.compact_uv.unwrap_or(false);
    // Con retopología, el vértice de la malla de quads de cada vértice exportado
    let (geometry, quad_vertex_of) = if use_retopology {
        let quad = state.quad_mesh.lock().unwrap();
        let quad = quad.as_ref().ok_or("No hay malla retopologizada")?;
        let skin = state.quad_skin.lock().unwrap();
        let compacted = skin.as_ref().filter(|_| compact).map(|skin| {
            let (positions, faces) = quad_arrays(quad);
            uv_core::compact_skin(skin, &positions, &faces, skin_texture_size(&skin.textures), COMPACT_PADDING)
        });
        let (geometry, source) = quad_mesh_to_scene(quad, compacted.as_ref().or(skin.as_ref()), &scene);
        (geometry, Some(source))
    } else if compact {
        // Mismos vértices en el mismo orden: el rig no cambia
        let size = skin_texture_size(&scene.textures);
        (uv_core::compacted_scene(&scene, size, COMPACT_PADDING).unwrap_or(scene), None)
    } else {
        (scene, None)
    };
    if !config.include_weights.unwrap_or(false) {
        return Ok(geometry);
    }

    let result_lock = state.result.lock().unwrap();
    let result = result_lock.as_ref().ok_or("No hay resultado de autorig para exportar el rig")?;
    let skeleton = {
        let skeleton_lock = state.skeleton.lock().unwrap();
        to_basic_skeleton(skeleton_lock.as_ref().ok_or("No hay esqueleto")?)
    };

    let source_weights: Vec<Vec<f64>> = (0..result.attachment.num_vertices())
        .map(|v| result.get_weights(v).to_vec())
        .collect();
    let prims = geometry.world_primitives();
    let vertex_weights = if let Some(quad_vertex_of) = quad_vertex_of {
        let weights = weights_for(state, source_weights, WeightTarget::Retopology)?;
        quad_vertex_of.iter().map(|&v| weights[v].clone()).collect()
    } else {
        weights_for(state, source_weights, WeightTarget::Original)?
    };

    let vertex_count: usize = prims.iter().map(|p| p.positions.len()).sum();
    if vertex_weights.len() != vertex_count {
        return Err(format!(
            "El rig no corresponde a la malla actual ({} pesos, {} vértices): vuelve a ejecutar el autorig",
            vertex_weights.len(),
            vertex_count
        ));
    }
    let vertex_weights = match config.non_deforming.as_deref() {
        Some(bones) if !bones.is_empty() => reassign_non_deforming(vertex_weights, &skeleton, bones),
        _ => vertex_weights,
    };
    let clips = config.animations.as_deref().unwrap_or_default();
    Ok(rigged_scene(&geometry, &prims, &vertex_weights, &skeleton, &result.bone_positions, clips))
}

/// Pasa el peso de los huesos que no deforman al primer ancestro que sí
/// (el propio hueso si ninguno deforma)
fn reassign_non_deforming(weights: Vec<Vec<f64>>, skeleton: &BasicSkeleton, non_deforming: &[usize]) -> Vec<Vec<f64>> {
    let n = skeleton.num_bones();
    let off: std::collections::HashSet<usize> = non_deforming.iter().copied().filter(|&b| b < n).collect();
    let target: Vec<usize> = (0..n)
        .map(|b| {
            let mut t = Some(b);
            while let Some(j) = t.filter(|j| off.contains(j)) {
                t = skeleton.get_parent(j);
            }
            t.unwrap_or(b)
        })
        .collect();
    weights
        .into_iter()
        .map(|w| {
            let mut out = vec![0.0; w.len()];
            for (b, &x) in w.iter().enumerate() {
                out[target.get(b).copied().unwrap_or(b).min(w.len() - 1)] += x;
            }
            out
        })
        .collect()
}

/// Esqueleto actual y posición de cada articulación: la del autorig si lo hay
/// (el esqueleto ajustado a la malla), si no la del esqueleto tal cual
fn current_joints(state: &AppState) -> Result<(BasicSkeleton, Vec<Vector3>), String> {
    let skeleton = to_basic_skeleton(state.skeleton.lock().unwrap().as_ref().ok_or("No hay esqueleto")?);
    let positions = match state.result.lock().unwrap().as_ref() {
        Some(result) if result.bone_positions.len() == skeleton.num_bones() => result.bone_positions.clone(),
        _ => skeleton.bones().iter().map(|b| b.position).collect(),
    };
    Ok((skeleton, positions))
}

/// Escena con solo el esqueleto (un nodo por articulación, con su skin) y las
/// animaciones. Con `bone_shapes`, un octaedro por hueso pegado a él, para
/// que se vea en visores que no dibujan esqueletos.
fn skeleton_scene(config: &ExportConfig, state: &AppState) -> Result<Scene, String> {
    let (skeleton, positions) = current_joints(state)?;
    let clips = config.animations.as_deref().unwrap_or_default();
    Ok(skeleton_only_scene(&skeleton, &positions, clips, config.bone_shapes.unwrap_or(false)))
}

fn skeleton_only_scene(
    skeleton: &BasicSkeleton,
    positions: &[Vector3],
    clips: &[animation::AnimationClip],
    with_shapes: bool,
) -> Scene {
    let (prims, weights) = if with_shapes { bone_shapes(skeleton, positions) } else { (vec![], vec![]) };
    let with_shapes = !prims.is_empty();
    let base = Scene::new();
    let mut scene = rigged_scene(&base, &prims, &weights, skeleton, positions, clips);
    if !with_shapes {
        // Sin malla: el nodo 0 queda como contenedor del esqueleto
        scene.meshes.clear();
        let roots: Vec<usize> = scene.root_nodes.iter().copied().filter(|&n| n != 0).collect();
        let node = &mut scene.nodes[0];
        node.name = "esqueleto".into();
        node.mesh = None;
        node.skin = None;
        node.children = roots;
        scene.root_nodes = vec![0];
    } else if let Some(mesh) = scene.meshes.first_mut() {
        mesh.name = "huesos".into();
        scene.nodes[0].name = "huesos".into();
    }
    scene
}

/// Octaedro de cada hueso (del padre a la articulación), con peso 1 en su hueso
fn bone_shapes(skeleton: &BasicSkeleton, positions: &[Vector3]) -> (Vec<converter_scene::WorldPrimitive>, Vec<Vec<f64>>) {
    use converter_scene::glam::Vec3;
    let n = skeleton.num_bones();
    let v = |p: Vector3| Vec3::new(p.x() as f32, p.y() as f32, p.z() as f32);
    let mut out_positions = Vec::new();
    let mut normals = Vec::new();
    let mut weights = Vec::new();
    for b in 0..n {
        let Some(parent) = skeleton.get_parent(b) else { continue };
        let (head, tail) = (v(positions[parent]), v(positions[b]));
        let axis = tail - head;
        let len = axis.length();
        if len < 1e-6 {
            continue;
        }
        let dir = axis / len;
        let side = dir.any_orthonormal_vector() * (0.1 * len);
        let other = dir.cross(side);
        let waist = head + axis * 0.2;
        let ring = [waist + side, waist + other, waist - side, waist - other];
        for i in 0..4 {
            let (a, c) = (ring[i], ring[(i + 1) % 4]);
            for tri in [[head, c, a], [tail, a, c]] {
                let normal = (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize_or_zero();
                for p in tri {
                    out_positions.push(p.to_array());
                    normals.push(normal.to_array());
                    let mut w = vec![0.0; n];
                    w[b] = 1.0;
                    weights.push(w);
                }
            }
        }
    }
    if out_positions.is_empty() {
        return (vec![], vec![]);
    }
    let triangles = (0..out_positions.len() as u32 / 3).map(|t| [3 * t, 3 * t + 1, 3 * t + 2]).collect();
    let prim = converter_scene::WorldPrimitive {
        instance: 0,
        mesh: 0,
        primitive: 0,
        node: None,
        positions: out_positions,
        normals: Some(normals),
        uvs: None,
        colors: None,
        triangles,
        material: None,
    };
    (vec![prim], weights)
}

/// BVH del esqueleto con la primera animación que llega (el frontend manda la activa)
fn export_bvh(config: &ExportConfig, state: &AppState) -> Result<ExportResult, String> {
    use converter_scene::glam::Vec3;
    let (skeleton, positions) = current_joints(state)?;
    let joints: Vec<crate::bvh::BvhJoint> = skeleton
        .bones()
        .iter()
        .zip(&positions)
        .map(|(bone, p)| crate::bvh::BvhJoint {
            name: &bone.name,
            parent: bone.parent,
            position: Vec3::new(p.x() as f32, p.y() as f32, p.z() as f32),
        })
        .collect();
    let rest = animation::AnimationClip {
        name: "reposo".into(),
        fps: config.fps.unwrap_or(24.0) as f32,
        tracks: vec![],
        start: None,
        end: None,
    };
    let clip = config.animations.as_ref().and_then(|c| c.first()).unwrap_or(&rest);
    let text = crate::bvh::write_bvh(&joints, clip)?;
    std::fs::write(&config.path, text).map_err(|e| format!("Error escribiendo BVH: {e}"))?;
    let files_created = vec![config.path.clone()];
    Ok(ExportResult {
        success: true,
        path: config.path.clone(),
        message: "Exportación completada".to_string(),
        total_bytes: total_size(&files_created),
        files_created,
    })
}

/// Malla de quads como escena (triangulada, en espacio mundo), con su piel si
/// la tiene. Devuelve también el vértice de quads de cada vértice exportado.
fn quad_mesh_to_scene(
    quad: &quadriflow_core::QuadMesh,
    skin: Option<&uv_core::Skin<4>>,
    base: &Scene,
) -> (Scene, Vec<usize>) {
    let (positions, faces) = quad_arrays(quad);
    let (mut scene, source) = uv_core::skin_scene(&positions, &faces, skin, base);
    // Cada quad sale como el par (a, b, c), (a, c, d): OBJ y USD lo escriben como quad
    mark_all_quads(&mut scene);
    (scene, source)
}

/// Todas las primitivas son pares de triángulos de quads
fn mark_all_quads(scene: &mut Scene) {
    for m in 0..scene.meshes.len() {
        for p in 0..scene.meshes[m].primitives.len() {
            let indices = match &scene.meshes[m].primitives[p].indices {
                Some(IndexData::U16(i)) => i.len(),
                Some(IndexData::U32(i)) => i.len(),
                None => 0,
            };
            scene.set_quad_pairs(m, p, indices / 6);
        }
    }
}

/// Construye una escena con skin a partir de la geometría (en espacio mundo),
/// los pesos por vértice `[vértice][hueso]` y el esqueleto embebido.
///
/// Pinocchio asigna el peso del hueso `b` al segmento `padre(b) → b`; en glTF/USD
/// un vértice sigue a un joint. Se crea un joint por hueso ubicado en la cabeza
/// de su segmento (la posición del padre) y colgando del joint del padre, como
/// los huesos de Blender: rotar un joint mueve su segmento y todo lo que cuelga.
///
/// Cada joint es además un nodo de la escena (después del de la malla), para
/// que las animaciones de la línea de tiempo tengan a qué apuntar.
fn rigged_scene(
    base: &Scene,
    prims: &[converter_scene::WorldPrimitive],
    vertex_weights: &[Vec<f64>],
    skeleton: &BasicSkeleton,
    joint_positions: &[Vector3],
    clips: &[animation::AnimationClip],
) -> Scene {
    use converter_scene::glam::{Mat4, Vec3};
    use converter_scene::{Joint, Mesh as SceneMesh, Node, Primitive, Skeleton as SceneSkeleton, Transform};

    const MAX_INFLUENCES: usize = 4;
    let num_bones = skeleton.num_bones();
    let to_vec3 = |p: Vector3| Vec3::new(p.x() as f32, p.y() as f32, p.z() as f32);
    let head = |b: usize| to_vec3(skeleton.get_parent(b).map_or(joint_positions[b], |p| joint_positions[p]));

    let parents: Vec<Option<usize>> = (0..num_bones).map(|b| skeleton.get_parent(b)).collect();
    let rest: Vec<Vec3> = (0..num_bones)
        .map(|b| match parents[b] {
            Some(p) => head(b) - head(p),
            None => head(b),
        })
        .collect();
    let joint_node = |b: usize| 1 + b;
    let joints: Vec<Joint> = (0..num_bones)
        .map(|b| Joint {
            name: skeleton.bones()[b].name.clone(),
            children: skeleton.get_children(b),
            inverse_bind_matrix: Mat4::from_translation(-head(b)),
            local_transform: Mat4::from_translation(rest[b]),
            node_index: Some(joint_node(b)),
        })
        .collect();
    let roots: Vec<usize> = (0..num_bones).filter(|&b| parents[b].is_none()).collect();
    let joint_nodes = (0..num_bones).map(|b| Node {
        name: skeleton.bones()[b].name.clone(),
        transform: Transform::Trs { translation: rest[b], rotation: Default::default(), scale: Vec3::ONE },
        mesh: None,
        skin: None,
        children: skeleton.get_children(b).into_iter().map(joint_node).collect(),
    });
    let joint_node_indices: Vec<usize> = (0..num_bones).map(joint_node).collect();
    let rig = animation::SkinRig { parents: &parents, joint_nodes: &joint_node_indices, rest_translation: &rest };

    // Hasta 4 influencias por vértice, renormalizadas
    let top_weights = |w: &[f64]| -> ([u16; 4], [f32; 4]) {
        let mut idx: Vec<usize> = (0..w.len()).collect();
        idx.sort_by(|&a, &b| w[b].total_cmp(&w[a]));
        let mut joints = [0u16; MAX_INFLUENCES];
        let mut weights = [0f32; MAX_INFLUENCES];
        let sum: f64 = idx.iter().take(MAX_INFLUENCES).map(|&i| w[i].max(0.0)).sum();
        for (slot, &i) in idx.iter().take(MAX_INFLUENCES).enumerate() {
            weights[slot] = if sum > 0.0 { (w[i].max(0.0) / sum) as f32 } else if slot == 0 { 1.0 } else { 0.0 };
            // Una casilla sin peso apunta al joint 0 (glTF avisa si no)
            joints[slot] = if weights[slot] > 0.0 { i as u16 } else { 0 };
        }
        (joints, weights)
    };

    let mut offset = 0;
    let primitives = prims
        .iter()
        .map(|prim| {
            let count = prim.positions.len();
            let (joint_idx, joint_w): (Vec<[u16; 4]>, Vec<[f32; 4]>) =
                vertex_weights[offset..offset + count].iter().map(|w| top_weights(w)).unzip();
            offset += count;

            let mut attributes = vec![VertexAttribute::Positions(prim.positions.clone())];
            if let Some(n) = &prim.normals {
                attributes.push(VertexAttribute::Normals(n.clone()));
            }
            if let Some(uv) = &prim.uvs {
                attributes.push(VertexAttribute::TexCoords(0, uv.clone()));
            }
            attributes.push(VertexAttribute::JointIndices(joint_idx));
            attributes.push(VertexAttribute::JointWeights(joint_w));
            Primitive {
                attributes,
                indices: Some(IndexData::U32(prim.triangles.iter().flatten().copied().collect())),
                material: prim.material,
            }
        })
        .collect();

    let mesh_node = Node {
        name: "rigged".into(),
        transform: Transform::identity(),
        mesh: Some(0),
        skin: Some(0),
        children: vec![],
    };
    Scene {
        meshes: vec![SceneMesh { name: "rigged".into(), primitives }],
        nodes: std::iter::once(mesh_node).chain(joint_nodes).collect(),
        root_nodes: std::iter::once(0).chain(roots.iter().map(|&r| joint_node(r))).collect(),
        materials: base.materials.clone(),
        textures: base.textures.clone(),
        animations: animation::scene_animations(clips, &rig),
        skeletons: vec![SceneSkeleton { name: "pinocchio".into(), joints, roots }],
        meters_per_unit: base.meters_per_unit,
        y_up: base.y_up,
        // La malla con rig tiene una primitiva por cada una de `prims`, con sus triángulos
        quads: prims
            .iter()
            .enumerate()
            .map(|(k, p)| converter_scene::QuadPairs { mesh: 0, primitive: k, pairs: base.quad_pairs(p.mesh, p.primitive) })
            .filter(|q| q.pairs > 0)
            .collect(),
    }
}

/// Pesos del autorig llevados a los vértices de la malla retopologizada, en el
/// orden de `quad.vertices` (el mismo de [`quad_mesh_to_scene`]).
fn weights_on_quad_mesh(
    mesh: &Mesh,
    source_weights: &[Vec<f64>],
    quad: &quadriflow_core::QuadMesh,
) -> Result<Vec<Vec<f64>>, String> {
    if source_weights.len() != mesh.num_vertices() {
        return Err(format!(
            "El rig no corresponde a la malla actual ({} pesos, {} vértices): vuelve a ejecutar el autorig",
            source_weights.len(),
            mesh.num_vertices()
        ));
    }
    let targets: Vec<Vector3> = quad.vertices.iter().map(|v| Vector3::new(v.x, v.y, v.z)).collect();
    Ok(transfer_weights(mesh, source_weights, &targets))
}

/// Lleva el rig a otra malla de la misma forma (la retopología, o la otra
/// malla activa): el esqueleto queda igual y cada vértice nuevo toma los pesos
/// del punto más cercano de `source`, con las mismas influencias por vértice
/// como máximo. `false` si el rig no era de `source`.
fn move_rig(rig: &mut PinocchioOutput, source: &Mesh, target: &Mesh) -> bool {
    let attachment = &rig.attachment;
    if attachment.num_vertices() != source.num_vertices() {
        return false;
    }
    let weights: Vec<Vec<f64>> = (0..attachment.num_vertices()).map(|v| attachment.get_weights(v).to_vec()).collect();
    let max_influences = weights.iter().map(|w| w.iter().filter(|&&x| x > 0.0).count()).max().unwrap_or(1).max(1);
    let targets: Vec<Vector3> = target.vertices.iter().map(|v| v.position).collect();
    let mut moved = Attachment::new(target, transfer_weights(source, &weights, &targets), attachment.num_bones());
    moved.compact_weights(max_influences);
    rig.attachment = moved;
    rig.stats.num_vertices = target.num_vertices();
    true
}

/// Las `max_influences` influencias dominantes de cada vértice (renormalizadas),
/// rellenas con hueso 0 y peso 0 hasta completar.
fn influence_table(weights: &[Vec<f64>], max_influences: usize) -> (Vec<Vec<usize>>, Vec<Vec<f64>>) {
    weights
        .iter()
        .map(|w| {
            let mut dominant = pinocchio_attachment::dominant_influences(w, max_influences);
            dominant.resize(max_influences, (0, 0.0));
            dominant.into_iter().unzip()
        })
        .unzip()
}

fn export_weights_json(config: &ExportConfig, state: &AppState) -> Result<ExportResult, String> {
    let result_lock = state.result.lock().unwrap();
    let result = result_lock.as_ref().ok_or("No hay resultado de autorig")?;

    let skeleton_lock = state.skeleton.lock().unwrap();
    let skeleton_type = skeleton_lock.as_ref().ok_or("No hay esqueleto")?;

    let source_weights: Vec<Vec<f64>> = (0..result.attachment.num_vertices())
        .map(|v| result.get_weights(v).to_vec())
        .collect();
    let (source, num_vertices, num_faces, vertex_weights) = if config.use_retopology.unwrap_or(false) {
        let weights = weights_for(state, source_weights, WeightTarget::Retopology)?;
        let quad_lock = state.quad_mesh.lock().unwrap();
        let quad = quad_lock.as_ref().ok_or("No hay malla retopologizada")?;
        ("retopology", quad.num_vertices(), quad.num_faces(), weights)
    } else {
        let weights = weights_for(state, source_weights, WeightTarget::Original)?;
        let mesh_lock = state.mesh.lock().unwrap();
        let mesh = mesh_lock.as_ref().ok_or("No hay malla")?;
        ("original", mesh.num_vertices(), mesh.num_faces(), weights)
    };

    let max_influences = 4;
    let (indices, weights) = influence_table(&vertex_weights, max_influences);

    let bone_names: Vec<String> = get_bone_names(skeleton_type);

    let export_data = serde_json::json!({
        "version": "1.0",
        "mesh": {
            // "retopology": índices de vértice de la malla de quads exportada
            "source": source,
            "num_vertices": num_vertices,
            "num_faces": num_faces,
        },
        "skeleton": {
            "bones": bone_names,
            "positions": result.bone_positions.iter()
                .map(|p| [p.x(), p.y(), p.z()])
                .collect::<Vec<_>>(),
        },
        "weights": {
            "max_influences": max_influences,
            "bone_indices": indices,
            "bone_weights": weights,
        },
        "stats": {
            "num_vertices": result.stats.num_vertices,
            "num_bones": result.stats.num_bones,
            "embedding_quality": result.stats.embedding_quality,
            "avg_influences": result.stats.avg_influences_per_vertex,
        },
    });

    std::fs::write(&config.path, serde_json::to_string_pretty(&export_data).unwrap())
        .map_err(|e| format!("Error escribiendo archivo: {}", e))?;

    Ok(ExportResult {
        success: true,
        path: config.path.clone(),
        message: "Pesos exportados correctamente".to_string(),
        total_bytes: total_size(std::slice::from_ref(&config.path)),
        files_created: vec![config.path.clone()],
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// SKELETON COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Lista los presets de esqueleto disponibles
#[tauri::command]
pub fn list_skeleton_presets() -> Vec<SkeletonPreset> {
    [
        SkeletonPreset {
            id: "human".to_string(),
            name: "Humanoide".to_string(),
            description: "Esqueleto humano bípedo con 20 huesos".to_string(),
            num_bones: HumanSkeleton::new().num_bones(),
            category: "primates".into(),
            shape: Some("biped".into()),
        },
        SkeletonPreset {
            id: "quad".to_string(),
            name: "Cuadrúpedo".to_string(),
            description: "Animal de 4 patas genérico".to_string(),
            num_bones: QuadSkeleton::new().num_bones(),
            category: "mammals".into(),
            shape: Some("quadruped".into()),
        },
        SkeletonPreset {
            id: "horse".to_string(),
            name: "Caballo simple".to_string(),
            description: "Cuadrúpedo con proporciones equinas y patas de dos tramos".to_string(),
            num_bones: HorseSkeleton::new().num_bones(),
            category: "mammals".into(),
            shape: Some("quadruped".into()),
        },
        SkeletonPreset {
            id: "centaur".to_string(),
            name: "Centauro".to_string(),
            description: "Híbrido humano-caballo con 27 huesos".to_string(),
            num_bones: CentaurSkeleton::new().num_bones(),
            category: "fantasy".into(),
            shape: None,
        },
        SkeletonPreset {
            id: "bird".to_string(),
            name: "Ave".to_string(),
            description: "Esqueleto de ave con alas".to_string(),
            num_bones: BirdSkeleton::new().num_bones(),
            category: "birds".into(),
            shape: Some("digitigrade".into()),
        },
        SkeletonPreset {
            id: "spider".to_string(),
            name: "Araña".to_string(),
            description: "Arácnido de 8 patas".to_string(),
            num_bones: SpiderSkeleton::new().num_bones(),
            category: "invertebrates".into(),
            shape: Some("arthropod".into()),
        },
        SkeletonPreset {
            id: "serpent".to_string(),
            name: "Serpiente".to_string(),
            description: "Esqueleto vertebrado flexible".to_string(),
            num_bones: SerpentSkeleton::default().num_bones(),
            category: "reptiles".into(),
            shape: Some("serpent".into()),
        },
        SkeletonPreset {
            id: "mech".to_string(),
            name: "Mech".to_string(),
            description: "Robot bípedo mecánico".to_string(),
            num_bones: MechSkeleton::new().num_bones(),
            category: "other".into(),
            shape: Some("biped".into()),
        },
    ]
    .into_iter()
    .chain(pinocchio_skeleton::BodyPlan::variants().iter().map(|v| {
        let plan = pinocchio_skeleton::BodyPlan::variant(v.id);
        SkeletonPreset {
            id: format!("plan:{}", v.id),
            name: v.name.to_string(),
            description: v.description.to_string(),
            num_bones: plan.map_or(0, |p| p.build().num_bones()),
            category: v.category.id().to_string(),
            shape: plan.map(|p| BodyPlanDto::from(p).shape),
        }
    }))
    .collect()
}

/// Selecciona un preset de esqueleto
#[tauri::command]
pub fn select_skeleton(preset_id: String, state: State<'_, AppState>) -> Result<SkeletonData, String> {
    let skeleton_type = skeleton_type_for(&preset_id).ok_or_else(|| format!("Preset desconocido: {}", preset_id))?;

    let data = get_skeleton_data_for_type(&skeleton_type);

    // El preset pasa a ser la base, sin transformación de gizmo
    *state.skeleton_preset.lock().unwrap() = Some(skeleton_type.clone());
    *state.skeleton.lock().unwrap() = Some(skeleton_type.clone());
    *state.original_skeleton.lock().unwrap() = Some(skeleton_type);
    *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
    *state.result.lock().unwrap() = None;

    Ok(data)
}

/// Esqueleto de una plantilla de la lista (`human`, `plan:dog`…)
fn skeleton_type_for(preset_id: &str) -> Option<SkeletonType> {
    Some(match preset_id {
        "human" => SkeletonType::Human,
        "quad" => SkeletonType::Quad,
        "horse" => SkeletonType::Horse,
        "centaur" => SkeletonType::Centaur,
        "bird" => SkeletonType::Bird,
        "spider" => SkeletonType::Spider,
        "serpent" => SkeletonType::Serpent,
        "mech" => SkeletonType::Mech,
        other => SkeletonType::Template(other.strip_prefix("plan:").and_then(pinocchio_skeleton::BodyPlan::variant)?.build()),
    })
}

/// Huesos de una plantilla para dibujar su miniatura: posiciones (Y arriba,
/// mirando a +Z) y el padre de cada uno (−1 en la raíz)
#[derive(Debug, Clone, Serialize)]
pub struct TemplateShape {
    pub id: String,
    pub points: Vec<[f32; 3]>,
    pub parents: Vec<i32>,
}

/// Huesos de todas las plantillas de la lista, para la galería
#[tauri::command]
pub fn list_template_shapes() -> Vec<TemplateShape> {
    list_skeleton_presets()
        .into_iter()
        .filter_map(|preset| {
            let data = get_skeleton_data_for_type(&skeleton_type_for(&preset.id)?);
            let round = |x: f64| (x * 1000.0).round() as f32 / 1000.0;
            Some(TemplateShape {
                id: preset.id,
                points: data.bones.iter().map(|b| b.position.map(round)).collect(),
                parents: data.bones.iter().map(|b| b.parent.map_or(-1, |p| p as i32)).collect(),
            })
        })
        .collect()
}

/// Borra un objeto de la escena desde el Outliner: "skeleton" (esqueleto y
/// todo lo que depende de él), "weights" (el rig) o "quadmesh" (la retopología
/// y su piel UV). La malla importada no se borra por acá.
#[tauri::command]
pub fn remove_object(kind: String, state: State<'_, AppState>) -> Result<(), String> {
    use std::sync::atomic::Ordering;
    match kind.as_str() {
        "skeleton" => {
            *state.skeleton.lock().unwrap() = None;
            *state.original_skeleton.lock().unwrap() = None;
            *state.skeleton_preset.lock().unwrap() = None;
            *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
            state.active_mesh_changed();
        }
        "weights" => *state.result.lock().unwrap() = None,
        "quadmesh" => {
            // Un rig calculado sobre los quads se queda sin malla
            if state.rig_on_quad.swap(false, Ordering::SeqCst) {
                state.active_mesh_changed();
            }
            state.use_retopology.store(false, Ordering::SeqCst);
            *state.quad_mesh.lock().unwrap() = None;
            *state.quad_skin.lock().unwrap() = None;
        }
        other => return Err(format!("No se puede borrar: {other}")),
    }
    Ok(())
}

/// Borra la geometría de un nodo del archivo y de lo que cuelga de él (desde
/// el Outliner): sale de la malla unida y de la escena exportada. La
/// jerarquía, los esqueletos y las animaciones quedan. El rig y la
/// retopología ya no corresponden a la malla y se descartan.
#[tauri::command]
pub fn remove_scene_node(node: usize, state: State<'_, AppState>) -> Result<(), String> {
    edit_scene(&state, node, |scene| {
        let mut visited = vec![false; scene.nodes.len()];
        let mut stack = vec![node];
        while let Some(n) = stack.pop() {
            if n >= visited.len() || visited[n] {
                continue;
            }
            visited[n] = true;
            scene.nodes[n].mesh = None;
            stack.extend(scene.nodes[n].children.iter().copied());
        }
    })
    .map_err(|e| if e.contains("geometría") { "No se puede borrar: el modelo quedaría sin geometría".to_string() } else { e })
}

/// Cambia la transformación local de un nodo del archivo (desde la pestaña
/// Objeto); la malla unida y lo exportado lo siguen. Como borrar, descarta
/// rig y retopología.
#[tauri::command]
pub fn set_scene_node_transform(
    node: usize,
    translation: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
    state: State<'_, AppState>,
) -> Result<(), String> {
    if translation.iter().chain(&rotation).chain(&scale).any(|v| !v.is_finite()) {
        return Err("Transformación inválida".into());
    }
    let rotation = converter_scene::glam::Quat::from_array(rotation).normalize();
    edit_scene(&state, node, |scene| {
        scene.nodes[node].transform = converter_scene::Transform::Trs {
            translation: converter_scene::glam::Vec3::from_array(translation),
            rotation,
            scale: converter_scene::glam::Vec3::from_array(scale),
        };
    })
}

/// Deshace la última edición de nodos (borrar o transformar)
#[tauri::command]
pub fn undo_scene_edit(state: State<'_, AppState>) -> Result<(), String> {
    let (scene, mesh) = state.scene_edits.lock().unwrap().pop().ok_or("No hay ediciones de nodos para deshacer")?;
    *state.scene.lock().unwrap() = Some(scene);
    *state.mesh.lock().unwrap() = Some(mesh);
    state.rig_on_quad.store(false, std::sync::atomic::Ordering::SeqCst);
    state.geometry_changed();
    Ok(())
}

/// Aplica `change` a una copia de la escena, rehace la malla unida y guarda
/// lo anterior para deshacer. El rig y la retopología ya no corresponden.
fn edit_scene(state: &AppState, node: usize, change: impl FnOnce(&mut Scene)) -> Result<(), String> {
    let mut scene_lock = state.scene.lock().unwrap();
    let scene = scene_lock.as_ref().ok_or("No hay escena cargada")?;
    if node >= scene.nodes.len() {
        return Err(format!("Nodo fuera de rango: {node}"));
    }
    let mut next = scene.clone();
    change(&mut next);
    let mesh = scene_to_pinocchio_mesh(&next)?;
    let previous = scene_lock.replace(next);
    drop(scene_lock);
    let old_mesh = state.mesh.lock().unwrap().replace(mesh);
    if let (Some(scene), Some(mesh)) = (previous, old_mesh) {
        state.scene_edits.lock().unwrap().push((scene, mesh));
    }
    state.rig_on_quad.store(false, std::sync::atomic::Ordering::SeqCst);
    state.geometry_changed();
    Ok(())
}

/// Forma de cuerpo + apéndices (ver `pinocchio_skeleton::BodyPlan`)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BodyPlanDto {
    /// "biped", "digitigrade", "quadruped", "radial", "fish", "arthropod", "serpent", "tree"
    pub shape: String,
    pub neck: usize,
    pub tail: usize,
    pub trunk: usize,
    pub ears: usize,
    pub wings: usize,
    pub limbs: usize,
    pub limb_segments: usize,
    pub fins: bool,
    pub pincers: bool,
    pub antennae: usize,
    // Los que siguen no estaban al principio: los proyectos viejos no los traen
    #[serde(default)]
    pub horns: usize,
    #[serde(default)]
    pub jaw: bool,
    #[serde(default)]
    pub tusks: usize,
    #[serde(default)]
    pub tentacles: usize,
    #[serde(default)]
    pub flukes: bool,
    #[serde(default = "default_leg_length")]
    pub leg_length: f64,
    /// "simple", "plantigrade", "digitigrade", "unguligrade"
    #[serde(default = "default_feet")]
    pub feet: String,
    /// "rising", "swan", "upright", "level"
    #[serde(default = "default_neck_shape")]
    pub neck_shape: String,
    #[serde(default)]
    pub humps: usize,
    #[serde(default = "default_leg_length")]
    pub arm_length: f64,
    #[serde(default = "default_leg_length")]
    pub tail_length: f64,
    #[serde(default)]
    pub sprawl: bool,
    /// Extremidades que faltan: bits 1 brazo o pata delantera izquierda, 2
    /// derecha, 4 pierna o pata trasera izquierda, 8 derecha
    #[serde(default)]
    pub missing: u8,
    #[serde(default = "one")]
    pub heads: usize,
    #[serde(default = "one")]
    pub tails: usize,
    #[serde(default)]
    pub separate_head: bool,
    #[serde(default = "one")]
    pub abdomen: usize,
    #[serde(default = "default_leg_length")]
    pub body_width: f64,
    #[serde(default)]
    pub fangs: bool,
    #[serde(default)]
    pub palps: bool,
    #[serde(default)]
    pub eye_stalks: bool,
    #[serde(default = "one")]
    pub wing_pairs: usize,
    #[serde(default)]
    pub segmented: bool,
    /// "spread", "hanging", "flat", "up"
    #[serde(default = "default_radial_pose")]
    pub radial_pose: String,
    #[serde(default = "one")]
    pub mantle: usize,
    #[serde(default)]
    pub jumper: bool,
    #[serde(default)]
    pub center_horn: usize,
}

fn default_radial_pose() -> String {
    "spread".into()
}

const RADIAL_POSES: [(&str, pinocchio_skeleton::RadialPose); 4] = [
    ("spread", pinocchio_skeleton::RadialPose::Spread),
    ("hanging", pinocchio_skeleton::RadialPose::Hanging),
    ("flat", pinocchio_skeleton::RadialPose::Flat),
    ("up", pinocchio_skeleton::RadialPose::Up),
];

fn one() -> usize {
    1
}

fn default_leg_length() -> f64 {
    1.0
}

fn default_feet() -> String {
    "simple".into()
}

fn default_neck_shape() -> String {
    "rising".into()
}

const FEET: [(&str, pinocchio_skeleton::Feet); 4] = [
    ("simple", pinocchio_skeleton::Feet::Simple),
    ("plantigrade", pinocchio_skeleton::Feet::Plantigrade),
    ("digitigrade", pinocchio_skeleton::Feet::Digitigrade),
    ("unguligrade", pinocchio_skeleton::Feet::Unguligrade),
];

const NECK_SHAPES: [(&str, pinocchio_skeleton::NeckShape); 4] = [
    ("rising", pinocchio_skeleton::NeckShape::Rising),
    ("swan", pinocchio_skeleton::NeckShape::Swan),
    ("upright", pinocchio_skeleton::NeckShape::Upright),
    ("level", pinocchio_skeleton::NeckShape::Level),
];

const BODY_SHAPES: [(&str, pinocchio_skeleton::BodyShape); 8] = [
    ("biped", pinocchio_skeleton::BodyShape::Biped),
    ("digitigrade", pinocchio_skeleton::BodyShape::DigitigradeBiped),
    ("quadruped", pinocchio_skeleton::BodyShape::Quadruped),
    ("radial", pinocchio_skeleton::BodyShape::Radial),
    ("fish", pinocchio_skeleton::BodyShape::Fish),
    ("arthropod", pinocchio_skeleton::BodyShape::Arthropod),
    ("serpent", pinocchio_skeleton::BodyShape::Serpent),
    ("tree", pinocchio_skeleton::BodyShape::Tree),
];

impl From<pinocchio_skeleton::BodyPlan> for BodyPlanDto {
    fn from(p: pinocchio_skeleton::BodyPlan) -> Self {
        let shape = BODY_SHAPES.iter().find(|(_, s)| *s == p.shape).map_or("biped", |(id, _)| id);
        Self {
            shape: shape.to_string(),
            neck: p.neck,
            tail: p.tail,
            trunk: p.trunk,
            ears: p.ears,
            wings: p.wings,
            limbs: p.limbs,
            limb_segments: p.limb_segments,
            fins: p.fins,
            pincers: p.pincers,
            antennae: p.antennae,
            horns: p.horns,
            jaw: p.jaw,
            tusks: p.tusks,
            tentacles: p.tentacles,
            flukes: p.flukes,
            leg_length: p.leg_length,
            feet: FEET.iter().find(|(_, f)| *f == p.feet).map_or("simple", |(id, _)| id).to_string(),
            neck_shape: NECK_SHAPES.iter().find(|(_, n)| *n == p.neck_shape).map_or("rising", |(id, _)| id).to_string(),
            humps: p.humps,
            arm_length: p.arm_length,
            tail_length: p.tail_length,
            sprawl: p.sprawl,
            missing: p.missing,
            heads: p.heads,
            tails: p.tails,
            separate_head: p.separate_head,
            abdomen: p.abdomen,
            body_width: p.body_width,
            fangs: p.fangs,
            palps: p.palps,
            eye_stalks: p.eye_stalks,
            wing_pairs: p.wing_pairs,
            segmented: p.segmented,
            radial_pose: RADIAL_POSES.iter().find(|(_, r)| *r == p.radial_pose).map_or("spread", |(id, _)| id).to_string(),
            mantle: p.mantle,
            jumper: p.jumper,
            center_horn: p.center_horn,
        }
    }
}

impl BodyPlanDto {
    fn to_plan(&self) -> Result<pinocchio_skeleton::BodyPlan, String> {
        let shape = BODY_SHAPES
            .iter()
            .find(|(id, _)| *id == self.shape)
            .map(|(_, s)| *s)
            .ok_or_else(|| format!("Forma desconocida: {}", self.shape))?;
        // Límites para que la interfaz no pida esqueletos absurdos
        let clamp = |n: usize, max: usize| n.min(max);
        let ratio = |k: f64, max: f64| if k.is_finite() { k.clamp(0.5, max) } else { 1.0 };
        Ok(pinocchio_skeleton::BodyPlan {
            shape,
            neck: clamp(self.neck, 12).max(1),
            tail: clamp(self.tail, 32),
            trunk: clamp(self.trunk, 16),
            ears: clamp(self.ears, 4),
            wings: clamp(self.wings, 6),
            limbs: clamp(self.limbs, 24),
            limb_segments: clamp(self.limb_segments, 12),
            fins: self.fins,
            pincers: self.pincers,
            antennae: clamp(self.antennae, 6),
            horns: clamp(self.horns, 6),
            jaw: self.jaw,
            tusks: clamp(self.tusks, 6),
            tentacles: clamp(self.tentacles, 3),
            flukes: self.flukes,
            leg_length: ratio(self.leg_length, 2.0),
            // Lo desconocido (un proyecto de una versión más nueva) queda en lo básico
            feet: FEET.iter().find(|(id, _)| *id == self.feet).map_or_else(Default::default, |(_, f)| *f),
            neck_shape: NECK_SHAPES.iter().find(|(id, _)| *id == self.neck_shape).map_or_else(Default::default, |(_, n)| *n),
            humps: clamp(self.humps, 2),
            arm_length: ratio(self.arm_length, 2.0),
            tail_length: ratio(self.tail_length, 3.0),
            sprawl: self.sprawl,
            missing: self.missing & 0b1111,
            heads: self.heads.clamp(1, 5),
            tails: self.tails.clamp(1, 9),
            separate_head: self.separate_head,
            abdomen: clamp(self.abdomen, 12),
            body_width: ratio(self.body_width, 3.0),
            fangs: self.fangs,
            palps: self.palps,
            eye_stalks: self.eye_stalks,
            wing_pairs: self.wing_pairs.clamp(1, 2),
            segmented: self.segmented,
            radial_pose: RADIAL_POSES.iter().find(|(id, _)| *id == self.radial_pose).map_or_else(Default::default, |(_, r)| *r),
            mantle: clamp(self.mantle, 6),
            jumper: self.jumper,
            center_horn: clamp(self.center_horn, 6),
        })
    }
}

/// Plan de una variante con nombre (`plan:<id>`), para editar sus apéndices
#[tauri::command]
pub fn get_body_plan(preset_id: String) -> Option<BodyPlanDto> {
    let id = preset_id.strip_prefix("plan:")?;
    pinocchio_skeleton::BodyPlan::variant(id).map(Into::into)
}

/// Plan sin apéndices extra de una forma base, para armar un cuerpo desde cero
#[tauri::command]
pub fn new_body_plan(shape: String) -> Result<BodyPlanDto, String> {
    let shape = BODY_SHAPES
        .iter()
        .find(|(id, _)| *id == shape)
        .map(|(_, s)| *s)
        .ok_or_else(|| format!("Forma desconocida: {shape}"))?;
    Ok(pinocchio_skeleton::BodyPlan::new(shape).into())
}

/// Genera la plantilla de un plan (forma + apéndices) y la deja como preset
#[tauri::command]
pub fn select_body_plan(plan: BodyPlanDto, state: State<'_, AppState>) -> Result<SkeletonData, String> {
    let skeleton = SkeletonType::Template(plan.to_plan()?.build());
    let data = get_skeleton_data_for_type(&skeleton);
    *state.skeleton_preset.lock().unwrap() = Some(skeleton.clone());
    *state.skeleton.lock().unwrap() = Some(skeleton.clone());
    *state.original_skeleton.lock().unwrap() = Some(skeleton);
    *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
    *state.result.lock().unwrap() = None;
    Ok(data)
}

// ═══════════════════════════════════════════════════════════════════════════
// SKELETON TRANSFORM COMMANDS
// ═══════════════════════════════════════════════════════════════════════════
//
// El esqueleto visible es `gizmo(base)`: `original_skeleton` es la base (preset,
// auto-fit o con huesos editados) y `skeleton_transform` la transformación de
// gizmo. Cada edición mantiene esa relación para que no se pierda al cambiar
// de herramienta.

/// Aplica la transformación de gizmo: escala → rotación XYZ alrededor del
/// pivote → traslación
fn apply_gizmo(p: Vector3, t: &SkeletonTransformParams) -> Vector3 {
    let [rx, ry, rz] = t.rotation.map(f64::to_radians);
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let [px, py, pz] = t.pivot;
    let (x, y, z) = ((p.x() - px) * t.scale, (p.y() - py) * t.scale, (p.z() - pz) * t.scale);
    // X
    let (y, z) = (y * cx - z * sx, y * sx + z * cx);
    // Y
    let (x, z) = (x * cy + z * sy, -x * sy + z * cy);
    // Z
    let (x, y) = (x * cz - y * sz, x * sz + y * cz);
    Vector3::new(x + px + t.translation[0], y + py + t.translation[1], z + pz + t.translation[2])
}

/// Inversa de [`apply_gizmo`]
fn invert_gizmo(p: Vector3, t: &SkeletonTransformParams) -> Vector3 {
    let [rx, ry, rz] = t.rotation.map(f64::to_radians);
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let [px, py, pz] = t.pivot;
    let (x, y, z) = (
        p.x() - t.translation[0] - px,
        p.y() - t.translation[1] - py,
        p.z() - t.translation[2] - pz,
    );
    // Z⁻¹
    let (x, y) = (x * cz + y * sz, -x * sz + y * cz);
    // Y⁻¹
    let (x, z) = (x * cy - z * sy, x * sy + z * cy);
    // X⁻¹
    let (y, z) = (y * cx + z * sx, -y * sx + z * cx);
    let inv = if t.scale.abs() > 1e-12 { 1.0 / t.scale } else { 1.0 };
    Vector3::new(x * inv + px, y * inv + py, z * inv + pz)
}

/// Centro de la caja de las articulaciones
fn joints_center(skeleton: &BasicSkeleton) -> [f64; 3] {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for b in skeleton.bones() {
        for (k, v) in [b.position.x(), b.position.y(), b.position.z()].into_iter().enumerate() {
            min[k] = min[k].min(v);
            max[k] = max[k].max(v);
        }
    }
    if skeleton.num_bones() == 0 {
        return [0.0; 3];
    }
    [0, 1, 2].map(|k| (min[k] + max[k]) / 2.0)
}

/// Pivote del esqueleto visible (el de la base, llevado por el gizmo)
fn visible_pivot(t: &SkeletonTransformParams) -> Option<[f64; 3]> {
    (!t.is_identity()).then(|| [0, 1, 2].map(|k| t.pivot[k] + t.translation[k]))
}

/// Copia editable de cualquier tipo de esqueleto
fn to_basic_skeleton(skeleton_type: &SkeletonType) -> BasicSkeleton {
    match skeleton_type {
        SkeletonType::Custom(s) | SkeletonType::Template(s) => s.clone(),
        other => {
            let data = get_skeleton_data_for_type(other);
            let bones = data
                .bones
                .iter()
                .map(|b| {
                    let pos = Vector3::new(b.position[0], b.position[1], b.position[2]);
                    let bone = match b.parent {
                        Some(parent) => Bone::with_parent(&b.name, pos, parent),
                        None => Bone::new(&b.name, pos),
                    };
                    if b.is_leaf { bone.as_leaf() } else { bone }
                })
                .collect();
            BasicSkeleton::from_bones(bones)
        }
    }
}

/// Base actual; si no hay, se toma el esqueleto visible con gizmo identidad
fn current_base(state: &AppState) -> Result<BasicSkeleton, String> {
    let mut orig = state.original_skeleton.lock().unwrap();
    if orig.is_none() {
        let skel = state.skeleton.lock().unwrap();
        *orig = Some(skel.as_ref().ok_or("No hay esqueleto seleccionado")?.clone());
        *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
    }
    Ok(to_basic_skeleton(orig.as_ref().unwrap()))
}

/// Transforma el esqueleto (escala, traslación, rotación) respecto de la base
#[tauri::command]
pub fn transform_skeleton(
    scale: f64,
    translation: [f64; 3],
    rotation: [f64; 3],
    state: State<'_, AppState>,
) -> Result<SkeletonData, String> {
    let base = current_base(&state)?;
    // El pivote se elige al salir de la identidad y se mantiene mientras dure
    // la transformación
    let current = *state.skeleton_transform.lock().unwrap();
    let pivot = if current.is_identity() { joints_center(&base) } else { current.pivot };
    let params = SkeletonTransformParams { scale, translation, rotation, pivot };
    let skel = pinocchio_skeleton::map_positions(&base, |p| apply_gizmo(p, &params));
    let mut data = skeleton_to_data(&skel);
    data.pivot = visible_pivot(&params);

    *state.skeleton_transform.lock().unwrap() = params;
    *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(skel));
    *state.result.lock().unwrap() = None;

    Ok(data)
}

/// Mueve un hueso individual (posición en coordenadas del esqueleto visible).
/// Con `mirror`, su par del otro lado (`hand_l` ↔ `hand_r`) se mueve al
/// reflejo en el plano de simetría del esqueleto.
#[tauri::command]
pub fn move_bone(
    bone_index: usize,
    position: [f64; 3],
    mirror: Option<bool>,
    state: State<'_, AppState>,
) -> Result<SkeletonData, String> {
    let mut base = current_base(&state)?;
    if bone_index >= base.num_bones() {
        return Err(format!("Índice de hueso fuera de rango: {}", bone_index));
    }
    let params = *state.skeleton_transform.lock().unwrap();

    // La base guarda la edición sin el gizmo, así sobrevive a cambios de transformación.
    // El plano de simetría se mide en la base antes de mover (la base no tiene
    // el giro del gizmo, así que el reflejo no depende de él)
    let pos = invert_gizmo(Vector3::new(position[0], position[1], position[2]), &params);
    let pair = mirror
        .unwrap_or(false)
        .then(|| pinocchio_skeleton::mirror_pairs(&base)[bone_index])
        .flatten();
    let plane = pair.and_then(|_| pinocchio_skeleton::symmetry_plane(&base));
    base.bones_mut()[bone_index].position = pos;
    if let (Some(pair), Some(plane)) = (pair, plane) {
        base.bones_mut()[pair].position = pinocchio_skeleton::reflect(pos, plane);
    }

    let skel = pinocchio_skeleton::map_positions(&base, |p| apply_gizmo(p, &params));
    let mut data = skeleton_to_data(&skel);
    data.pivot = visible_pivot(&params);

    *state.original_skeleton.lock().unwrap() = Some(SkeletonType::Custom(base));
    *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(skel));
    *state.result.lock().unwrap() = None;

    Ok(data)
}

/// Pone todas las articulaciones en `positions` (coordenadas del esqueleto
/// visible) sin cambiar la estructura: el ajuste fino que mueve varias a la
/// vez (un miembro girado, un hueso alargado, un lado copiado al otro).
#[tauri::command]
pub fn set_bone_positions(positions: Vec<[f64; 3]>, state: State<'_, AppState>) -> Result<SkeletonData, String> {
    let mut base = current_base(&state)?;
    if positions.len() != base.num_bones() {
        return Err(format!("Se esperaban {} posiciones y llegaron {}", base.num_bones(), positions.len()));
    }
    if positions.iter().flatten().any(|v| !v.is_finite()) {
        return Err("Posición inválida".into());
    }
    let params = *state.skeleton_transform.lock().unwrap();
    for (bone, p) in base.bones_mut().iter_mut().zip(&positions) {
        bone.position = invert_gizmo(Vector3::new(p[0], p[1], p[2]), &params);
    }
    let skel = pinocchio_skeleton::map_positions(&base, |p| apply_gizmo(p, &params));
    let mut data = skeleton_to_data(&skel);
    data.pivot = visible_pivot(&params);
    *state.original_skeleton.lock().unwrap() = Some(SkeletonType::Custom(base));
    *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(skel));
    *state.result.lock().unwrap() = None;
    Ok(data)
}

/// Escribe un archivo de texto en la ruta que eligió el diálogo de guardado
/// (esqueletos JSON y otros datos que arma la interfaz)
#[tauri::command]
pub fn write_text_file(path: String, contents: String) -> Result<(), String> {
    std::fs::write(&path, contents).map_err(|e| format!("No se pudo escribir {path}: {e}"))
}

/// Hueso de un esqueleto armado en la interfaz (editor o JSON importado)
#[derive(Debug, Clone, Deserialize)]
pub struct BoneInput {
    pub name: String,
    /// Posición en coordenadas del esqueleto visible
    pub position: [f64; 3],
    pub parent: Option<usize>,
}

/// Reemplaza el esqueleto por uno armado en la interfaz: huesos agregados o
/// borrados, o un esqueleto JSON. Pasa a ser también la plantilla del ajuste
/// automático. Los pesos se descartan (cambió la cantidad de huesos).
#[tauri::command]
pub fn set_skeleton_bones(bones: Vec<BoneInput>, state: State<'_, AppState>) -> Result<SkeletonData, String> {
    let n = bones.len();
    if n == 0 {
        return Err("El esqueleto no tiene huesos".into());
    }
    let mut names = std::collections::HashSet::new();
    for (i, b) in bones.iter().enumerate() {
        if b.name.trim().is_empty() || !names.insert(b.name.as_str()) {
            return Err(format!("Nombre de hueso vacío o repetido: «{}»", b.name));
        }
        if b.position.iter().any(|v| !v.is_finite()) {
            return Err(format!("Posición inválida en {}", b.name));
        }
        if b.parent.is_some_and(|p| p >= n || p == i) {
            return Err(format!("Padre inválido en {}", b.name));
        }
    }
    // Sin ciclos: subiendo por los padres se llega a una raíz en menos de n pasos
    for i in 0..n {
        let mut j = i;
        for _ in 0..=n {
            match bones[j].parent {
                Some(p) => j = p,
                None => break,
            }
        }
        if bones[j].parent.is_some() {
            return Err("Los padres de los huesos forman un ciclo".into());
        }
    }

    let params = *state.skeleton_transform.lock().unwrap();
    let has_children: Vec<bool> = (0..n).map(|i| bones.iter().any(|b| b.parent == Some(i))).collect();
    let base = BasicSkeleton::from_bones(
        bones
            .iter()
            .enumerate()
            .map(|(i, b)| Bone {
                name: b.name.clone(),
                position: invert_gizmo(Vector3::new(b.position[0], b.position[1], b.position[2]), &params),
                parent: b.parent,
                is_leaf: !has_children[i],
            })
            .collect(),
    );
    let skel = pinocchio_skeleton::map_positions(&base, |p| apply_gizmo(p, &params));
    let mut data = skeleton_to_data(&skel);
    data.pivot = visible_pivot(&params);

    *state.skeleton_preset.lock().unwrap() = Some(SkeletonType::Template(base.clone()));
    *state.original_skeleton.lock().unwrap() = Some(SkeletonType::Custom(base));
    *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(skel));
    *state.result.lock().unwrap() = None;
    Ok(data)
}

/// Pose como reposo: cada articulación pasa a estar donde la deja la pose
/// (`positions`, en coordenadas del esqueleto visible). Los pesos se
/// conservan: la piel queda ligada a los huesos en su lugar nuevo, así que la
/// malla en reposo no cambia.
#[tauri::command]
pub fn apply_rest_pose(positions: Vec<[f64; 3]>, state: State<'_, AppState>) -> Result<SkeletonData, String> {
    let mut base = current_base(&state)?;
    if positions.len() != base.num_bones() {
        return Err(format!("Se esperaban {} articulaciones, llegaron {}", base.num_bones(), positions.len()));
    }
    let params = *state.skeleton_transform.lock().unwrap();
    let visible: Vec<Vector3> = positions.iter().map(|p| Vector3::new(p[0], p[1], p[2])).collect();
    for (bone, &p) in base.bones_mut().iter_mut().zip(&visible) {
        bone.position = invert_gizmo(p, &params);
    }
    let skel = pinocchio_skeleton::map_positions(&base, |p| apply_gizmo(p, &params));
    let mut data = skeleton_to_data(&skel);
    data.pivot = visible_pivot(&params);

    *state.original_skeleton.lock().unwrap() = Some(SkeletonType::Custom(base));
    *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(skel));
    if let Some(result) = state.result.lock().unwrap().as_mut() {
        if result.bone_positions.len() == visible.len() {
            result.bone_rest_transforms = visible.iter().map(|&p| pinocchio_math::Transform::from_translation(p)).collect();
            result.bone_positions = visible;
        }
    }
    Ok(data)
}

/// Resultado del ajuste automático
#[derive(Debug, Clone, Serialize)]
pub struct AutoFitResult {

    pub skeleton: SkeletonData,
    /// Similitud de proporciones con la plantilla (1 = idénticas)
    pub quality: f64,
    /// Extremidades detectadas en la malla
    pub extremities: usize,
    /// Puntas de extremidades que ningún hueso usa (trompa, orejas…)
    pub unused_extremities: Vec<[f64; 3]>,
}

/// Ajusta el esqueleto a la malla: detecta las extremidades, busca la
/// orientación de la plantilla y coloca cada articulación en el eje medial.
///
/// Parte del preset elegido (no de las ediciones) y usa el mismo algoritmo que
/// `autorig`. El resultado pasa a ser la base editable, sin gizmo.
#[tauri::command]
pub async fn auto_fit_skeleton(app: AppHandle) -> Result<AutoFitResult, String> {
    in_background(app, auto_fit_skeleton_impl).await
}

fn auto_fit_skeleton_impl(state: &AppState) -> Result<AutoFitResult, String> {
    let mesh = active_mesh(state)?;
    let preset = state.skeleton_preset.lock().unwrap().clone();
    let (template, fit) = match preset {
        Some(preset) => (to_basic_skeleton(&preset), SkeletonFit::Auto),
        None => {
            let skeleton_lock = state.skeleton.lock().unwrap();
            (to_basic_skeleton(skeleton_lock.as_ref().ok_or("No hay esqueleto seleccionado")?), SkeletonFit::None)
        }
    };
    let report = pinocchio_core::fit_to_mesh(&mesh, &template, fit, 96).map_err(|e| format!("No se pudo ajustar: {e}"))?;
    let data = skeleton_to_data(&report.skeleton);
    let to_array = |p: Vector3| [p.x(), p.y(), p.z()];

    *state.original_skeleton.lock().unwrap() = Some(SkeletonType::Custom(report.skeleton.clone()));
    *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
    *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(report.skeleton));
    *state.result.lock().unwrap() = None;

    Ok(AutoFitResult {
        skeleton: data,
        quality: report.quality,
        extremities: report.extremities.len(),
        unused_extremities: report.unused_extremities.iter().map(|&e| to_array(report.extremities[e])).collect(),
    })
}

/// Centra articulaciones en el volumen de la malla (en la sección del
/// miembro, sin deslizarlas a lo largo). Sin `bones`, todas.
#[tauri::command]
pub async fn center_bones(app: AppHandle, bones: Option<Vec<usize>>) -> Result<SkeletonData, String> {
    in_background(app, move |state| {
        let centering = {
            let mut cache = state.joint_centering.lock().unwrap();
            if cache.is_none() {
                let mesh = active_mesh(state)?;
                *cache = Some(std::sync::Arc::new(pinocchio_embedding::JointCentering::new(&mesh, 128)));
            }
            cache.clone().expect("recién calculado")
        };
        let visible = {
            let skeleton_lock = state.skeleton.lock().unwrap();
            to_basic_skeleton(skeleton_lock.as_ref().ok_or("No hay esqueleto seleccionado")?)
        };
        let joints = bones.unwrap_or_else(|| (0..visible.num_bones()).collect());
        let centered = centering.center(&visible, &joints);
        let data = skeleton_to_data(&centered);

        // El resultado es la nueva base, sin gizmo
        *state.original_skeleton.lock().unwrap() = Some(SkeletonType::Custom(centered.clone()));
        *state.skeleton_transform.lock().unwrap() = SkeletonTransformParams::default();
        *state.skeleton.lock().unwrap() = Some(SkeletonType::Custom(centered));
        *state.result.lock().unwrap() = None;
        Ok(data)
    })
    .await
}

// ═══════════════════════════════════════════════════════════════════════════
// AUTORIG COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Ejecuta el autorig con progress reporting
///
/// El cálculo corre en un hilo bloqueante para no ocupar el runtime async; el
/// flag `processing` se libera siempre (también ante errores o panics).
#[tauri::command]
pub async fn run_autorig(
    config: AutorigConfig,
    on_progress: Channel<Progress>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let _guard = state
        .try_begin_processing()
        .ok_or("Ya hay un proceso en curso")?;

    // La malla activa: la retopologizada si la hay, así los pesos se calculan
    // sobre la malla que se ve, se pinta y se exporta
    let on_quad = state.active_is_quad();
    let mesh = active_mesh(&state)?;
    let skeleton_type = state
        .skeleton
        .lock()
        .unwrap()
        .clone()
        .ok_or("No hay esqueleto seleccionado")?;

    let mut pinocchio_config = match config.quality.as_str() {
        "fast" => PinocchioConfig::fast(),
        "high" => PinocchioConfig::high_quality(),
        _ => PinocchioConfig::default(),
    };
    if let Some(dw) = config.diffusion_weight {
        pinocchio_config = pinocchio_config.with_diffusion_weight(dw);
    }
    if let Some(mi) = config.max_influences {
        pinocchio_config = pinocchio_config.with_max_influences(mi);
    }
    // Los presets son plantillas que autorig encaja en la malla; un esqueleto
    // Custom ya fue ajustado o editado sobre la malla y se usa tal cual.
    let pinocchio_config = pinocchio_config.with_skeleton_fit(match skeleton_type {
        SkeletonType::Custom(_) => SkeletonFit::Exact,
        _ => SkeletonFit::Auto,
    });

    let progress = on_progress.clone();
    let output = tauri::async_runtime::spawn_blocking(move || {
        let report = |stage: AutorigStage| {
            let message = match stage {
                AutorigStage::Preparing => "Preparando malla...",
                AutorigStage::Embedding => "Ajustando el esqueleto a la malla...",
                AutorigStage::Weights => "Calculando pesos de skinning...",
                AutorigStage::Done => "Terminado",
            };
            let _ = progress.send(Progress {
                stage: stage.name().to_string(),
                percent: stage.progress(),
                message: message.to_string(),
            });
        };
        let config = Some(pinocchio_config);
        match &skeleton_type {
            SkeletonType::Human => autorig_with_progress(&mesh, &HumanSkeleton::new(), config, report),
            SkeletonType::Quad => autorig_with_progress(&mesh, &QuadSkeleton::new(), config, report),
            SkeletonType::Horse => autorig_with_progress(&mesh, &HorseSkeleton::new(), config, report),
            SkeletonType::Centaur => autorig_with_progress(&mesh, &CentaurSkeleton::new(), config, report),
            SkeletonType::Bird => autorig_with_progress(&mesh, &BirdSkeleton::new(), config, report),
            SkeletonType::Spider => autorig_with_progress(&mesh, &SpiderSkeleton::new(), config, report),
            SkeletonType::Serpent => autorig_with_progress(&mesh, &SerpentSkeleton::default(), config, report),
            SkeletonType::Mech => autorig_with_progress(&mesh, &MechSkeleton::new(), config, report),
            SkeletonType::Custom(skel) | SkeletonType::Template(skel) => {
                autorig_with_progress(&mesh, skel, config, report)
            }
        }
    })
    .await
    .map_err(|e| format!("El autorig terminó inesperadamente: {e}"))?
    .map_err(|e| format!("Error en autorig: {e}"))?;

    let _ = on_progress.send(Progress {
        stage: "done".to_string(),
        percent: 100,
        message: format!(
            "Completado: {} vértices, {} huesos",
            output.stats.num_vertices, output.stats.num_bones
        ),
    });
    state.rig_on_quad.store(on_quad, std::sync::atomic::Ordering::SeqCst);
    *state.result.lock().unwrap() = Some(output);
    Ok(())
}

/// Obtiene los datos de pesos para visualización
#[tauri::command]
pub async fn get_weights_data(app: AppHandle) -> Result<Response, String> {
    let bytes = in_background(app, |state| get_weights_data_impl(state).map(|d| d.to_bytes())).await?;
    Ok(Response::new(bytes))
}

/// Influencia estimada de los huesos (vista previa sin pesos calculados), en
/// núcleos aparte. El cuerpo viaja crudo, en little-endian: `u32` huesos,
/// `u32` influencias por vértice, por hueso `f32` x, y, z + `i32` padre (-1 =
/// raíz), y después las posiciones de los vértices (`f32` x, y, z). Devuelve
/// por vértice los pares (hueso, peso) en `f32`, como `estimateInfluence`.
#[tauri::command]
pub async fn estimate_bone_influence(request: tauri::ipc::Request<'_>) -> Result<Response, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Faltan los datos de la influencia".to_string());
    };
    let bytes = bytes.clone();
    let out = tauri::async_runtime::spawn_blocking(move || -> Result<Vec<u8>, String> {
        let word = |i: usize| -> Option<[u8; 4]> { bytes.get(4 * i..4 * i + 4)?.try_into().ok() };
        let bad = || "Datos de influencia incompletos".to_string();
        let num_bones = u32::from_le_bytes(word(0).ok_or_else(bad)?) as usize;
        let k = (u32::from_le_bytes(word(1).ok_or_else(bad)?) as usize).min(16);
        let start = 2 + 4 * num_bones;
        if bytes.len() < 4 * start || (bytes.len() - 4 * start) % 12 != 0 {
            return Err(bad());
        }
        let f = |i: usize| f32::from_le_bytes(word(i).unwrap());
        let bones: Vec<([f32; 3], Option<usize>)> = (0..num_bones)
            .map(|b| {
                let o = 2 + 4 * b;
                let parent = i32::from_le_bytes(word(o + 3).unwrap());
                ([f(o), f(o + 1), f(o + 2)], usize::try_from(parent).ok().filter(|&p| p < num_bones))
            })
            .collect();
        let positions: Vec<f32> = bytes[4 * start..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        let weights = pinocchio_attachment::estimate_influence(&positions, &bones, k);
        Ok(weights.iter().flat_map(|w| w.to_le_bytes()).collect())
    })
    .await
    .map_err(|e| format!("La tarea terminó inesperadamente: {e}"))??;
    Ok(Response::new(out))
}

/// Pesos en el orden de vértices del visor (con el rig sobre la malla de
/// quads, los vértices duplicados en costuras UV repiten la fila de su vértice)
pub(crate) fn get_weights_data_impl(state: &AppState) -> Result<WeightsData, String> {
    let view_map = rig_view_map(state)?;
    let result_lock = state.result.lock().unwrap();
    let result = result_lock.as_ref().ok_or("No hay resultado de autorig")?;

    let skeleton_lock = state.skeleton.lock().unwrap();
    let skeleton_type = skeleton_lock.as_ref().ok_or("No hay esqueleto")?;

    let bone_names = get_bone_names(skeleton_type);
    let num_bones = bone_names.len();
    let max_influences = 4;

    let (indices, weights_raw) = result.export_weights(max_influences);
    let rig_vertices: Vec<usize> = view_map.unwrap_or_else(|| (0..result.attachment.num_vertices()).collect());
    let num_vertices = rig_vertices.len();

    let mut weights = Vec::with_capacity(num_vertices * max_influences * 2);
    for &vert_idx in &rig_vertices {
        for i in 0..max_influences {
            weights.push(indices[vert_idx][i] as f32);
            weights.push(weights_raw[vert_idx][i] as f32);
        }
    }

    Ok(WeightsData {
        num_vertices,
        num_bones,
        bone_names,
        weights,
        max_influences,
    })
}

/// Reemplaza los pesos de algunos vértices (pincel de pesos). `vertices` son
/// índices del visor y `influences` trae, por vértice, pares `(hueso, peso)`
/// planos; los pesos se normalizan. Es lo que usa la exportación.
#[tauri::command]
pub async fn set_vertex_weights(app: AppHandle, vertices: Vec<u32>, influences: Vec<f32>) -> Result<(), String> {
    in_background(app, move |state| {
        let view_map = rig_view_map(state)?;
        let mut result_lock = state.result.lock().unwrap();
        let result = result_lock.as_mut().ok_or("No hay pesos calculados")?;
        if vertices.is_empty() {
            return Ok(());
        }
        if !influences.len().is_multiple_of(2 * vertices.len()) {
            return Err("Formato de pesos inválido".to_string());
        }
        let per_vertex = influences.len() / vertices.len();
        let num_bones = result.attachment.num_bones();
        let num_vertices = result.attachment.num_vertices();
        for (&v, row) in vertices.iter().zip(influences.chunks(per_vertex)) {
            let v = match &view_map {
                Some(map) => *map.get(v as usize).ok_or_else(|| format!("Vértice fuera de rango: {v}"))?,
                None => v as usize,
            };
            if v >= num_vertices {
                return Err(format!("Vértice fuera de rango: {v}"));
            }
            let mut dense = vec![0.0; num_bones];
            for pair in row.chunks(2) {
                let (bone, weight) = (pair[0] as usize, pair[1] as f64);
                if bone < num_bones {
                    dense[bone] += weight.max(0.0);
                }
            }
            result.attachment.set_weights(v, &dense);
        }
        Ok(())
    })
    .await
}

/// Simetría para pintar pesos en espejo: cabecera `[vértices, huesos]` (u32),
/// luego el vértice espejo de cada vértice y el hueso par de cada hueso
/// (`u32::MAX` = sin espejo), en el orden de vértices del visor. El plano es el
/// de simetría del esqueleto.
#[tauri::command]
pub async fn get_weight_mirror(app: AppHandle) -> Result<Response, String> {
    let bytes = in_background(app, |state| {
        // Posiciones de los vértices del visor de la malla del rig
        let positions: Vec<Vector3> = if state.rig_on_quad.load(std::sync::atomic::Ordering::SeqCst) {
            let quad = state.quad_mesh.lock().unwrap();
            let skin = state.quad_skin.lock().unwrap();
            let (data, _) = quad_view(quad.as_ref().ok_or("No hay malla retopologizada")?, skin.as_ref());
            data.positions.chunks(3).map(|p| Vector3::new(p[0] as f64, p[1] as f64, p[2] as f64)).collect()
        } else {
            let mesh = state.mesh.lock().unwrap();
            mesh.as_ref().ok_or("No hay malla cargada")?.vertices.iter().map(|v| v.position).collect()
        };
        let skeleton = {
            let lock = state.skeleton.lock().unwrap();
            to_basic_skeleton(lock.as_ref().ok_or("No hay esqueleto")?)
        };
        let bones: Vec<u32> = pinocchio_skeleton::mirror_pairs(&skeleton)
            .into_iter()
            .map(|p| p.map_or(u32::MAX, |b| b as u32))
            .collect();
        let vertices = match pinocchio_skeleton::symmetry_plane(&skeleton) {
            Some(plane) => mirror_vertices(&positions, plane),
            None => vec![u32::MAX; positions.len()],
        };
        let mut out = Vec::with_capacity(4 * (2 + vertices.len() + bones.len()));
        for w in [vertices.len() as u32, bones.len() as u32].iter().chain(&vertices).chain(&bones) {
            out.extend_from_slice(&w.to_le_bytes());
        }
        Ok(out)
    })
    .await?;
    Ok(Response::new(bytes))
}

/// Vértice más cercano al reflejo de cada vértice (si está a menos del 2 % de
/// la diagonal de la caja de los vértices; si no, `u32::MAX`).
fn mirror_vertices(positions: &[Vector3], plane: (Vector3, Vector3)) -> Vec<u32> {
    use rayon::prelude::*;
    let (lo, hi) = positions.iter().fold(
        (Vector3::new(f64::MAX, f64::MAX, f64::MAX), Vector3::new(f64::MIN, f64::MIN, f64::MIN)),
        |(lo, hi), p| (lo.min(p), hi.max(p)),
    );
    let tolerance = if positions.is_empty() { 0.0 } else { lo.distance(&hi) * 0.02 };
    let cell = tolerance.max(1e-12);
    let key = |p: &Vector3| [p.x(), p.y(), p.z()].map(|c| (c / cell).floor() as i64);
    let mut grid: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    for (i, p) in positions.iter().enumerate() {
        grid.entry(key(p)).or_default().push(i as u32);
    }
    positions
        .par_iter()
        .map(|p| {
            let q = pinocchio_skeleton::reflect(*p, plane);
            let [kx, ky, kz] = key(&q);
            let mut best = (tolerance, u32::MAX);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for dz in -1..=1 {
                        for &j in grid.get(&[kx + dx, ky + dy, kz + dz]).into_iter().flatten() {
                            let d = positions[j as usize].distance(&q);
                            if d < best.0 {
                                best = (d, j);
                            }
                        }
                    }
                }
            }
            best.1
        })
        .collect()
}

/// Obtiene los datos del esqueleto embebido
#[tauri::command]
pub fn get_skeleton_data(state: State<'_, AppState>) -> Result<SkeletonData, String> {
    skeleton_data_impl(&state)
}

/// El esqueleto como lo ve el visor (posiciones ajustadas a la malla si ya se ajustó)
pub(crate) fn skeleton_data_impl(state: &AppState) -> Result<SkeletonData, String> {
    let skeleton_lock = state.skeleton.lock().unwrap();
    let skeleton_type = skeleton_lock.as_ref().ok_or("No hay esqueleto seleccionado")?;

    let result_lock = state.result.lock().unwrap();

    if let Some(result) = result_lock.as_ref() {
        let base_data = get_skeleton_data_for_type(skeleton_type);

        let bones: Vec<BoneData> = base_data
            .bones
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let pos = result
                    .bone_positions
                    .get(i)
                    .map(|p| [p.x(), p.y(), p.z()])
                    .unwrap_or(b.position);
                BoneData {
                    name: b.name.clone(),
                    position: pos,
                    parent: b.parent,
                    is_leaf: b.is_leaf,
                }
            })
            .collect();

        Ok(SkeletonData {
            bones,
            edges: base_data.edges,
            pivot: visible_pivot(&state.skeleton_transform.lock().unwrap()),
        })
    } else {
        let mut data = get_skeleton_data_for_type(skeleton_type);
        data.pivot = visible_pivot(&state.skeleton_transform.lock().unwrap());
        Ok(data)
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// RETOPOLOGY COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Ejecuta la retopología con QuadriFlow
///
/// Corre en un hilo bloqueante; el flag `processing` se libera siempre.
#[tauri::command]
pub async fn run_retopology(
    config: RetopologyConfig,
    on_progress: Channel<Progress>,
    state: State<'_, AppState>,
) -> Result<QuadMeshInfo, String> {
    let _guard = state
        .try_begin_processing()
        .ok_or("Ya hay un proceso en curso")?;

    let mesh = state.mesh.lock().unwrap().clone().ok_or("No hay malla cargada")?;
    let scene = state.scene.lock().unwrap().clone();

    let _ = on_progress.send(Progress {
        stage: "preparing".to_string(),
        percent: 0,
        message: "Preparando retopología...".to_string(),
    });

    let mut remesh_config = config.to_remesh_config()?;
    // Sin UV no hay piel que conservar: las costuras serían solo de normales
    // o materiales
    let has_uvs = scene.as_ref().is_some_and(|s| s.world_primitives().iter().any(|p| p.uvs.is_some()));
    remesh_config.preserve_seams &= has_uvs;

    let progress = on_progress.clone();
    let per_object = config.per_object.unwrap_or(true);
    let (quad_mesh, quality, skin, objects) = tauri::async_runtime::spawn_blocking(move || {
        let report = |stage: quadriflow_core::RemeshStage, message: &str| {
            let _ = progress.send(Progress {
                stage: stage.name().to_string(),
                percent: stage.progress(),
                message: message.to_string(),
            });
        };
        // Un objeto por material de origen (el mismo criterio que al desplegar)
        let groups = per_object
            .then(|| {
                let scene = scene.as_ref()?;
                let surface = uv_core::scene_surface(scene).or_else(|| uv_core::material_surface(scene))?;
                let positions: Vec<[f64; 3]> =
                    mesh.vertices.iter().map(|v| [v.position.x(), v.position.y(), v.position.z()]).collect();
                let faces: Vec<[usize; 3]> = (0..mesh.num_faces()).map(|i| mesh.get_face_vertices(i)).collect();
                let groups = uv_core::face_groups(&surface, &positions, &faces);
                let first = *groups.first()?;
                groups.iter().any(|&g| g != first).then_some(groups)
            })
            .flatten();
        let (quads, objects) = match groups {
            Some(groups) => {
                let result = quadriflow_core::remesh_groups(&mesh, &groups, &remesh_config, report)?;
                let names = |g: usize| {
                    g.checked_sub(1)
                        .and_then(|m| scene.as_ref()?.materials.get(m))
                        .map(|m| m.name.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| if g == 0 { "Sin material".to_string() } else { format!("Material {g}") })
                };
                let objects = result
                    .reports
                    .iter()
                    .map(|r| RetopologyObject {
                        name: names(r.group),
                        faces_in: r.faces_in,
                        target: r.target,
                        quads: r.quads_out,
                        error: r.error.clone(),
                    })
                    .collect();
                (result.mesh, objects)
            }
            None => (remesh_with_callback(&mesh, &remesh_config, report)?, Vec::new()),
        };
        let quality = quadriflow_core::quality::analyze(&quads, Some(&mesh));
        let skin = scene.as_ref().and_then(|scene| {
            let surface = uv_core::scene_surface(scene)?;
            let _ = progress.send(Progress {
                stage: "uv".to_string(),
                percent: 99,
                message: "Trasladando el mapa UV...".to_string(),
            });
            let (positions, faces) = quad_arrays(&quads);
            Some(uv_core::transferred_skin(scene, &surface, &positions, &faces))
        });
        Ok::<_, quadriflow_core::RemeshError>((quads, quality, skin, objects))
    })
    .await
    .map_err(|e| format!("La retopología terminó inesperadamente: {e}"))?
    .map_err(|e| format!("Error en retopología: {e}"))?;

    // Las etapas siguientes pasan a usar la malla nueva. El rig la sigue: el
    // esqueleto ya estaba ajustado a la forma y los pesos se trasladan desde
    // la malla donde se calcularon (la original o la retopología anterior)
    let rig = state.result.lock().unwrap().take();
    let rig_source = if state.rig_on_quad.load(std::sync::atomic::Ordering::SeqCst) {
        state.quad_mesh.lock().unwrap().as_ref().map(quad_as_mesh)
    } else {
        state.mesh.lock().unwrap().clone()
    };
    let rig = match (rig, rig_source) {
        (Some(mut rig), Some(source)) => {
            let _ = on_progress.send(Progress {
                stage: "rig".to_string(),
                percent: 100,
                message: "Trasladando los pesos a la malla nueva...".to_string(),
            });
            let target = quad_as_mesh(&quad_mesh);
            tauri::async_runtime::spawn_blocking(move || move_rig(&mut rig, &source, &target).then_some(rig))
                .await
                .ok()
                .flatten()
        }
        _ => None,
    };

    let info = QuadMeshInfo {
        num_vertices: quad_mesh.num_vertices(),
        num_quads: quad_mesh.num_faces(),
        bounding_box: calculate_quad_mesh_bounds(&quad_mesh),
        quality: quality.into(),
        uv_seam_faces: skin.as_ref().and_then(|s| match s.info {
            uv_core::SkinInfo::Transferred { seam_faces } => Some(seam_faces),
            uv_core::SkinInfo::Unwrapped { .. } => None,
        }),
        rig_kept: rig.is_some(),
        objects,
    };

    let _ = on_progress.send(Progress {
        stage: "done".to_string(),
        percent: 100,
        message: format!(
            "Retopología completada: {} vértices, {} quads",
            info.num_vertices, info.num_quads
        ),
    });

    *state.quad_mesh.lock().unwrap() = Some(quad_mesh);
    *state.quad_skin.lock().unwrap() = skin;
    state.use_retopology.store(true, std::sync::atomic::Ordering::SeqCst);
    state.active_mesh_changed();
    state.rig_on_quad.store(rig.is_some(), std::sync::atomic::Ordering::SeqCst);
    *state.result.lock().unwrap() = rig;
    Ok(info)
}

/// Obtiene los datos de la malla de quads para renderizar en Three.js
#[tauri::command]
pub async fn get_quad_mesh_data(app: AppHandle) -> Result<Response, String> {
    let bytes = in_background(app, |state| {
        get_quad_mesh_data_impl(state).map(|d| {
            let mut out = pack_mesh(&d.positions, &d.normals, d.uvs.as_deref(), &d.indices, &d.quad_indices);
            append_groups(&mut out, &d.groups);
            // El objeto de cada grupo es su material de la piel (como el nodo
            // del archivo en la malla original): el visor los elige por él
            if !d.groups.is_empty() {
                for group in &d.groups {
                    out.extend_from_slice(&group[2].to_le_bytes());
                }
            }
            out
        })
    })
    .await?;
    Ok(Response::new(bytes))
}

fn get_quad_mesh_data_impl(state: &AppState) -> Result<QuadMeshData, String> {
    let quad_lock = state.quad_mesh.lock().unwrap();
    let quad = quad_lock.as_ref().ok_or("No hay malla de quads")?;
    let skin_lock = state.quad_skin.lock().unwrap();
    Ok(quad_view(quad, skin_lock.as_ref()).0)
}

/// Datos del visor de la malla de quads y, por cada vértice mostrado, su
/// vértice de quads (con piel, un vértice se duplica en las costuras UV).
fn quad_view(quad: &quadriflow_core::QuadMesh, skin: Option<&uv_core::Skin<4>>) -> (QuadMeshData, Vec<usize>) {
    let skin = skin.filter(|s| s.corners.len() == quad.num_faces());
    let (positions, faces) = quad_arrays(quad);
    let no_uvs;
    let corners = match skin {
        Some(s) => &s.corners,
        None => {
            no_uvs = vec![[[0.0f32; 2]; 4]; faces.len()];
            &no_uvs
        }
    };
    // Mismas normales que al exportar; con piel, un vértice por (vértice, UV)
    let frames = uv_core::corner_frames(&positions, &faces, corners);
    let mut ids: HashMap<(usize, [u32; 2]), u32> = HashMap::new();
    let mut source = Vec::new();
    let mut data = QuadMeshData {
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: skin.map(|_| Vec::new()),
        indices: Vec::with_capacity(faces.len() * 6),
        quad_indices: Vec::with_capacity(faces.len() * 4),
        groups: Vec::new(),
    };
    // Con piel, las caras en orden de material para que cada uno sea un rango
    let material = |f: usize| skin.and_then(|s| s.face_material[f]).map_or(u32::MAX, |m| m as u32);
    let mut order: Vec<usize> = (0..faces.len()).collect();
    if skin.is_some() {
        order.sort_by_key(|&f| material(f));
    }
    for f in order {
        let face = &faces[f];
        let corner: [u32; 4] = std::array::from_fn(|k| {
            let uv = corners[f][k];
            *ids.entry((face[k], uv.map(f32::to_bits))).or_insert_with(|| {
                data.positions.extend(positions[face[k]].map(|c| c as f32));
                data.normals.extend(frames.normals[f][k]);
                if let Some(uvs) = &mut data.uvs {
                    uvs.extend(uv);
                }
                source.push(face[k]);
                (data.positions.len() / 3 - 1) as u32
            })
        });
        data.quad_indices.extend(corner);
        let [a, b, c, d] = corner;
        let start = data.indices.len() as u32;
        data.indices.extend([a, b, c, a, c, d]);
        if skin.is_some() {
            match data.groups.last_mut() {
                Some(group) if group[2] == material(f) => group[1] += 6,
                _ => data.groups.push([start, 6, material(f)]),
            }
        }
    }
    (data, source)
}

/// La malla de quads como malla de pinocchio (vértices en el mismo orden,
/// cada quad en dos triángulos)
fn quad_as_mesh(quad: &quadriflow_core::QuadMesh) -> Mesh {
    let positions: Vec<Vector3> = quad.vertices.iter().map(|v| Vector3::new(v.x, v.y, v.z)).collect();
    let triangles: Vec<[usize; 3]> =
        quad.faces.iter().flat_map(|f| [[f.v[0], f.v[1], f.v[2]], [f.v[0], f.v[2], f.v[3]]]).collect();
    Mesh::from_triangles(&positions, &triangles)
}

/// Malla activa para esqueleto y pesos: la de quads tras retopologizar (si
/// no se eligió volver a la original), si no la original.
fn active_mesh(state: &AppState) -> Result<Mesh, String> {
    if state.active_is_quad() {
        let quad = state.quad_mesh.lock().unwrap();
        return Ok(quad_as_mesh(quad.as_ref().ok_or("No hay malla retopologizada")?));
    }
    state.mesh.lock().unwrap().clone().ok_or_else(|| "No hay malla cargada".to_string())
}

/// Vértice del rig de cada vértice que muestra el visor (`None` = el mismo
/// índice: el rig está sobre la malla original, que el visor muestra tal cual).
fn rig_view_map(state: &AppState) -> Result<Option<Vec<usize>>, String> {
    if !state.rig_on_quad.load(std::sync::atomic::Ordering::SeqCst) {
        return Ok(None);
    }
    let quad = state.quad_mesh.lock().unwrap();
    let quad = quad.as_ref().ok_or("El rig era de la malla retopologizada y ya no existe")?;
    let skin = state.quad_skin.lock().unwrap();
    Ok(Some(quad_view(quad, skin.as_ref()).1))
}

/// Qué malla recibe los pesos al exportar
#[derive(Clone, Copy, PartialEq)]
enum WeightTarget {
    Original,
    Retopology,
}

/// Partes del cuerpo de las caras de la malla `target` según el rig: hueso
/// dominante agrupado en cadenas (ver [`crate::body_parts`])
fn body_parts(state: &AppState, target: WeightTarget, faces: &[Vec<usize>]) -> Result<uv_core::SkinParts, String> {
    let source: Vec<Vec<f64>> = {
        let result = state.result.lock().unwrap();
        let result = result.as_ref().ok_or("Cortar por partes usa el rig: calcula primero los pesos")?;
        (0..result.attachment.num_vertices()).map(|v| result.get_weights(v).to_vec()).collect()
    };
    let weights = weights_for(state, source, target)?;
    let skeleton = {
        let lock = state.skeleton.lock().unwrap();
        to_basic_skeleton(lock.as_ref().ok_or("No hay esqueleto")?)
    };
    let names: Vec<String> = skeleton.bones().iter().map(|b| b.name.clone()).collect();
    let parents: Vec<Option<usize>> = skeleton.bones().iter().map(|b| b.parent).collect();
    let (bone_part, part_names) = crate::body_parts::bone_parts(&names, &parents);
    crate::body_parts::face_parts(faces, &weights, &bone_part, &part_names)
        .ok_or_else(|| "El rig no tiene pesos en esta malla".to_string())
}

/// Pesos del rig (por vértice de la malla donde se calcularon) llevados a la
/// malla que se exporta: se trasladan sólo si son mallas distintas.
fn weights_for(state: &AppState, source: Vec<Vec<f64>>, target: WeightTarget) -> Result<Vec<Vec<f64>>, String> {
    let on_quad = state.rig_on_quad.load(std::sync::atomic::Ordering::SeqCst);
    let mesh_lock = state.mesh.lock().unwrap();
    let mesh = mesh_lock.as_ref().ok_or("No hay malla cargada")?;
    let quad_lock = state.quad_mesh.lock().unwrap();
    let quad = || quad_lock.as_ref().ok_or("No hay malla retopologizada");
    let expected = |n: usize| {
        if source.len() == n {
            Ok(())
        } else {
            Err(format!(
                "El rig no corresponde a la malla actual ({} pesos, {n} vértices): vuelve a calcular los pesos",
                source.len()
            ))
        }
    };
    match (target, on_quad) {
        (WeightTarget::Retopology, true) => {
            expected(quad()?.num_vertices())?;
            Ok(source)
        }
        (WeightTarget::Original, false) => {
            expected(mesh.num_vertices())?;
            Ok(source)
        }
        (WeightTarget::Retopology, false) => weights_on_quad_mesh(mesh, &source, quad()?),
        (WeightTarget::Original, true) => {
            let quad = quad()?;
            expected(quad.num_vertices())?;
            let targets: Vec<Vector3> = mesh.vertices.iter().map(|v| v.position).collect();
            Ok(transfer_weights(&quad_as_mesh(quad), &source, &targets))
        }
    }
}

/// Malla activa elegida y si el rig la siguió
#[derive(Debug, Clone, Serialize)]
pub struct ActiveMeshInfo {
    /// Esqueleto y pesos usan la malla retopologizada
    pub retopology: bool,
    /// Había rig y sus pesos pasaron a la malla activa
    pub rig_kept: bool,
}

/// Elige si esqueleto y pesos usan la malla retopologizada (`true`) o la
/// original. El rig pasa a la malla elegida (pesos trasladados).
#[tauri::command]
pub async fn set_active_mesh(app: AppHandle, retopology: bool) -> Result<ActiveMeshInfo, String> {
    use std::sync::atomic::Ordering;
    in_background(app, move |state| {
        state.use_retopology.store(retopology, Ordering::SeqCst);
        *state.joint_centering.lock().unwrap() = None;
        let on_quad = state.active_is_quad();
        let was_on_quad = state.rig_on_quad.load(Ordering::SeqCst);
        let has_rig = state.result.lock().unwrap().is_some();
        if has_rig && was_on_quad != on_quad {
            let quad = state.quad_mesh.lock().unwrap().as_ref().map(quad_as_mesh);
            let original = state.mesh.lock().unwrap().clone();
            let (source, target) = if on_quad { (original, quad) } else { (quad, original) };
            let mut result = state.result.lock().unwrap();
            let moved = match (result.as_mut(), source, target) {
                (Some(rig), Some(source), Some(target)) => move_rig(rig, &source, &target),
                _ => false,
            };
            if moved {
                state.rig_on_quad.store(on_quad, Ordering::SeqCst);
            } else {
                *result = None;
            }
        }
        let rig_kept = state.result.lock().unwrap().is_some();
        Ok(ActiveMeshInfo { retopology: on_quad, rig_kept })
    })
    .await
}

/// Esqueleto y pesos usan la malla retopologizada
#[tauri::command]
pub fn get_active_mesh(state: State<'_, AppState>) -> bool {
    state.active_is_quad()
}

// ═══════════════════════════════════════════════════════════════════════════
// UV / PIEL
// ═══════════════════════════════════════════════════════════════════════════

/// Opciones del desplegado UV
#[derive(Debug, Clone, Deserialize)]
pub struct UvUnwrapConfig {
    /// Lado de las texturas horneadas (px)
    pub texture_size: u32,
    /// Margen entre islas (px)
    pub padding: u32,
    /// Máxima desviación de normal dentro de una isla (grados)
    pub max_angle: f64,
    /// "paintable" (legible para pintar) o "compact" (máximo aprovechamiento)
    #[serde(default)]
    pub layout: Option<String>,
    /// Con el mapa para pintar, una isla por parte del cuerpo según el rig
    #[serde(default)]
    pub by_parts: Option<bool>,
}

impl UvUnwrapConfig {
    /// Cortar por partes del cuerpo: solo tiene sentido en el mapa para pintar
    fn wants_parts(&self) -> bool {
        self.by_parts == Some(true) && self.layout.as_deref() != Some("compact")
    }

    fn unwrap_options(&self) -> uv_core::UnwrapOptions {
        uv_core::UnwrapOptions {
            charts: uv_core::ChartOptions { max_angle: self.max_angle.clamp(15.0, 85.0), ..Default::default() },
            padding: self.padding.clamp(1, 64),
            layout: match self.layout.as_deref() {
                Some("paintable") => uv_core::Layout::Paintable,
                _ => uv_core::Layout::Compact,
            },
            ..Default::default()
        }
    }
}

/// Estado de la piel de la malla retopologizada
#[derive(Debug, Clone, Serialize)]
pub struct UvInfo {
    /// "transferred" (UV del original) o "unwrapped" (desplegado nuevo)
    pub mode: String,
    /// Caras que cruzan costuras del mapa original (solo "transferred")
    pub seam_faces: Option<usize>,
    pub num_charts: Option<usize>,
    /// Estiramiento L2: 1 es isométrico
    pub stretch: Option<f64>,
    /// Fracción del atlas cubierta por islas
    pub coverage: Option<f64>,
    /// Lado de las texturas horneadas (0 si no hay)
    pub texture_size: u32,
    pub has_base_color: bool,
    pub has_normal: bool,
    /// El modelo original tiene UV: se puede volver a trasladarlas
    pub can_restore: bool,
}

fn uv_info<const N: usize>(skin: &uv_core::Skin<N>, scene: Option<&Scene>) -> UvInfo {
    let can_restore = scene.is_some_and(|s| s.world_primitives().iter().any(|p| p.uvs.is_some()));
    let textured = |f: fn(&converter_scene::Material) -> bool| skin.materials.iter().any(f);
    let has_base_color = textured(|m| m.base_color_texture.is_some());
    let has_normal = textured(|m| m.normal_texture.is_some());
    match skin.info {
        uv_core::SkinInfo::Transferred { seam_faces } => UvInfo {
            mode: "transferred".into(),
            seam_faces: Some(seam_faces),
            num_charts: None,
            stretch: None,
            coverage: None,
            texture_size: 0,
            has_base_color,
            has_normal,
            can_restore,
        },
        uv_core::SkinInfo::Unwrapped { num_charts, stretch, coverage, texture_size } => UvInfo {
            mode: "unwrapped".into(),
            seam_faces: None,
            num_charts: Some(num_charts),
            stretch: Some(stretch),
            coverage: Some(coverage),
            texture_size,
            has_base_color,
            has_normal,
            can_restore,
        },
    }
}

/// Piel actual de la malla retopologizada (`None` si no tiene)
#[tauri::command]
pub fn get_uv_info(state: State<'_, AppState>) -> Option<UvInfo> {
    uv_info_impl(&state)
}

pub(crate) fn uv_info_impl(state: &AppState) -> Option<UvInfo> {
    let skin = state.quad_skin.lock().unwrap();
    let scene = state.scene.lock().unwrap();
    skin.as_ref().map(|s| uv_info(s, scene.as_ref()))
}

/// Caras desde las que desplegar toma tiempo (el costo crece más que lineal)
const HEAVY_UNWRAP_FACES: usize = 300_000;

/// Avisos del desplegado: una malla muy densa y el objeto en curso.
fn unwrap_progress(channel: Channel<Progress>, faces: usize) -> impl Fn(usize, usize) {
    if faces > HEAVY_UNWRAP_FACES {
        let _ = channel.send(Progress {
            stage: "unwrap".to_string(),
            percent: 10,
            message: format!("Malla de {faces} caras: tarda; conviene simplificar o retopologizar antes de desplegar"),
        });
    }
    move |done, total| {
        let _ = channel.send(Progress {
            stage: "unwrap".to_string(),
            percent: (10 + 85 * done / total.max(1)) as u32,
            message: format!("Desplegando objeto {} de {total}...", done + 1),
        });
    }
}

/// Despliega la malla retopologizada y hornea sobre el mapa nuevo las
/// texturas del original (color, metal/rugosidad, oclusión, emisión y la
/// normal con el detalle de la malla original)
#[tauri::command]
pub async fn run_uv_unwrap(
    config: UvUnwrapConfig,
    on_progress: Channel<Progress>,
    state: State<'_, AppState>,
) -> Result<UvInfo, String> {
    let _guard = state.try_begin_processing().ok_or("Ya hay un proceso en curso")?;
    let quad = state.quad_mesh.lock().unwrap().clone().ok_or("Primero ejecuta la retopología")?;
    let scene = state.scene.lock().unwrap().clone().ok_or("No hay escena cargada")?;
    if !(64..=8192).contains(&config.texture_size) {
        return Err(format!("Tamaño de textura fuera de rango: {}", config.texture_size));
    }

    let parts = if config.wants_parts() {
        let faces: Vec<Vec<usize>> = quad.faces.iter().map(|f| f.v.to_vec()).collect();
        Some(body_parts(&state, WeightTarget::Retopology, &faces)?)
    } else {
        None
    };

    let _ = on_progress.send(Progress {
        stage: "unwrap".to_string(),
        percent: 10,
        message: "Cortando islas, desplegando y horneando texturas...".to_string(),
    });
    let progress = unwrap_progress(on_progress.clone(), quad.num_faces());
    let skin = tauri::async_runtime::spawn_blocking(move || {
        let (positions, faces) = quad_arrays(&quad);
        let surface = uv_core::scene_surface(&scene);
        let options = uv_core::BakeOptions {
            texture_size: config.texture_size,
            unwrap: config.unwrap_options(),
        };
        uv_core::unwrapped_skin_with_progress(&scene, surface.as_ref(), &positions, &faces, parts.as_ref(), &options, &progress)
    })
    .await
    .map_err(|e| format!("El desplegado terminó inesperadamente: {e}"))?;

    let info = uv_info(&skin, state.scene.lock().unwrap().as_ref());
    *state.quad_skin.lock().unwrap() = Some(skin);
    Ok(info)
}

/// Vuelve a las UV trasladadas del modelo original
#[tauri::command]
pub async fn restore_transferred_uvs(app: AppHandle) -> Result<UvInfo, String> {
    in_background(app, |state| {
        let quad = state.quad_mesh.lock().unwrap().clone().ok_or("Primero ejecuta la retopología")?;
        let scene = state.scene.lock().unwrap().clone().ok_or("No hay escena cargada")?;
        let surface = uv_core::scene_surface(&scene).ok_or("El modelo original no tiene UV")?;
        let (positions, faces) = quad_arrays(&quad);
        let skin = uv_core::transferred_skin(&scene, &surface, &positions, &faces);
        let info = uv_info(&skin, Some(&scene));
        *state.quad_skin.lock().unwrap() = Some(skin);
        Ok(info)
    })
    .await
}

/// Resultado de desplegar la malla original
#[derive(Debug, Clone, Serialize)]
pub struct UnwrapOriginalInfo {
    pub uv: UvInfo,
    pub mesh_info: MeshInfo,
    /// Había rig y pasó a la malla desplegada
    pub rig_kept: bool,
}

/// Despliega la malla original (sin retopología) y hornea encima sus propias
/// texturas, o desde su geometría si no tenía UV (colores de vértice). La
/// escena y la malla pasan a la versión con UV nuevas: misma forma, vértices
/// partidos en las costuras; el rig la sigue. Se puede deshacer con
/// [`undo_unwrap_original`].
#[tauri::command]
pub async fn unwrap_original_mesh(
    config: UvUnwrapConfig,
    on_progress: Channel<Progress>,
    app: AppHandle,
) -> Result<UnwrapOriginalInfo, String> {
    if !(64..=8192).contains(&config.texture_size) {
        return Err(format!("Tamaño de textura fuera de rango: {}", config.texture_size));
    }
    let _ = on_progress.send(Progress {
        stage: "unwrap".to_string(),
        percent: 10,
        message: "Cortando islas, desplegando y horneando texturas...".to_string(),
    });
    in_background(app, move |state| unwrap_original_impl(state, &config, on_progress)).await
}

pub(crate) fn unwrap_original_impl(state: &AppState, config: &UvUnwrapConfig, on_progress: Channel<Progress>) -> Result<UnwrapOriginalInfo, String> {
    {
        let _guard = state.try_begin_processing().ok_or("Ya hay un proceso en curso")?;
        let scene = state.scene.lock().unwrap().clone().ok_or("No hay escena cargada")?;
        let mesh = state.mesh.lock().unwrap().clone().ok_or("No hay malla cargada")?;

        let positions: Vec<[f64; 3]> =
            mesh.vertices.iter().map(|v| [v.position.x(), v.position.y(), v.position.z()]).collect();
        let faces: Vec<[usize; 3]> = (0..mesh.num_faces()).map(|i| mesh.get_face_vertices(i)).collect();
        let parts = if config.wants_parts() {
            let lists: Vec<Vec<usize>> = faces.iter().map(|f| f.to_vec()).collect();
            Some(body_parts(state, WeightTarget::Original, &lists)?)
        } else {
            None
        };
        let surface = uv_core::scene_surface(&scene);
        let options = uv_core::BakeOptions {
            texture_size: config.texture_size,
            unwrap: config.unwrap_options(),
        };
        let progress = unwrap_progress(on_progress, faces.len());
        let skin =
            uv_core::unwrapped_skin_with_progress(&scene, surface.as_ref(), &positions, &faces, parts.as_ref(), &options, &progress);
        let (mut new_scene, _) = uv_core::skin_scene(&positions, &faces, Some(&skin), &scene);
        for m in &mut new_scene.meshes {
            m.name = "unwrapped".into();
        }
        for n in &mut new_scene.nodes {
            n.name = "unwrapped".into();
        }
        let new_mesh = scene_to_pinocchio_mesh(&new_scene)?;

        let uv = UvInfo { can_restore: false, ..uv_info(&skin, Some(&new_scene)) };
        let mesh_info = scene_mesh_info(&new_scene, "UNWRAPPED");
        *state.mesh.lock().unwrap() = Some(new_mesh);
        *state.scene.lock().unwrap() = Some(new_scene);
        let rig_kept = mesh_replaced(state, &mesh);
        // Las caras de la escena nueva siguen el orden de las del desplegado
        *state.original_parts.lock().unwrap() = skin.parts;
        *state.mesh_before_unwrap.lock().unwrap() = Some(mesh);
        *state.scene_before_unwrap.lock().unwrap() = Some(scene);
        // Deshacer una reparación anterior ya no aplica: descartaría el desplegado
        *state.mesh_before_repair.lock().unwrap() = None;
        *state.scene_before_repair.lock().unwrap() = None;
        *state.diagnostics.lock().unwrap() = None;
        Ok(UnwrapOriginalInfo { uv, mesh_info, rig_kept })
    }
}

/// Vuelve a la malla de antes de [`unwrap_original_mesh`]
#[tauri::command]
pub async fn undo_unwrap_original(app: AppHandle) -> Result<UndoRepairInfo, String> {
    in_background(app, undo_unwrap_original_impl).await
}

fn undo_unwrap_original_impl(state: &AppState) -> Result<UndoRepairInfo, String> {
    {
        let mesh = state.mesh_before_unwrap.lock().unwrap().take().ok_or("No hay desplegado que deshacer")?;
        let scene = state.scene_before_unwrap.lock().unwrap().take().ok_or("No hay escena de respaldo")?;
        let mesh_info = scene_mesh_info(&scene, "RESTORED");
        let unwrapped = state.mesh.lock().unwrap().replace(mesh);
        *state.scene.lock().unwrap() = Some(scene);
        let rig_kept = match unwrapped {
            Some(unwrapped) => mesh_replaced(state, &unwrapped),
            None => {
                state.geometry_changed();
                false
            }
        };
        Ok(UndoRepairInfo { mesh_info, rig_kept })
    }
}

/// Resumen de la geometría de una escena para el frontend
fn scene_mesh_info(scene: &Scene, format: &str) -> MeshInfo {
    let (num_vertices, num_faces, has_normals, has_uvs) = calculate_scene_stats(scene);
    MeshInfo {
        num_vertices,
        num_faces,
        num_meshes: scene.meshes.len(),
        has_normals,
        has_uvs,
        has_materials: !scene.materials.is_empty(),
        bounding_box: calculate_scene_bounds(scene),
        format: format.to_string(),
        rig: None,
        textures: Vec::new(),
        textures_skipped: Vec::new(),
    }
}

/// Tablero de ajedrez (PNG) para ver la distorsión de las UV
#[tauri::command]
pub async fn get_checker_texture(app: AppHandle) -> Result<Response, String> {
    let bytes = in_background(app, |_| Ok(uv_core::checker_texture(1024, 16).data)).await?;
    Ok(Response::new(bytes))
}

/// Materiales de la piel de la malla retopologizada (el índice es el de los
/// grupos de `get_quad_mesh_data`)
#[tauri::command]
pub fn get_skin_materials(state: State<'_, AppState>) -> Vec<crate::structure::MaterialInfo> {
    let skin = state.quad_skin.lock().unwrap();
    skin.as_ref().map_or_else(Vec::new, |s| s.materials.iter().map(crate::structure::material_info).collect())
}

/// Firma del contenido de cada textura de la piel (como `TextureInfo.hash`): el
/// visor vuelve a bajar y decodificar solo las que cambiaron
#[tauri::command]
pub fn get_skin_texture_hashes(state: State<'_, AppState>) -> Vec<u64> {
    let skin = state.quad_skin.lock().unwrap();
    skin.as_ref().map_or_else(Vec::new, |s| s.textures.iter().map(|t| crate::structure::content_hash(&t.data)).collect())
}

/// Imagen de una textura de la piel, tal cual (PNG, JPEG o WebP)
#[tauri::command]
pub async fn get_skin_texture(app: AppHandle, index: usize) -> Result<Response, String> {
    let bytes = in_background(app, move |state| {
        let skin = state.quad_skin.lock().unwrap();
        let skin = skin.as_ref().ok_or("La malla no tiene piel")?;
        skin.textures.get(index).map(|t| t.data.clone()).ok_or_else(|| format!("No existe la textura {index}"))
    })
    .await?;
    Ok(Response::new(bytes))
}

/// Posiciones y caras de la malla de quads en el formato de `uv-core`.
fn quad_arrays(quad: &quadriflow_core::QuadMesh) -> (Vec<[f64; 3]>, Vec<[usize; 4]>) {
    (quad.vertices.iter().map(|v| [v.x, v.y, v.z]).collect(), quad.faces.iter().map(|f| f.v).collect())
}

// ═══════════════════════════════════════════════════════════════════════════
// REPAIR TYPES
// ═══════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Deserialize)]
pub struct RepairAnalysisConfigInput {
    pub check_self_intersections: Option<bool>,
}

/// Diagnósticos de la librería más los veredictos derivados
#[derive(Debug, Clone, Serialize)]
pub struct MeshDiagnosticsInfo {
    #[serde(flatten)]
    pub diagnostics: pinocchio_repair::MeshDiagnostics,
    pub needs_repair: bool,
    pub is_healthy: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RepairConfigInput {
    pub merge_duplicates: Option<bool>,
    pub remove_degenerates: Option<bool>,
    pub fix_normals: Option<bool>,
    pub fix_non_manifold: Option<bool>,
    pub orient_outward: Option<bool>,
    pub remove_small_components: Option<bool>,
    pub fill_holes: Option<bool>,
    /// Máximo de aristas de un agujero a rellenar (0 = sin límite)
    pub max_hole_edges: Option<usize>,
    /// Refinar y suavizar los parches de relleno
    pub refine_fill: Option<bool>,
    /// Unir cuerpos solapados (cortar por las auto-intersecciones)
    pub resolve_intersections: Option<bool>,
    /// Contar los cruces al revisar el resultado (lo mismo que pide «Analizar»)
    #[serde(default)]
    pub check_self_intersections: Option<bool>,
}

impl RepairConfigInput {
    fn to_repair_config(&self) -> RepairConfig {
        let defaults = RepairConfig::default();
        let refine = self.refine_fill.unwrap_or(true);
        RepairConfig {
            merge_duplicates: self.merge_duplicates.unwrap_or(defaults.merge_duplicates),
            remove_degenerates: self.remove_degenerates.unwrap_or(defaults.remove_degenerates),
            remove_duplicate_faces: self.remove_degenerates.unwrap_or(defaults.remove_duplicate_faces),
            fix_normals: self.fix_normals.unwrap_or(defaults.fix_normals),
            fix_non_manifold: self.fix_non_manifold.unwrap_or(defaults.fix_non_manifold),
            orient_outward: self.orient_outward.unwrap_or(defaults.orient_outward),
            remove_small_components: self.remove_small_components.unwrap_or(false),
            fill_holes: self.fill_holes.unwrap_or(true),
            resolve_intersections: self.resolve_intersections.unwrap_or(false),
            hole_fill_config: HoleFillConfig {
                max_hole_edges: self.max_hole_edges.unwrap_or(0),
                refine,
                fair: refine,
            },
            ..defaults
        }
    }
}

/// Resumen de la librería, la nueva malla y su diagnóstico
#[derive(Debug, Clone, Serialize)]
pub struct RepairResultInfo {
    #[serde(flatten)]
    pub summary: pinocchio_repair::RepairSummary,
    pub new_mesh_info: MeshInfo,
    pub new_diagnostics: MeshDiagnosticsInfo,
    /// Había rig y pasó a la malla reparada (mismo esqueleto, pesos trasladados)
    pub rig_kept: bool,
    /// La malla cambió. Si no, quedó tal cual y no hay nada que deshacer
    pub changed: bool,
}

/// Malla restaurada al deshacer la reparación
#[derive(Debug, Clone, Serialize)]
pub struct UndoRepairInfo {
    #[serde(flatten)]
    pub mesh_info: MeshInfo,
    /// Había rig y pasó a la malla restaurada
    pub rig_kept: bool,
}

// ═══════════════════════════════════════════════════════════════════════════
// PRINT3D TYPES
// ═══════════════════════════════════════════════════════════════════════════

#[derive(Debug, Clone, Serialize)]
pub struct Print3dAnalysisInfo {
    pub volume: f64,
    pub surface_area: f64,
    pub center_of_mass: [f64; 3],
    pub dimensions: [f64; 3],
    pub is_closed: bool,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub estimated_weight: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScalePrintInput {
    pub mode: String,
    pub factor: Option<f64>,
    /// Con el modo `axes`: factor por eje como se muestran (X, Y, Z con Z arriba)
    #[serde(default)]
    pub factors: Option<[f64; 3]>,
    pub target_size: Option<[f64; 3]>,
    pub target_volume: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubdivideConfigInput {
    pub build_volume: [f64; 3],
    pub strategy: Option<String>,
    pub margin: Option<f64>,
    /// Con la estrategia `manual`: los planos elegidos (eje de la vista Z arriba, mm desde el borde del modelo)
    #[serde(default)]
    pub planes: Vec<CutPlaneInput>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CutPlaneInput {
    /// 0 = X, 1 = Y, 2 = Z (ejes como se muestran, Z arriba)
    pub axis: usize,
    /// Distancia desde el borde mínimo del modelo (mm)
    pub position: f64,
    #[serde(default)]
    pub tilt_deg: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubdivideResultInfo {
    pub piece_count: usize,
    pub pieces: Vec<PieceInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PieceInfo {
    pub index: usize,
    pub label: String,
    pub vertex_count: usize,
    pub face_count: usize,
    pub dimensions: [f64; 3],
}

// ═══════════════════════════════════════════════════════════════════════════
// REPAIR COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Analiza la malla buscando problemas
#[tauri::command]
pub async fn analyze_mesh(app: AppHandle, config: RepairAnalysisConfigInput) -> Result<MeshDiagnosticsInfo, String> {
    in_background(app, move |state| analyze_mesh_impl(state, &config)).await
}

pub(crate) fn analyze_mesh_impl(state: &AppState, config: &RepairAnalysisConfigInput) -> Result<MeshDiagnosticsInfo, String> {
    let mesh = state.mesh.lock().unwrap().clone().ok_or("No hay malla cargada")?;
    let scene = state.scene.lock().unwrap().clone().ok_or("No hay escena cargada")?;
    let analysis_config = RepairAnalysisConfig {
        check_self_intersections: config.check_self_intersections.unwrap_or(false),
        ..RepairAnalysisConfig::default()
    };
    let diagnostics = analyze_scene_mesh(&mesh, &scene, &analysis_config);
    let info = diagnostics_to_info(&diagnostics);
    *state.diagnostics.lock().unwrap() = Some(diagnostics);
    Ok(info)
}

/// Repara la malla con la configuración dada
///
/// Corre en un hilo de trabajo. Guarda la malla y la escena previas para
/// poder deshacer.
#[tauri::command]
pub async fn repair_mesh(app: AppHandle, config: RepairConfigInput, on_progress: Channel<Progress>) -> Result<RepairResultInfo, String> {
    in_background(app, move |state| repair_mesh_impl(state, &config, &on_progress)).await
}

pub(crate) fn repair_mesh_impl(state: &AppState, config: &RepairConfigInput, on_progress: &Channel<Progress>) -> Result<RepairResultInfo, String> {
    let _guard = state
        .try_begin_processing()
        .ok_or("Ya hay un proceso en curso")?;

    let original_mesh = state.mesh.lock().unwrap().clone().ok_or("No hay malla cargada")?;
    let original_scene = state.scene.lock().unwrap().clone().ok_or("No hay escena cargada")?;
    let repair_config = config.to_repair_config();

    let mut mesh = original_mesh.clone();
    let mut last = u32::MAX;
    let summary = pinocchio_repair::repair_all_with_progress(&mut mesh, &repair_config, |fraction, stage| {
        // Solo enviar cuando cambia el porcentaje: el canal no es gratis
        let percent = (fraction * 90.0) as u32;
        if percent != last {
            last = percent;
            report(on_progress, "repair", percent, format!("{stage}..."));
        }
    })
    .map_err(|e| format!("Error en reparación: {e}"))?;
    report(on_progress, "analyze", 92, "Analizando resultado...");
    // El resultado se revisa igual que con «Analizar»: si contara cruces que el
    // análisis no cuenta, «Reparar» diría «requiere reparación» y «Analizar»
    // «sana», y volver a reparar no arreglaría nada (sin unir cuerpos)
    let analysis = RepairAnalysisConfig {
        check_self_intersections: config.check_self_intersections.unwrap_or(false) || repair_config.resolve_intersections,
        ..RepairAnalysisConfig::default()
    };
    // Solo para decidir el reintento: si quedó cerrada y cuántas piezas tiene
    let shape = pinocchio_repair::analyze(&mesh, &RepairAnalysisConfig::default());
    let mut summary = summary;
    // Una sola pieza que no quedó cerrada: casi siempre son cruces de la malla
    // consigo misma (un escaneo con zonas finas). Se reintenta desde la original
    // uniéndolos; con varias piezas no, porque borraría las internas puestas a
    // propósito (ojos dentro de una cabeza). Se queda con el que salga cerrado.
    if !shape.is_closed && shape.connected_components == 1 && !repair_config.resolve_intersections {
        report(on_progress, "repair", 70, "No quedó cerrada: uniendo los cruces...");
        let mut retry = original_mesh.clone();
        let config = pinocchio_repair::RepairConfig { resolve_intersections: true, ..repair_config.clone() };
        if let Ok(s2) = pinocchio_repair::repair_all(&mut retry, &config) {
            if pinocchio_repair::analyze(&retry, &RepairAnalysisConfig::default()).is_closed {
                mesh = retry;
                summary = s2;
            }
        }
    }

    // Nada que cambiar con estas opciones: la malla queda tal cual, sin copia
    // para deshacer (el frontend no deja un paso «Reparar» vacío en el historial)
    let changed = summary.any_repairs()
        || mesh.num_vertices() != original_mesh.num_vertices()
        || mesh.num_faces() != original_mesh.num_faces();
    if !changed {
        let diagnostics = analyze_scene_mesh(&original_mesh, &original_scene, &analysis);
        let (num_vertices, num_faces, has_normals, has_uvs) = calculate_scene_stats(&original_scene);
        let new_mesh_info = MeshInfo {
            num_vertices,
            num_faces,
            num_meshes: original_scene.meshes.len(),
            has_normals,
            has_uvs,
            has_materials: !original_scene.materials.is_empty(),
            bounding_box: calculate_scene_bounds(&original_scene),
            format: "REPAIRED".to_string(),
            rig: None,
            textures: Vec::new(),
            textures_skipped: Vec::new(),
        };
        let new_diagnostics = diagnostics_to_info(&diagnostics);
        *state.diagnostics.lock().unwrap() = Some(diagnostics);
        return Ok(RepairResultInfo { summary, new_mesh_info, new_diagnostics, rig_kept: false, changed: false });
    }

    // Reconstruir Scene desde la malla reparada (la topología cambió), con la
    // piel del original. La malla queda en el orden de vértices de la escena
    report(on_progress, "skin", 96, "Trasladando la piel...");
    let (new_scene, mesh) = repaired_scene(&mesh, &original_scene);
    let (num_vertices, num_faces, has_normals, has_uvs) = calculate_scene_stats(&new_scene);
    let new_mesh_info = MeshInfo {
        num_vertices,
        num_faces,
        num_meshes: new_scene.meshes.len(),
        has_normals,
        has_uvs,
        has_materials: !new_scene.materials.is_empty(),
        bounding_box: calculate_scene_bounds(&new_scene),
        format: "REPAIRED".to_string(),
        rig: None,
        textures: Vec::new(),
        textures_skipped: Vec::new(),
    };

    report(on_progress, "rig", 98, "Trasladando los pesos...");
    *state.mesh.lock().unwrap() = Some(mesh);
    *state.scene.lock().unwrap() = Some(new_scene);
    // La topología cambió: la retopología se descarta y el rig pasa a la malla reparada
    let rig_kept = mesh_replaced(state, &original_mesh);
    *state.mesh_before_repair.lock().unwrap() = Some(original_mesh);
    *state.scene_before_repair.lock().unwrap() = Some(original_scene);
    // Deshacer un desplegado anterior ya no aplica: descartaría la reparación
    *state.mesh_before_unwrap.lock().unwrap() = None;
    *state.scene_before_unwrap.lock().unwrap() = None;

    // Lo que diría «Analizar» sobre la malla que quedó (con sus costuras de piel)
    let diagnostics = {
        let mesh = state.mesh.lock().unwrap();
        let scene = state.scene.lock().unwrap();
        analyze_scene_mesh(mesh.as_ref().expect("recién guardada"), scene.as_ref().expect("recién guardada"), &analysis)
    };
    let new_diagnostics = diagnostics_to_info(&diagnostics);
    *state.diagnostics.lock().unwrap() = Some(diagnostics);

    Ok(RepairResultInfo { summary, new_mesh_info, new_diagnostics, rig_kept, changed: true })
}

/// Deshace la reparación restaurando backups
#[tauri::command]
pub async fn undo_repair(app: AppHandle) -> Result<UndoRepairInfo, String> {
    in_background(app, undo_repair_impl).await
}

fn undo_repair_impl(state: &AppState) -> Result<UndoRepairInfo, String> {
    let backup_mesh = {
        let mut backup = state.mesh_before_repair.lock().unwrap();
        backup.take().ok_or("No hay reparación que deshacer")?
    };
    let backup_scene = {
        let mut backup = state.scene_before_repair.lock().unwrap();
        backup.take().ok_or("No hay escena de backup")?
    };

    let (num_vertices, num_faces, has_normals, has_uvs) = calculate_scene_stats(&backup_scene);
    let bbox = calculate_scene_bounds(&backup_scene);
    let info = MeshInfo {
        num_vertices,
        num_faces,
        num_meshes: backup_scene.meshes.len(),
        has_normals,
        has_uvs,
        has_materials: !backup_scene.materials.is_empty(),
        bounding_box: bbox,
        format: "RESTORED".to_string(),
        rig: None,
        textures: Vec::new(),
        textures_skipped: Vec::new(),
    };

    let repaired = state.mesh.lock().unwrap().replace(backup_mesh);
    *state.scene.lock().unwrap() = Some(backup_scene);
    *state.diagnostics.lock().unwrap() = None;
    let rig_kept = match repaired {
        Some(repaired) => mesh_replaced(state, &repaired),
        None => {
            state.geometry_changed();
            false
        }
    };

    Ok(UndoRepairInfo { mesh_info: info, rig_kept })
}

/// La malla original se reemplazó por otra de la misma forma pero distinta
/// topología (reparar o deshacerlo; `state.mesh` ya es la nueva): la
/// retopología se descarta y el rig pasa a la malla nueva desde la malla donde
/// se calculó (`previous` o los quads). Devuelve si el rig se conservó.
pub(crate) fn mesh_replaced(state: &AppState, previous: &Mesh) -> bool {
    use std::sync::atomic::Ordering;
    let rig = state.result.lock().unwrap().take();
    let source = if state.rig_on_quad.load(Ordering::SeqCst) {
        state.quad_mesh.lock().unwrap().as_ref().map(quad_as_mesh)
    } else {
        Some(previous.clone())
    };
    state.geometry_changed();
    state.rig_on_quad.store(false, Ordering::SeqCst);
    let target = state.mesh.lock().unwrap().clone();
    let rig = match (rig, source, target) {
        (Some(mut rig), Some(source), Some(target)) => move_rig(&mut rig, &source, &target).then_some(rig),
        _ => None,
    };
    let kept = rig.is_some();
    *state.result.lock().unwrap() = rig;
    kept
}

/// Obtiene los diagnósticos guardados
#[tauri::command]
pub fn get_repair_diagnostics(state: State<'_, AppState>) -> Result<MeshDiagnosticsInfo, String> {
    let diag_lock = state.diagnostics.lock().unwrap();
    let diagnostics = diag_lock.as_ref().ok_or("No hay diagnósticos disponibles")?;
    Ok(diagnostics_to_info(diagnostics))
}

// ═══════════════════════════════════════════════════════════════════════════
// PRINT3D COMMANDS
// ═══════════════════════════════════════════════════════════════════════════

/// Analiza la malla para impresión 3D
#[tauri::command]
pub async fn analyze_print3d(app: AppHandle) -> Result<Print3dAnalysisInfo, String> {
    in_background(app, analyze_print3d_impl).await
}

pub(crate) fn analyze_print3d_impl(state: &AppState) -> Result<Print3dAnalysisInfo, String> {
    let mesh_lock = state.mesh.lock().unwrap();
    let mesh = mesh_lock.as_ref().ok_or("No hay malla cargada")?;

    let analysis = pinocchio_print3d::analyze(mesh)
        .map_err(|e| format!("Error en análisis: {:?}", e))?;

    Ok(analysis_to_info(&analysis, mm_per_unit(state)))
}

/// Escala la malla para impresión
#[tauri::command]
pub async fn scale_mesh_for_print(app: AppHandle, params: ScalePrintInput) -> Result<Print3dAnalysisInfo, String> {
    in_background(app, move |state| scale_mesh_for_print_impl(params, state)).await
}

pub(crate) fn scale_mesh_for_print_impl(params: ScalePrintInput, state: &AppState) -> Result<Print3dAnalysisInfo, String> {
    // Guardar backup (malla y escena) para poder deshacer
    {
        let mesh_lock = state.mesh.lock().unwrap();
        let mesh = mesh_lock.as_ref().ok_or("No hay malla cargada")?.clone();
        *state.mesh_before_print_scale.lock().unwrap() = Some(mesh);
        *state.scene_before_print_scale.lock().unwrap() = state.scene.lock().unwrap().clone();
    }

    let mut mesh = {
        let mesh_lock = state.mesh.lock().unwrap();
        mesh_lock.as_ref().unwrap().clone()
    };
    let before = mesh.bounding_box();

    match params.mode.as_str() {
        "uniform" => {
            let factor = params.factor.ok_or("Falta factor de escala")?;
            if !(factor.is_finite() && factor > 0.0) {
                return Err(format!("Factor de escala inválido: {factor}"));
            }
            pinocchio_print3d::scale(&mut mesh, factor);
        }
        "axes" => {
            // Estirar cada eje por su lado (sin candado de proporción): X, Y, Z de la vista; la malla es Y arriba
            let [fx, fy, fz] = params.factors.ok_or("Faltan los factores de escala")?;
            if ![fx, fy, fz].iter().all(|f| f.is_finite() && *f > 0.001 && *f < 1000.0) {
                return Err(format!("Factores de escala inválidos: {fx}, {fy}, {fz}"));
            }
            pinocchio_print3d::scale_non_uniform(&mut mesh, [fx, fz, fy]);
        }
        "fit" => {
            // La UI da ancho, fondo y alto (Z arriba); la malla es Y arriba
            let [w, d, h] = params.target_size.ok_or("Falta tamaño objetivo")?;
            let k = mm_per_unit(state);
            let target = [w, h, d].map(|v| v / k);
            pinocchio_print3d::scale_to_fit(&mut mesh, target).map_err(|e| format!("No se pudo escalar: {e}"))?;
        }
        "volume" => {
            let k = mm_per_unit(state);
            let target_vol = params.target_volume.ok_or("Falta volumen objetivo")? / (k * k * k);
            let current_vol = pinocchio_print3d::compute_volume(&mesh);
            pinocchio_print3d::scale_to_volume(&mut mesh, current_vol, target_vol)
                .map_err(|e| format!("No se pudo escalar por volumen: {e}"))?;
        }
        _ => return Err(format!("Modo de escala no soportado: {}", params.mode)),
    }

    // Factor realmente aplicado (scale_to_fit solo reduce), respecto del centro
    // del bounding box como hace pinocchio_print3d::scale
    let before_len = before.longest_axis_length();
    let factor = if before_len > 0.0 { mesh.bounding_box().longest_axis_length() / before_len } else { 1.0 };

    let new_scene = {
        let scene_lock = state.scene.lock().unwrap();
        let scene = scene_lock.as_ref().ok_or("No hay escena cargada")?;
        if scene.skeletons.is_empty() && params.mode == "axes" {
            let [fx, fy, fz] = params.factors.unwrap_or([1.0; 3]);
            scale_scene_axes(scene, [fx, fz, fy], before.center())
        } else if scene.skeletons.is_empty() {
            scale_scene_about(scene, factor, before.center())
        } else {
            // Los joints no cuelgan de scene.nodes: se exporta geometría estática
            mesh_to_scene(&mesh, "print", Some(scene))
        }
    };
    {
        let mut mesh_lock = state.mesh.lock().unwrap();
        *mesh_lock = Some(mesh.clone());
    }
    {
        let mut scene_lock = state.scene.lock().unwrap();
        *scene_lock = Some(new_scene);
    }
    // Las posiciones cambiaron: el rig y la retopología ya no corresponden
    state.geometry_changed();

    // Re-analizar
    let analysis = pinocchio_print3d::analyze(&mesh)
        .map_err(|e| format!("Error en análisis: {:?}", e))?;
    Ok(analysis_to_info(&analysis, mm_per_unit(state)))
}

/// Deshace el último escalado para impresión
#[tauri::command]
pub async fn undo_print_scale(app: AppHandle) -> Result<Print3dAnalysisInfo, String> {
    in_background(app, undo_print_scale_impl).await
}

pub(crate) fn undo_print_scale_impl(state: &AppState) -> Result<Print3dAnalysisInfo, String> {
    let mesh = state
        .mesh_before_print_scale
        .lock()
        .unwrap()
        .take()
        .ok_or("No hay escalado que deshacer")?;
    let scene = state
        .scene_before_print_scale
        .lock()
        .unwrap()
        .take()
        .ok_or("No hay escena de backup")?;

    let analysis = pinocchio_print3d::analyze(&mesh).map_err(|e| format!("Error en análisis: {:?}", e))?;
    *state.mesh.lock().unwrap() = Some(mesh);
    *state.scene.lock().unwrap() = Some(scene);
    state.geometry_changed();
    *state.print3d_pieces.lock().unwrap() = None;
    *state.print3d_pieces_plain.lock().unwrap() = None;

    Ok(analysis_to_info(&analysis, mm_per_unit(state)))
}

/// Medidas de la malla (Y arriba) en el orden de la impresión: ancho, fondo, alto
fn print_size([x, y, z]: [f64; 3]) -> [f64; 3] {
    [x, z, y]
}

/// La malla girada 90° en X: de Y arriba a Z arriba (`to_z_up`) o al revés.
/// Es un giro, no un espejo: las caras siguen hacia afuera
pub(crate) fn mesh_reoriented(mesh: &Mesh, to_z_up: bool) -> Mesh {
    let turn = |v: &Vector3| {
        let (x, y, z) = (v.x(), v.y(), v.z());
        if to_z_up { Vector3::new(x, -z, y) } else { Vector3::new(x, z, -y) }
    };
    let mut out = mesh.clone();
    for v in &mut out.vertices {
        v.position = turn(&v.position);
        v.normal = turn(&v.normal);
    }
    out
}

/// Milímetros por unidad de la escena (la UI de impresión trabaja en mm)
pub(crate) fn mm_per_unit(state: &AppState) -> f64 {
    state
        .scene
        .lock()
        .unwrap()
        .as_ref()
        .map_or(1.0, |s| s.meters_per_unit * 1000.0)
}

/// Análisis de impresión convertido a milímetros (`k` = mm por unidad)
fn analysis_to_info(analysis: &pinocchio_print3d::MeshAnalysis, k: f64) -> Print3dAnalysisInfo {
    Print3dAnalysisInfo {
        volume: analysis.volume * k * k * k,
        surface_area: analysis.surface_area * k * k,
        center_of_mass: analysis.center_of_mass.map(|c| c * k),
        dimensions: print_size(analysis.bounding_box.dimensions()).map(|d| d * k),
        is_closed: analysis.is_closed,
        vertex_count: analysis.vertex_count,
        triangle_count: analysis.triangle_count,
        estimated_weight: analysis.estimated_weight.map(|w| w * k * k * k),
    }
}

/// Subdivide la malla en piezas para impresión
#[tauri::command]
pub async fn subdivide_mesh(app: AppHandle, config: SubdivideConfigInput) -> Result<SubdivideResultInfo, String> {
    in_background(app, move |state| subdivide_mesh_impl(config, state)).await
}

pub(crate) fn subdivide_mesh_impl(config: SubdivideConfigInput, state: &AppState) -> Result<SubdivideResultInfo, String> {
    let mesh_lock = state.mesh.lock().unwrap();
    let mesh = mesh_lock.as_ref().ok_or("No hay malla cargada")?;

    let strategy = match config.strategy.as_deref() {
        Some("optimal") => SubdivideStrategy::Optimal,
        Some("zlayers") => SubdivideStrategy::ZLayers,
        Some("manual") => SubdivideStrategy::Manual,
        _ => SubdivideStrategy::Grid,
    };

    // La UI trabaja en milímetros
    let k = mm_per_unit(state);
    let subdivide_config = SubdivideConfig {
        build_volume: config.build_volume.map(|v| v / k),
        max_dimension: None,
        strategy,
        margin: config.margin.unwrap_or(2.0) / k,
        manual: config.planes.iter().map(|p| pinocchio_print3d::CutPlane { axis: p.axis, position: p.position / k, tilt_deg: p.tilt_deg }).collect(),
    };

    // El volumen de impresión y las capas son con Z arriba (la plataforma)
    let mut pieces = pinocchio_print3d::subdivide(&mesh_reoriented(mesh, true), &subdivide_config)
        .map_err(|e| format!("Error subdividiendo: {:?}", e))?;

    // Calcular vecinos
    pinocchio_print3d::find_neighbors(&mut pieces, 1.0 / k);

    let piece_infos: Vec<PieceInfo> = pieces.iter().enumerate().map(|(i, p)| {
        let bbox = pinocchio_print3d::compute_bounding_box(&p.mesh);
        PieceInfo {
            index: i,
            label: p.label.clone(),
            vertex_count: p.mesh.num_vertices(),
            face_count: p.mesh.num_faces(),
            dimensions: bbox.dimensions().map(|d| d * k),
        }
    }).collect();

    let piece_count = pieces.len();
    // De vuelta a Y arriba, como el resto de la escena (al exportar vuelven a Z)
    for piece in &mut pieces {
        piece.mesh = mesh_reoriented(&piece.mesh, false);
    }

    // Copia sin uniones: las uniones se rehacen desde aquí al cambiar sus parámetros
    *state.print3d_pieces_plain.lock().unwrap() = Some(pieces.clone());
    let mut pieces_lock = state.print3d_pieces.lock().unwrap();
    *pieces_lock = Some(pieces);

    Ok(SubdivideResultInfo {
        piece_count,
        pieces: piece_infos,
    })
}

/// Exporta una pieza individual como STL
#[tauri::command]
pub async fn export_print3d_piece(app: AppHandle, piece_index: usize, path: String) -> Result<ExportResult, String> {
    in_background(app, move |state| export_print3d_piece_impl(piece_index, path, state)).await
}

pub(crate) fn export_print3d_piece_impl(piece_index: usize, path: String, state: &AppState) -> Result<ExportResult, String> {
    let pieces_lock = state.print3d_pieces.lock().unwrap();
    let pieces = pieces_lock.as_ref().ok_or("No hay piezas subdivididas")?;

    if piece_index >= pieces.len() {
        return Err(format!("Índice de pieza fuera de rango: {} (hay {})", piece_index, pieces.len()));
    }

    let piece = &pieces[piece_index];
    let scene = {
        let base = state.scene.lock().unwrap();
        mesh_to_scene(&piece.mesh, &format!("pieza_{}", piece.label), base.as_ref())
    };

    let path_ref = Path::new(&path);
    converter_stl::export_stl(&scene, path_ref)
        .map_err(|e| format!("Error exportando STL: {:?}", e))?;

    Ok(ExportResult {
        success: true,
        path: path.clone(),
        message: format!("Pieza '{}' exportada como STL", piece.label),
        total_bytes: total_size(std::slice::from_ref(&path)),
        files_created: vec![path],
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// HELPER FUNCTIONS
// ═══════════════════════════════════════════════════════════════════════════

fn get_skeleton_data_for_type(skeleton_type: &SkeletonType) -> SkeletonData {
    match skeleton_type {
        SkeletonType::Human => skeleton_to_data(&HumanSkeleton::new()),
        SkeletonType::Quad => skeleton_to_data(&QuadSkeleton::new()),
        SkeletonType::Horse => skeleton_to_data(&HorseSkeleton::new()),
        SkeletonType::Centaur => skeleton_to_data(&CentaurSkeleton::new()),
        SkeletonType::Bird => skeleton_to_data(&BirdSkeleton::new()),
        SkeletonType::Spider => skeleton_to_data(&SpiderSkeleton::new()),
        SkeletonType::Serpent => skeleton_to_data(&SerpentSkeleton::default()),
        SkeletonType::Mech => skeleton_to_data(&MechSkeleton::new()),
        SkeletonType::Custom(skel) | SkeletonType::Template(skel) => skeleton_to_data(skel),
    }
}

fn skeleton_to_data<S: Skeleton>(skeleton: &S) -> SkeletonData {
    let bones: Vec<BoneData> = skeleton
        .bones()
        .iter()
        .map(|b| BoneData {
            name: b.name.clone(),
            position: [b.position.x(), b.position.y(), b.position.z()],
            parent: b.parent,
            is_leaf: b.is_leaf,
        })
        .collect();

    let edges = skeleton.get_graph_edges();
    let edges: Vec<[usize; 2]> = edges.into_iter().map(|(a, b)| [a, b]).collect();

    SkeletonData { bones, edges, pivot: None }
}

fn get_bone_names(skeleton_type: &SkeletonType) -> Vec<String> {
    match skeleton_type {
        SkeletonType::Human => HumanSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Quad => QuadSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Horse => HorseSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Centaur => CentaurSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Bird => BirdSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Spider => SpiderSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Serpent => SerpentSkeleton::default().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Mech => MechSkeleton::new().bones().iter().map(|b| b.name.clone()).collect(),
        SkeletonType::Custom(skel) | SkeletonType::Template(skel) => skel.bones().iter().map(|b| b.name.clone()).collect(),
    }
}

pub(crate) fn calculate_scene_stats(scene: &Scene) -> (usize, usize, bool, bool) {
    let prims = scene.world_primitives();
    let vertices = prims.iter().map(|p| p.positions.len()).sum();
    let faces = prims.iter().map(|p| p.triangles.len()).sum();
    let has_normals = prims.iter().any(|p| p.normals.is_some());
    let has_uvs = prims.iter().any(|p| p.uvs.is_some());
    (vertices, faces, has_normals, has_uvs)
}

pub(crate) fn calculate_scene_bounds(scene: &Scene) -> BoundingBox {
    match scene.compute_bounding_box() {
        Some((min, max)) => BoundingBox { min, max },
        None => BoundingBox { min: [0.0; 3], max: [1.0; 3] },
    }
}

pub(crate) fn scene_to_pinocchio_mesh(scene: &Scene) -> Result<Mesh, String> {
    pinocchio_mesh::scene_to_mesh(scene).ok_or_else(|| "Escena vacía o sin geometría".to_string())
}

/// Analiza la malla sin contar como duplicados los vértices que la escena
/// parte a propósito: misma posición con UV, normal o material distintos
/// (costuras de la piel, aristas duras y bordes entre materiales de glTF/OBJ). Reparar los soldaría y al rearmar la
/// escena con su piel volverían a partirse.
fn analyze_scene_mesh(
    mesh: &Mesh,
    scene: &Scene,
    config: &RepairAnalysisConfig,
) -> pinocchio_repair::MeshDiagnostics {
    let mut diagnostics = pinocchio_repair::analyze(mesh, config);
    diagnostics.duplicate_vertices = diagnostics.duplicate_vertices.saturating_sub(split_vertices(scene));
    diagnostics
}

/// Vértices de más por costuras de UV, normales o materiales
fn split_vertices(scene: &Scene) -> usize {
    use std::collections::HashSet;
    let mut positions = HashSet::new();
    let mut corners = HashSet::new();
    for (prim, p) in scene.world_primitives().iter().enumerate() {
        for &v in p.triangles.iter().flatten() {
            let v = v as usize;
            let Some(position) = p.positions.get(v) else { continue };
            let position = position.map(f32::to_bits);
            let uv = p.uvs.as_ref().and_then(|u| u.get(v)).map_or([0; 2], |u| u.map(f32::to_bits));
            let normal = p.normals.as_ref().and_then(|n| n.get(v)).map_or([0; 3], |n| n.map(f32::to_bits));
            positions.insert(position);
            corners.insert((position, prim, uv, normal));
        }
    }
    corners.len() - positions.len()
}

pub(crate) fn diagnostics_to_info(d: &pinocchio_repair::MeshDiagnostics) -> MeshDiagnosticsInfo {
    MeshDiagnosticsInfo { diagnostics: d.clone(), needs_repair: d.needs_repair(), is_healthy: d.is_healthy() }
}

/// Escena de la malla reparada con la piel del modelo original: UV,
/// materiales y texturas llevados cara a cara. Las caras que la reparación no
/// tocó recuperan su UV exacta; los parches de agujeros la toman del entorno.
///
/// Devuelve también la malla de pinocchio armada desde esa escena: las
/// costuras UV quedan sin soldar, como al importar, y el visor y el rig
/// comparten el orden de vértices.
fn repaired_scene(mesh: &Mesh, original: &Scene) -> (Scene, Mesh) {
    let has_uvs = original.world_primitives().iter().any(|p| p.uvs.is_some());
    let surface = if has_uvs {
        uv_core::scene_surface(original)
    } else if !original.materials.is_empty() {
        uv_core::material_surface(original)
    } else {
        None
    };
    let Some(surface) = surface else {
        return (mesh_to_scene(mesh, "repaired", Some(original)), mesh.clone());
    };

    let positions: Vec<[f64; 3]> =
        mesh.vertices.iter().map(|v| [v.position.x(), v.position.y(), v.position.z()]).collect();
    let faces: Vec<[usize; 3]> = (0..mesh.num_faces()).map(|i| mesh.get_face_vertices(i)).collect();
    let skin = uv_core::transferred_skin(original, &surface, &positions, &faces);
    let (mut scene, _) = uv_core::skin_scene(&positions, &faces, Some(&skin), original);
    for m in &mut scene.meshes {
        m.name = "repaired".into();
        if !has_uvs {
            // Solo se trasladaron materiales: sin UV inventadas
            for p in &mut m.primitives {
                p.attributes.retain(|a| !matches!(a, VertexAttribute::TexCoords(..) | VertexAttribute::Tangents(_)));
            }
        }
    }
    for n in &mut scene.nodes {
        n.name = "repaired".into();
    }
    match scene_to_pinocchio_mesh(&scene) {
        Ok(rebuilt) => (scene, rebuilt),
        Err(_) => (mesh_to_scene(mesh, "repaired", Some(original)), mesh.clone()),
    }
}

/// Reconstruye una Scene (converter-scene) a partir de una Mesh de pinocchio.
///
/// La malla de pinocchio está en espacio mundo, así que la escena tiene un solo
/// nodo raíz con identidad. Conserva las unidades y el eje "arriba" de `base`.
/// Se pierden materiales, UVs y skins: la topología pudo cambiar.
pub(crate) fn mesh_to_scene(mesh: &Mesh, name: &str, base: Option<&Scene>) -> Scene {
    use converter_scene::{Mesh as SceneMesh, Node, Primitive, Transform};

    let positions: Vec<[f32; 3]> = mesh
        .vertices
        .iter()
        .map(|v| [v.position.x() as f32, v.position.y() as f32, v.position.z() as f32])
        .collect();

    let triangles: Vec<[u32; 3]> = (0..mesh.num_faces())
        .map(|i| mesh.get_face_vertices(i).map(|v| v as u32))
        .collect();
    let normals = compute_vertex_normals(&positions, &triangles);

    let mut attributes = vec![VertexAttribute::Positions(positions.clone()), VertexAttribute::Normals(normals)];
    // Los colores de vértice del modelo de antes se traspasan por cercanía (pintura de un escaneo, zonas de color)
    if let Some(colors) = base.and_then(|b| nearest_vertex_colors(b, &positions)) {
        attributes.push(VertexAttribute::Colors(colors));
    }
    let primitive = Primitive { attributes, indices: Some(IndexData::U32(triangles.into_iter().flatten().collect())), material: None };

    let mut scene = Scene {
        meshes: vec![SceneMesh { name: name.to_string(), primitives: vec![primitive] }],
        nodes: vec![Node {
            name: name.to_string(),
            transform: Transform::identity(),
            mesh: Some(0),
            skin: None,
            children: Vec::new(),
        }],
        root_nodes: vec![0],
        ..Scene::default()
    };
    if let Some(base) = base {
        scene.meters_per_unit = base.meters_per_unit;
        scene.y_up = base.y_up;
    }
    scene
}

/// Color de vértice de `base` más cercano a cada punto (`None` si `base` no tiene colores de vértice).
/// Sirve para no perder la pintura cuando una operación rehace la malla
pub(crate) fn nearest_vertex_colors(base: &Scene, points: &[[f32; 3]]) -> Option<Vec<[f32; 4]>> {
    let mut src: Vec<([f32; 3], [f32; 4])> = Vec::new();
    for prim in base.world_primitives() {
        if let Some(colors) = &prim.colors {
            src.extend(prim.positions.iter().copied().zip(colors.iter().copied()));
        }
    }
    if src.is_empty() || points.is_empty() {
        return None;
    }
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for (p, _) in &src {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    // Rejilla con unos pocos vértices por celda
    let diag = (0..3).map(|a| (hi[a] - lo[a]).powi(2)).sum::<f32>().sqrt().max(1e-9);
    let cell = (diag / (src.len() as f32).cbrt().max(1.0)).max(diag * 1e-4);
    let key = |p: &[f32; 3]| -> [i32; 3] { std::array::from_fn(|a| ((p[a] - lo[a]) / cell).floor() as i32) };
    let mut grid: std::collections::HashMap<[i32; 3], Vec<u32>> = std::collections::HashMap::new();
    for (i, (p, _)) in src.iter().enumerate() {
        grid.entry(key(p)).or_default().push(i as u32);
    }
    let out = points
        .iter()
        .map(|p| {
            let k = key(p);
            let mut best: Option<(f32, u32)> = None;
            for ring in 1..=6i32 {
                for dx in -ring..=ring {
                    for dy in -ring..=ring {
                        for dz in -ring..=ring {
                            // solo la capa nueva de celdas
                            if dx.abs().max(dy.abs()).max(dz.abs()) != ring && ring > 1 {
                                continue;
                            }
                            for &i in grid.get(&[k[0] + dx, k[1] + dy, k[2] + dz]).into_iter().flatten() {
                                let q = src[i as usize].0;
                                let d = (0..3).map(|a| (q[a] - p[a]).powi(2)).sum::<f32>();
                                if best.is_none_or(|(b, _)| d < b) {
                                    best = Some((d, i));
                                }
                            }
                        }
                    }
                }
                // lo hallado ya no puede mejorar en capas más lejanas
                if best.is_some_and(|(d, _)| d.sqrt() <= (ring as f32 - 1.0).max(0.0) * cell || ring >= 2) {
                    break;
                }
            }
            best.map_or([1.0, 1.0, 1.0, 1.0], |(_, i)| src[i as usize].1)
        })
        .collect();
    Some(out)
}

/// Escala la escena uniformemente respecto de `center` (espacio mundo)
/// envolviendo sus raíces en un nodo nuevo. Conserva materiales, UVs y texturas.
fn scale_scene_about(scene: &Scene, factor: f64, center: Vector3) -> Scene {
    use converter_scene::glam::{Mat4, Vec3};

    let c = Vec3::new(center.x() as f32, center.y() as f32, center.z() as f32);
    let matrix = Mat4::from_translation(c) * Mat4::from_scale(Vec3::splat(factor as f32)) * Mat4::from_translation(-c);
    wrap_scene(scene, matrix, "print_scale")
}

/// Escala la escena por eje (en los ejes de la escena) respecto de `center`, conservando materiales, UVs y texturas
fn scale_scene_axes(scene: &Scene, factors: [f64; 3], center: Vector3) -> Scene {
    use converter_scene::glam::{Mat4, Vec3};

    let c = Vec3::new(center.x() as f32, center.y() as f32, center.z() as f32);
    let matrix = Mat4::from_translation(c) * Mat4::from_scale(Vec3::new(factors[0] as f32, factors[1] as f32, factors[2] as f32)) * Mat4::from_translation(-c);
    wrap_scene(scene, matrix, "print_scale")
}

/// Aplica `matrix` en espacio mundo a toda la escena colgando sus raíces de
/// un nodo nuevo `name`; si la raíz ya es ese nodo, se compone con él.
pub(crate) fn wrap_scene(scene: &Scene, matrix: converter_scene::glam::Mat4, name: &str) -> Scene {
    use converter_scene::{Node, Transform};

    let mut scene = scene.clone();
    if let [root] = scene.root_nodes[..] {
        let node = &mut scene.nodes[root];
        if node.name == name && node.mesh.is_none() {
            node.transform = Transform::Matrix(matrix * node.transform.to_matrix());
            return scene;
        }
    }

    // Escena sin nodos: un nodo por malla para poder colgarlos del nuevo raíz
    if scene.nodes.is_empty() {
        for (i, mesh) in scene.meshes.iter().enumerate() {
            scene.nodes.push(Node {
                name: mesh.name.clone(),
                transform: Transform::identity(),
                mesh: Some(i),
                skin: None,
                children: Vec::new(),
            });
        }
    }
    let children = if scene.root_nodes.is_empty() {
        let mut is_child = vec![false; scene.nodes.len()];
        for n in &scene.nodes {
            for &c in &n.children {
                if c < is_child.len() {
                    is_child[c] = true;
                }
            }
        }
        (0..scene.nodes.len()).filter(|&i| !is_child[i]).collect()
    } else {
        scene.root_nodes.clone()
    };

    scene.nodes.push(Node {
        name: name.to_string(),
        transform: Transform::Matrix(matrix),
        mesh: None,
        skin: None,
        children,
    });
    scene.root_nodes = vec![scene.nodes.len() - 1];
    scene
}

fn calculate_quad_mesh_bounds(quad_mesh: &quadriflow_core::QuadMesh) -> BoundingBox {
    let mut min = [f32::MAX, f32::MAX, f32::MAX];
    let mut max = [f32::MIN, f32::MIN, f32::MIN];

    for vertex in &quad_mesh.vertices {
        min[0] = min[0].min(vertex.x as f32);
        min[1] = min[1].min(vertex.y as f32);
        min[2] = min[2].min(vertex.z as f32);
        max[0] = max[0].max(vertex.x as f32);
        max[1] = max[1].max(vertex.y as f32);
        max[2] = max[2].max(vertex.z as f32);
    }

    if min[0] == f32::MAX {
        min = [0.0, 0.0, 0.0];
        max = [1.0, 1.0, 1.0];
    }

    BoundingBox { min, max }
}

#[cfg(test)]
mod tests {


    #[test]
    fn retopology_config_maps_to_remesh_config() {
        let config = RetopologyConfig {
            target_quads: 3000,
            preserve_sharp: Some(true),
            sharp_angle: Some(30.0),
            smooth_iterations: None,
            rebuild: Some("never".into()),
            curvature_alignment: Some(2.0),
            adaptive_density: Some(true),
            symmetry: Some("x".into()),
            follow_seams: Some(false),
            per_object: None,
        };
        let r = config.to_remesh_config().unwrap();
        assert_eq!(r.target_faces, 3000);
        assert!(r.preserve_sharp);
        assert!((r.sharp_angle - 30f64.to_radians()).abs() < 1e-6);
        assert_eq!(r.smooth_iterations, RemeshConfig::default().smooth_iterations);
        assert_eq!(r.rebuild, Rebuild::Never);
        assert_eq!(r.curvature_alignment, 1.0);
        assert!(r.adaptive_density);
        assert_eq!(r.symmetry, Symmetry::X);
        assert!(!r.preserve_seams);

        let unknown = RetopologyConfig { symmetry: Some("w".into()), ..config };
        assert!(unknown.to_remesh_config().is_err());
    }

    use super::*;
    use converter_scene::glam::{Quat, Vec3};
    use converter_scene::{Material, Mesh as SceneMesh, Node, Primitive, Transform};

    /// Cubo en una escena con un nodo trasladado y escalado, y un material
    fn transformed_cube_scene() -> Scene {
        let p = vec![
            [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0],
        ];
        let idx: Vec<u32> = vec![
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 0, 1, 5, 0, 5, 4,
            3, 7, 6, 3, 6, 2, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6, 5,
        ];
        let mut scene = Scene::new();
        scene.materials.push(Material { name: "rojo".into(), ..Material::default() });
        scene.meshes.push(SceneMesh {
            name: "cubo".into(),
            primitives: vec![Primitive {
                attributes: vec![VertexAttribute::Positions(p)],
                indices: Some(IndexData::U32(idx)),
                material: Some(0),
            }],
        });
        scene.nodes.push(Node {
            name: "cubo".into(),
            transform: Transform::Trs {
                translation: Vec3::new(10.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                scale: Vec3::splat(2.0),
            },
            mesh: Some(0),
            skin: None,
            children: vec![],
        });
        scene.root_nodes.push(0);
        scene
    }

    #[test]
    fn viewer_and_pinocchio_mesh_share_world_space_and_order() {
        let scene = transformed_cube_scene();
        let data = scene_mesh_data(&scene);
        let mesh = scene_to_pinocchio_mesh(&scene).unwrap();
        assert_eq!(data.positions.len() / 3, mesh.num_vertices());
        for (i, v) in mesh.vertices.iter().enumerate() {
            let p = &data.positions[i * 3..i * 3 + 3];
            assert!((p[0] as f64 - v.position.x()).abs() < 1e-5);
            assert!((p[1] as f64 - v.position.y()).abs() < 1e-5);
        }
        let bbox = calculate_scene_bounds(&scene);
        assert_eq!(bbox.min, [10.0, 0.0, 0.0]);
        assert_eq!(bbox.max, [12.0, 2.0, 2.0]);
    }

    #[test]
    fn unwrapping_the_original_mesh_can_be_undone() {
        let state = AppState::new();
        let scene = transformed_cube_scene();
        assert!(scene.world_primitives().iter().all(|p| p.uvs.is_none()));
        *state.mesh.lock().unwrap() = Some(scene_to_pinocchio_mesh(&scene).unwrap());
        *state.scene.lock().unwrap() = Some(scene.clone());
        *state.mesh_before_repair.lock().unwrap() = Some(scene_to_pinocchio_mesh(&scene).unwrap());

        let config = UvUnwrapConfig { texture_size: 256, padding: 4, max_angle: 55.0, layout: None, by_parts: None };
        let info = unwrap_original_impl(&state, &config, Channel::new(|_| Ok(()))).unwrap();
        assert_eq!(info.uv.num_charts, Some(6), "una isla por cara del cubo");
        assert!(info.mesh_info.has_uvs);
        let unwrapped = state.scene.lock().unwrap().clone().unwrap();
        assert!(unwrapped.world_primitives().iter().all(|p| p.uvs.is_some()));
        assert_eq!(unwrapped.compute_bounding_box(), scene.compute_bounding_box(), "misma forma");
        assert!(state.mesh_before_repair.lock().unwrap().is_none(), "ya no se deshace la reparación");

        undo_unwrap_original_impl(&state).unwrap();
        let restored = state.scene.lock().unwrap().clone().unwrap();
        assert!(restored.world_primitives().iter().all(|p| p.uvs.is_none()));
        assert!(state.mesh_before_unwrap.lock().unwrap().is_none());
        assert!(undo_unwrap_original_impl(&state).is_err(), "no hay dos niveles");
    }

    #[test]
    fn repaired_scene_exports_visible_glb() {
        let scene = transformed_cube_scene();
        let mesh = scene_to_pinocchio_mesh(&scene).unwrap();
        let repaired = mesh_to_scene(&mesh, "repaired", Some(&scene));
        assert!(repaired.validate().is_ok());

        let glb = converter_gltf_io::export_glb_bytes(&repaired, &Default::default()).unwrap();
        let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let json: serde_json::Value = serde_json::from_slice(&glb[20..20 + json_len]).unwrap();
        assert_eq!(json["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(json["scenes"][0]["nodes"], serde_json::json!([0]));
        // Sin doble transformación: el bbox sigue siendo el de la escena original
        assert_eq!(repaired.compute_bounding_box(), scene.compute_bounding_box());
    }

    /// Cubo con una isla UV por cara, la cara de arriba con otro material (con
    /// textura) y, si `hole`, un triángulo de menos en la cara de atrás
    fn textured_cube_scene(hole: bool) -> Scene {
        use converter_scene::{Texture, TextureFormat, TextureRef};
        let p = [
            [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0],
        ];
        let quads = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [3, 7, 6, 2], [0, 4, 7, 3], [1, 2, 6, 5]];
        let mut prims = vec![(Vec::new(), Vec::new(), Vec::new()); 2];
        for (f, q) in quads.iter().enumerate() {
            let (pos, uv, idx): &mut (Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u32>) = &mut prims[usize::from(f == 3)];
            let base = pos.len() as u32;
            let cell = [(f % 3) as f32 / 3.0, (f / 3) as f32 / 2.0];
            for (k, &v) in q.iter().enumerate() {
                let c = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]][k];
                pos.push(p[v]);
                uv.push([cell[0] + 0.3 * c[0], cell[1] + 0.4 * c[1]]);
            }
            let tris: &[[u32; 3]] = if hole && f == 0 { &[[0, 1, 2]] } else { &[[0, 1, 2], [0, 2, 3]] };
            for t in tris {
                idx.extend(t.map(|k| base + k));
            }
        }
        let mut scene = Scene::new();
        scene.materials.push(Material { name: "piel".into(), ..Material::default() });
        scene.materials.push(Material {
            name: "techo".into(),
            base_color_texture: Some(TextureRef { texture_index: 0, tex_coord_set: 0 }),
            ..Material::default()
        });
        scene.textures.push(Texture {
            name: "techo".into(),
            data: vec![1, 2, 3],
            format: TextureFormat::Png,
            width: 1,
            height: 1,
        });
        scene.meshes.push(SceneMesh {
            name: "cubo".into(),
            primitives: prims
                .into_iter()
                .enumerate()
                .map(|(m, (pos, uv, idx))| Primitive {
                    attributes: vec![VertexAttribute::Positions(pos), VertexAttribute::TexCoords(0, uv)],
                    indices: Some(IndexData::U32(idx)),
                    material: Some(m),
                })
                .collect(),
        });
        scene.nodes.push(Node {
            name: "cubo".into(),
            transform: Transform::identity(),
            mesh: Some(0),
            skin: None,
            children: vec![],
        });
        scene.root_nodes.push(0);
        scene
    }

    /// Esquinas, UV y material de un triángulo
    type SkinTriangle = ([[f32; 3]; 3], [[f32; 2]; 3], Option<usize>);

    /// UV de cada triángulo de la escena, por las posiciones de sus esquinas
    fn corner_uvs(scene: &Scene) -> Vec<SkinTriangle> {
        scene
            .world_primitives()
            .iter()
            .flat_map(|p| {
                let uvs = p.uvs.clone().unwrap();
                p.triangles
                    .iter()
                    .map(|t| (t.map(|i| p.positions[i as usize]), t.map(|i| uvs[i as usize]), p.material))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn repair_keeps_the_skin() {
        let original = textured_cube_scene(true);
        let mut mesh = scene_to_pinocchio_mesh(&original).unwrap();
        let config = RepairConfig { fill_holes: true, ..RepairConfig::default() };
        pinocchio_repair::repair_all(&mut mesh, &config).unwrap();
        let (scene, rebuilt) = repaired_scene(&mesh, &original);
        assert!(scene.validate().is_ok());

        // Materiales y texturas del original; agujero cerrado
        assert_eq!(scene.materials.len(), 2);
        assert_eq!(scene.textures.len(), 1);
        let after = corner_uvs(&scene);
        assert_eq!(after.len(), 12);

        // Cada triángulo que ya existía conserva exactas sus UV y su material
        let before = corner_uvs(&original);
        for (pos, uv, material) in &before {
            let rotations = [[0, 1, 2], [1, 2, 0], [2, 0, 1]];
            let found = after.iter().any(|(p, u, m)| {
                rotations.iter().any(|r| {
                    r.iter().enumerate().all(|(k, &j)| p[j] == pos[k] && (0..2).all(|c| (u[j][c] - uv[k][c]).abs() < 1e-5))
                }) && m == material
            });
            assert!(found, "triángulo {pos:?} perdió su UV {uv:?} o su material {material:?}");
        }

        // El visor y el rig ven los mismos vértices, y la malla sigue sana
        let data = scene_mesh_data(&scene);
        assert_eq!(data.positions.len() / 3, rebuilt.num_vertices());
        assert!(data.uvs.is_some());
        let diagnostics = analyze_scene_mesh(&rebuilt, &scene, &RepairAnalysisConfig::default());
        assert!(diagnostics.is_healthy(), "{diagnostics:?}");
        // Las costuras del original tampoco piden reparación: solo el agujero
        let before = analyze_scene_mesh(
            &scene_to_pinocchio_mesh(&original).unwrap(),
            &original,
            &RepairAnalysisConfig::default(),
        );
        assert_eq!((before.duplicate_vertices, before.boundary_loops), (0, 1));
    }

    #[test]
    fn repair_keeps_materials_without_uvs() {
        let original = transformed_cube_scene();
        let mesh = scene_to_pinocchio_mesh(&original).unwrap();
        let (scene, rebuilt) = repaired_scene(&mesh, &original);
        assert!(scene.validate().is_ok());
        assert_eq!(scene.materials.len(), 1);
        let prims = scene.world_primitives();
        assert!(prims.iter().all(|p| p.material == Some(0) && p.uvs.is_none()));
        assert_eq!(rebuilt.num_vertices(), 8);
        assert_eq!(scene.compute_bounding_box(), original.compute_bounding_box());
    }

    #[test]
    fn print_scale_keeps_materials_and_center() {
        let scene = transformed_cube_scene();
        let center = Vector3::new(11.0, 1.0, 1.0);
        let scaled = scale_scene_about(&scene, 0.5, center);

        assert_eq!(scaled.materials.len(), 1);
        assert_eq!(scaled.meshes[0].primitives[0].material, Some(0));
        let (min, max) = scaled.compute_bounding_box().unwrap();
        assert_eq!(min, [10.5, 0.5, 0.5]);
        assert_eq!(max, [11.5, 1.5, 1.5]);
    }

    #[test]
    fn gizmo_inverse_roundtrip() {
        let params = SkeletonTransformParams {
            scale: 1.7,
            translation: [3.0, -2.0, 0.5],
            rotation: [30.0, -45.0, 120.0],
            pivot: [0.5, 1.0, -2.0],
        };
        for p in [Vector3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 2.0, 3.0), Vector3::new(-0.4, 0.9, -1.2)] {
            let back = invert_gizmo(apply_gizmo(p, &params), &params);
            assert!(back.distance(&p) < 1e-9, "{p:?} → {back:?}");
        }
        // Identidad
        let id = SkeletonTransformParams::default();
        let p = Vector3::new(1.0, 2.0, 3.0);
        assert!(apply_gizmo(p, &id).distance(&p) < 1e-12);
    }

    #[test]
    fn gizmo_scales_and_rotates_around_pivot() {
        let skeleton = BasicSkeleton::from_bones(vec![
            Bone::new("raiz", Vector3::new(10.0, 1.0, 0.0)),
            Bone::with_parent("punta", Vector3::new(12.0, 3.0, 4.0), 0),
        ]);
        let pivot = joints_center(&skeleton);
        assert_eq!(pivot, [11.0, 2.0, 2.0]);
        let params = SkeletonTransformParams { scale: 2.0, rotation: [0.0, 90.0, 0.0], translation: [1.0, 0.0, 0.0], pivot };
        // El pivote solo se desplaza: el esqueleto no se aleja del modelo
        let moved = apply_gizmo(Vector3::new(11.0, 2.0, 2.0), &params);
        assert!(moved.distance(&Vector3::new(12.0, 2.0, 2.0)) < 1e-9);
        assert_eq!(visible_pivot(&params), Some([12.0, 2.0, 2.0]));
        assert_eq!(visible_pivot(&SkeletonTransformParams { pivot, ..Default::default() }), None);
        // La raíz queda al doble de distancia del centro
        let root = apply_gizmo(Vector3::new(10.0, 1.0, 0.0), &params);
        assert!((root.distance(&moved) - 2.0 * 6f64.sqrt()).abs() < 1e-9);
    }

    #[test]
    fn processing_guard_releases_on_drop() {
        let state = AppState::new();
        {
            let _guard = state.try_begin_processing().unwrap();
            assert!(state.try_begin_processing().is_none());
        }
        // Liberado al salir del scope (igual que en un `?` temprano o un panic)
        assert!(state.try_begin_processing().is_some());
    }

    #[test]
    fn reset_derived_clears_previous_model_state() {
        let state = AppState::new();
        let mesh = scene_to_pinocchio_mesh(&transformed_cube_scene()).unwrap();
        *state.mesh_before_repair.lock().unwrap() = Some(mesh);
        *state.scene_before_repair.lock().unwrap() = Some(transformed_cube_scene());
        state.reset_derived();
        assert!(state.mesh_before_repair.lock().unwrap().is_none());
        assert!(state.scene_before_repair.lock().unwrap().is_none());
    }

    fn chain_skeleton() -> (BasicSkeleton, Vec<Vector3>) {
        let skel = BasicSkeleton::from_bones(vec![
            Bone::new("root", Vector3::new(11.0, 0.0, 1.0)),
            Bone::with_parent("mid", Vector3::new(11.0, 1.0, 1.0), 0),
            Bone::with_parent("tip", Vector3::new(11.0, 2.0, 1.0), 1).as_leaf(),
        ]);
        let positions = skel.bones().iter().map(|b| b.position).collect();
        (skel, positions)
    }

    #[test]
    fn rigged_scene_exports_skin_to_glb_and_usd() {
        let scene = transformed_cube_scene();
        let prims = scene.world_primitives();
        let (skel, joints) = chain_skeleton();
        // Mitad inferior al segmento root→mid (hueso 1), superior a mid→tip (hueso 2)
        let weights: Vec<Vec<f64>> = prims[0]
            .positions
            .iter()
            .map(|p| if p[1] < 1.0 { vec![0.0, 1.0, 0.0] } else { vec![0.0, 0.3, 0.7] })
            .collect();
        let rigged = rigged_scene(&scene, &prims, &weights, &skel, &joints, &[]);
        assert!(rigged.validate().is_ok());
        assert_eq!(rigged.materials.len(), 1, "conserva materiales");

        // Joints en la cabeza de cada segmento, colgando del padre
        let sk = &rigged.skeletons[0];
        assert_eq!(sk.joints.len(), 3);
        assert_eq!(sk.joints[0].children, vec![1]);
        let world_mid = sk.joints[0].local_transform * sk.joints[1].local_transform;
        assert_eq!(world_mid.w_axis.truncate(), converter_scene::glam::Vec3::new(11.0, 0.0, 1.0));

        // GLB: ida y vuelta conserva skin y pesos
        let glb = converter_gltf_io::export_glb_bytes(&rigged, &Default::default()).unwrap();
        let back = converter_gltf_io::import_gltf_bytes(&glb).unwrap();
        assert_eq!(back.skeletons.len(), 1);
        assert_eq!(back.skeletons[0].joints.len(), 3);
        let attrs = &back.meshes[0].primitives[0].attributes;
        let joint_weights = attrs.iter().find_map(|a| match a {
            VertexAttribute::JointWeights(w) => Some(w),
            _ => None,
        });
        let w = joint_weights.expect("WEIGHTS_0");
        assert!(w.iter().all(|w| (w.iter().sum::<f32>() - 1.0).abs() < 1e-5));

        // USD: UsdSkel con índices y pesos
        let usda = converter_usda::write_usda(&rigged, &Default::default()).unwrap().usda;
        assert!(usda.contains("SkelRoot"), "{usda}");
        assert!(usda.contains("primvars:skel:jointIndices"));
        assert!(usda.contains("primvars:skel:jointWeights"));
    }

    #[test]
    fn skeleton_only_glb_has_skin_and_animation_without_mesh() {
        use crate::animation::{AnimationClip, JointTrack, Key, KeyInterpolation};
        let (skel, joints) = chain_skeleton();
        let clip = AnimationClip {
            name: "doblar".into(),
            fps: 24.0,
            tracks: vec![JointTrack {
                joint: 1,
                rotation: vec![
                    Key { frame: 0.0, value: [0.0, 0.0, 0.0, 1.0], interpolation: KeyInterpolation::Linear },
                    Key { frame: 24.0, value: Quat::from_rotation_z(0.8).to_array(), interpolation: KeyInterpolation::Linear },
                ],
                translation: vec![],
            }],
            start: None,
            end: None,
        };
        for with_shapes in [false, true] {
            let scene = skeleton_only_scene(&skel, &joints, std::slice::from_ref(&clip), with_shapes);
            assert!(scene.validate().is_ok(), "{:?}", scene.validate());
            let glb = converter_gltf_io::export_glb_bytes(&scene, &Default::default()).unwrap();
            if let Ok(dir) = std::env::var("PINOCCHIO_EXPORT_DIR") {
                std::fs::write(format!("{dir}/esqueleto_{with_shapes}.glb"), &glb).unwrap();
            }
            let json = glb_json(&glb);
            assert_eq!(json["skins"].as_array().unwrap().len(), 1);
            assert_eq!(json["animations"].as_array().unwrap().len(), 1);
            assert_eq!(json["nodes"].as_array().unwrap().len(), 1 + skel.num_bones(), "contenedor + joints");
            let meshes = json.get("meshes").and_then(|m| m.as_array()).map_or(0, |m| m.len());
            assert_eq!(meshes, usize::from(with_shapes));
            // El skin es válido y lo usa la malla de huesos (si la hay)
            assert_eq!(json["nodes"][0].get("skin").is_some(), with_shapes);
        }
    }

    #[test]
    fn rigged_scene_animation_targets_skin_joints() {
        use crate::animation::{AnimationClip, JointTrack, Key, KeyInterpolation};
        use converter_scene::glam::Quat;
        let scene = transformed_cube_scene();
        let prims = scene.world_primitives();
        let (skel, joints) = chain_skeleton();
        let weights: Vec<Vec<f64>> = prims[0].positions.iter().map(|_| vec![0.0, 0.5, 0.5]).collect();
        let bend = Quat::from_rotation_z(0.8).to_array();
        let clip = AnimationClip {
            name: "doblar".into(),
            fps: 24.0,
            tracks: vec![
                // Girar en "mid" mueve el segmento mid → tip (joint 2)
                JointTrack {
                    joint: 1,
                    rotation: vec![
                        Key { frame: 0.0, value: [0.0, 0.0, 0.0, 1.0], interpolation: KeyInterpolation::Linear },
                        Key { frame: 24.0, value: bend, interpolation: KeyInterpolation::Linear },
                    ],
                    translation: vec![],
                },
                JointTrack {
                    joint: 0,
                    rotation: vec![],
                    translation: vec![Key { frame: 12.0, value: [0.0, 0.0, 1.0], interpolation: KeyInterpolation::Step }],
                },
            ],
            start: None,
            end: None,
        };
        let rigged = rigged_scene(&scene, &prims, &weights, &skel, &joints, &[clip]);
        assert!(rigged.validate().is_ok(), "{:?}", rigged.validate());
        assert_eq!(rigged.nodes.len(), 4, "malla + un nodo por joint");

        let glb = converter_gltf_io::export_glb_bytes(&rigged, &Default::default()).unwrap();
        let json = glb_json(&glb);
        assert_eq!(json["nodes"].as_array().unwrap().len(), 4, "los joints no se duplican");
        let skin_joints: Vec<u64> = json["skins"][0]["joints"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        let channels = json["animations"][0]["channels"].as_array().unwrap();
        let targets: Vec<(u64, &str)> = channels
            .iter()
            .map(|c| (c["target"]["node"].as_u64().unwrap(), c["target"]["path"].as_str().unwrap()))
            .collect();
        assert_eq!(targets, vec![(skin_joints[2], "rotation"), (skin_joints[0], "translation")]);

        // Ida y vuelta: la animación sigue apuntando a los joints del skin
        let back = converter_gltf_io::import_gltf_bytes(&glb).unwrap();
        let joint_nodes: Vec<usize> = back.skeletons[0].joints.iter().filter_map(|j| j.node_index).collect();
        assert!(back.animations[0].channels.iter().all(|c| joint_nodes.contains(&c.node)));

        let usda = converter_usda::write_usda(&rigged, &Default::default()).unwrap().usda;
        assert!(usda.contains("SkelAnimation"), "{usda}");
    }

    /// La malla con rig, evaluada en CPU con un clip, se deforma como esperan el esqueleto y la animación
    #[test]
    fn rigged_scene_posed_in_cpu_follows_the_clip() {
        use crate::animation::{AnimationClip, JointTrack, Key, KeyInterpolation};
        use converter_scene::glam::{Quat, Vec3};
        let scene = transformed_cube_scene();
        let prims = scene.world_primitives();
        let (skel, joints) = chain_skeleton();
        // Mitad inferior al segmento root→mid (hueso 1), superior a mid→tip (hueso 2)
        let weights: Vec<Vec<f64>> = prims[0]
            .positions
            .iter()
            .map(|p| if p[1] < 1.0 { vec![0.0, 1.0, 0.0] } else { vec![0.0, 0.0, 1.0] })
            .collect();
        let angle = 0.8f32;
        let clip = AnimationClip {
            name: "doblar".into(),
            fps: 24.0,
            tracks: vec![JointTrack {
                joint: 1,
                rotation: vec![
                    Key { frame: 0.0, value: [0.0, 0.0, 0.0, 1.0], interpolation: KeyInterpolation::Linear },
                    Key { frame: 24.0, value: Quat::from_rotation_z(angle).to_array(), interpolation: KeyInterpolation::Linear },
                ],
                translation: vec![],
            }],
            start: None,
            end: None,
        };
        let rigged = rigged_scene(&scene, &prims, &weights, &skel, &joints, &[clip]);
        let rest = rigged.world_primitives_at(0, 0.0).remove(0);
        // En el cuadro 0 queda en reposo (la malla original)
        for (a, b) in rest.positions.iter().zip(&prims[0].positions) {
            assert!((Vec3::from(*a) - Vec3::from(*b)).length() < 1e-4, "{a:?} vs {b:?}");
        }
        // Al segundo (cuadro 24) lo que cuelga de "mid" giró `angle` alrededor de esa articulación
        let bent = rigged.world_primitives_at(0, 1.0).remove(0);
        let pivot = Vec3::new(11.0, 1.0, 1.0);
        let rot = Quat::from_rotation_z(angle);
        let mut moved = 0;
        for (i, p) in prims[0].positions.iter().enumerate() {
            let expected = if p[1] < 1.0 { Vec3::from(*p) } else { pivot + rot * (Vec3::from(*p) - pivot) };
            let got = Vec3::from(bent.positions[i]);
            assert!((got - expected).length() < 1e-3, "vértice {i}: {got:?} vs {expected:?}");
            moved += usize::from((got - Vec3::from(*p)).length() > 1e-3);
        }
        assert!(moved > 0, "algo se movió");
    }

    /// JSON de un GLB (primer chunk)
    fn glb_json(glb: &[u8]) -> serde_json::Value {
        let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        serde_json::from_slice(&glb[20..20 + len]).unwrap()
    }

    #[test]
    fn body_plans_round_trip_and_are_listed() {
        for id in pinocchio_skeleton::BodyPlan::variants().iter().map(|v| v.id) {
            let plan = pinocchio_skeleton::BodyPlan::variant(id).unwrap();
            let dto = get_body_plan(format!("plan:{id}")).expect("variante");
            assert_eq!(dto.to_plan().unwrap(), plan, "{id}");
        }
        assert!(get_body_plan("human".into()).is_none());
        let presets = list_skeleton_presets();
        assert!(presets.iter().any(|p| p.id == "plan:elephant" && p.num_bones > 20));
        let shapes = list_template_shapes();
        assert_eq!(shapes.len(), presets.len(), "todas las plantillas tienen miniatura");
        assert!(shapes.iter().all(|s| s.points.len() == s.parents.len() && s.parents.iter().filter(|&&p| p < 0).count() == 1));
        let bad = BodyPlanDto { shape: "blob".into(), ..get_body_plan("plan:fish".into()).unwrap() };
        assert!(bad.to_plan().is_err());
        // Un proyecto de antes de los tipos de pata abre con las patas básicas
        let old: BodyPlanDto = serde_json::from_str(
            r#"{"shape":"quadruped","neck":1,"tail":2,"trunk":0,"ears":0,"wings":0,"limbs":0,"limb_segments":0,"fins":false,"pincers":false,"antennae":0}"#,
        )
        .unwrap();
        assert_eq!(old.to_plan().unwrap(), pinocchio_skeleton::BodyPlan::new(pinocchio_skeleton::BodyShape::Quadruped));
        let camel = new_body_plan("quadruped".into()).map(|dto| BodyPlanDto { feet: "unguligrade".into(), humps: 2, ..dto }).unwrap();
        assert!(camel.to_plan().unwrap().build().bones().iter().any(|b| b.name == "fetlock_fl"));
        assert!(new_body_plan("blob".into()).is_err());
    }

    /// Tira de dos quads (6 vértices) y la misma geometría como malla original
    fn strip() -> (quadriflow_core::QuadMesh, Mesh) {
        use quadriflow_core::{QuadFace, QuadMesh};
        let p = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [2.0, 0.0], [2.0, 1.0]];
        let quad = QuadMesh {
            vertices: p.iter().map(|q| nalgebra::Vector3::new(q[0], q[1], 0.0)).collect(),
            faces: vec![QuadFace { v: [0, 1, 2, 3] }, QuadFace { v: [1, 4, 5, 2] }],
        };
        let positions: Vec<Vector3> = p.iter().map(|q| Vector3::new(q[0], q[1], 0.0)).collect();
        let mesh = Mesh::from_triangles(&positions, &[[0, 1, 2], [0, 2, 3], [1, 4, 5], [1, 5, 2]]);
        (quad, mesh)
    }

    #[test]
    fn weights_follow_the_active_mesh() {
        use std::sync::atomic::Ordering;
        let (quad, mesh) = strip();
        let state = AppState::new();
        *state.mesh.lock().unwrap() = Some(mesh);
        *state.quad_mesh.lock().unwrap() = Some(quad);
        // Abajo hueso 0, arriba hueso 1
        let rows: Vec<Vec<f64>> =
            [0.0, 0.0, 1.0, 1.0, 0.0, 1.0].iter().map(|&y| if y < 0.5 { vec![1.0, 0.0] } else { vec![0.0, 1.0] }).collect();

        // Rig sobre los quads: exportar los quads no traslada; la original sí
        state.rig_on_quad.store(true, Ordering::SeqCst);
        assert_eq!(weights_for(&state, rows.clone(), WeightTarget::Retopology).unwrap(), rows);
        let original = weights_for(&state, rows.clone(), WeightTarget::Original).unwrap();
        for (a, b) in original.iter().zip(&rows) {
            assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9));
        }
        // Rig sobre la original: al revés
        state.rig_on_quad.store(false, Ordering::SeqCst);
        assert_eq!(weights_for(&state, rows.clone(), WeightTarget::Original).unwrap(), rows);
        assert!(weights_for(&state, rows[..3].to_vec(), WeightTarget::Original).is_err());

        // La malla activa es la de quads mientras exista y se use
        assert!(state.active_is_quad());
        state.use_retopology.store(false, Ordering::SeqCst);
        assert!(!state.active_is_quad());
    }

    /// Retopologizar o cambiar la malla activa no descarta el rig: los pesos
    /// pasan a la otra malla y el esqueleto queda igual
    #[test]
    fn rig_moves_to_another_mesh() {
        let (quad, mesh) = strip();
        // Izquierda hueso 0, derecha hueso 1, el medio mitad y mitad
        let weights: Vec<Vec<f64>> =
            mesh.vertices.iter().map(|v| v.position.x()).map(|x| vec![1.0 - x / 2.0, x / 2.0]).collect();
        let mut rig = PinocchioOutput {
            attachment: Attachment::new(&mesh, weights.clone(), 2),
            embedding: pinocchio_embedding::EmbeddingResult {
                bone_positions: vec![Vector3::zero(); 2],
                sphere_bone_map: Vec::new(),
                quality_score: 1.0,
            },
            bone_positions: vec![Vector3::zero(); 2],
            bone_rest_transforms: Vec::new(),
            stats: Default::default(),
        };
        let target = quad_as_mesh(&quad);
        assert!(move_rig(&mut rig, &mesh, &target));
        assert_eq!(rig.attachment.num_vertices(), target.num_vertices());
        assert_eq!(rig.stats.num_vertices, target.num_vertices());
        for (v, w) in weights.iter().enumerate() {
            assert!(rig.get_weights(v).iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-9));
        }
        // Pesos de otra malla: no se trasladan
        let small = Mesh::from_triangles(&[Vector3::zero(), Vector3::unit_x(), Vector3::unit_y()], &[[0, 1, 2]]);
        assert!(!move_rig(&mut rig, &small, &target));
    }

    /// Reparar (o deshacerlo) cambia la topología de la malla original: la
    /// retopología se descarta y el rig pasa a la malla nueva
    #[test]
    fn rig_survives_mesh_replacement() {
        use std::sync::atomic::Ordering;
        let (quad, mesh) = strip();
        let weights: Vec<Vec<f64>> =
            mesh.vertices.iter().map(|v| v.position.x()).map(|x| vec![1.0 - x / 2.0, x / 2.0]).collect();
        let rig = |source: &Mesh, weights: Vec<Vec<f64>>| PinocchioOutput {
            attachment: Attachment::new(source, weights, 2),
            embedding: pinocchio_embedding::EmbeddingResult {
                bone_positions: vec![Vector3::zero(); 2],
                sphere_bone_map: Vec::new(),
                quality_score: 1.0,
            },
            bone_positions: vec![Vector3::zero(); 2],
            bone_rest_transforms: Vec::new(),
            stats: Default::default(),
        };
        // La misma tira con la otra diagonal y un vértice más en el medio de abajo
        let positions: Vec<Vector3> = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [2.0, 0.0], [2.0, 1.0], [0.5, 0.0]]
            .iter()
            .map(|q| Vector3::new(q[0], q[1], 0.0))
            .collect();
        let repaired =
            Mesh::from_triangles(&positions, &[[0, 6, 3], [6, 1, 3], [1, 2, 3], [1, 4, 2], [4, 5, 2]]);

        // Rig sobre la original
        let state = AppState::new();
        *state.mesh.lock().unwrap() = Some(repaired.clone());
        *state.quad_mesh.lock().unwrap() = Some(quad.clone());
        *state.result.lock().unwrap() = Some(rig(&mesh, weights.clone()));
        assert!(mesh_replaced(&state, &mesh));
        assert!(state.quad_mesh.lock().unwrap().is_none(), "la retopología ya no corresponde");
        {
            let result = state.result.lock().unwrap();
            let result = result.as_ref().unwrap();
            assert_eq!(result.attachment.num_vertices(), repaired.num_vertices());
            for (v, p) in positions.iter().enumerate() {
                assert!((result.get_weights(v)[1] - p.x() / 2.0).abs() < 1e-9);
            }
        }

        // Rig sobre los quads: pasa de los quads a la malla nueva
        *state.quad_mesh.lock().unwrap() = Some(quad);
        state.rig_on_quad.store(true, Ordering::SeqCst);
        *state.result.lock().unwrap() = Some(rig(&mesh, weights));
        assert!(mesh_replaced(&state, &mesh));
        assert!(!state.rig_on_quad.load(Ordering::SeqCst));
        assert_eq!(state.result.lock().unwrap().as_ref().unwrap().attachment.num_vertices(), repaired.num_vertices());

        // Sin rig no hay nada que conservar
        *state.result.lock().unwrap() = None;
        assert!(!mesh_replaced(&state, &mesh));
    }

    #[test]
    fn quad_view_maps_seam_copies_to_their_vertex() {
        let (quad, _) = strip();
        let skin = uv_core::Skin {
            corners: vec![
                [[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]],
                [[0.6, 0.0], [1.0, 0.0], [1.0, 1.0], [0.6, 1.0]],
            ],
            face_material: vec![Some(0), Some(0)],
            materials: vec![converter_scene::Material::default()],
            textures: vec![],
            info: uv_core::SkinInfo::Transferred { seam_faces: 0 },
            parts: None,
        };
        let (data, source) = quad_view(&quad, Some(&skin));
        assert_eq!(source, vec![0, 1, 2, 3, 1, 4, 5, 2], "la arista de la costura se duplica");
        assert_eq!(data.positions.len(), 3 * source.len());
        let (_, plain) = quad_view(&quad, None);
        assert_eq!(plain, vec![0, 1, 2, 3, 4, 5]);
    }

    /// Con piel, los triángulos quedan en rangos por material
    #[test]
    fn quad_view_groups_faces_by_material() {
        let (quad, _) = strip();
        let skin = uv_core::Skin {
            corners: vec![[[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]]; 2],
            face_material: vec![Some(1), Some(0)],
            materials: vec![converter_scene::Material::default(); 2],
            textures: vec![],
            info: uv_core::SkinInfo::Transferred { seam_faces: 0 },
            parts: None,
        };
        let (data, source) = quad_view(&quad, Some(&skin));
        assert_eq!(data.groups, vec![[0, 6, 0], [6, 6, 1]]);
        // La primera cara del visor es la segunda de la malla (material 0)
        assert_eq!(&source[..4], &quad.faces[1].v);
        assert!(quad_view(&quad, None).0.groups.is_empty());
    }

    #[test]
    fn mirror_vertices_pair_both_sides() {
        // Tira simétrica respecto de x = 0, más un vértice sin pareja
        let positions = vec![
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(-1.0, 1.0, 0.0),
            Vector3::new(1.0, 1.0, 0.0),
            Vector3::new(0.0, 2.0, 0.0),
            Vector3::new(-0.5, 5.0, 0.0),
        ];
        let plane = (Vector3::zero(), Vector3::unit_x());
        let mirror = mirror_vertices(&positions, plane);
        assert_eq!(&mirror[..5], &[1, 0, 3, 2, 4], "el del medio es su propio espejo");
        assert_eq!(mirror[5], u32::MAX, "sin pareja cerca");
    }

    #[test]
    fn weights_follow_the_quad_mesh() {
        use quadriflow_core::{QuadFace, QuadMesh};
        // Tira vertical: abajo hueso 0, arriba hueso 1
        let positions: Vec<Vector3> = (0..=4)
            .flat_map(|j| [Vector3::new(0.0, j as f64, 0.0), Vector3::new(1.0, j as f64, 0.0)])
            .collect();
        let triangles: Vec<[usize; 3]> = (0..4)
            .flat_map(|j| [[2 * j, 2 * j + 1, 2 * j + 3], [2 * j, 2 * j + 3, 2 * j + 2]])
            .collect();
        let mesh = Mesh::from_triangles(&positions, &triangles);
        let source: Vec<Vec<f64>> = positions
            .iter()
            .map(|p| if p.y() < 2.0 { vec![1.0, 0.0] } else { vec![0.0, 1.0] })
            .collect();

        let quad = QuadMesh {
            vertices: vec![
                nalgebra::Vector3::new(0.0, 0.5, 0.0),
                nalgebra::Vector3::new(1.0, 0.5, 0.0),
                nalgebra::Vector3::new(1.0, 3.5, 0.0),
                nalgebra::Vector3::new(0.0, 3.5, 0.0),
            ],
            faces: vec![QuadFace { v: [0, 1, 2, 3] }],
        };
        let weights = weights_on_quad_mesh(&mesh, &source, &quad).unwrap();
        assert_eq!(weights.len(), 4);
        assert!(weights[0][0] > 0.99 && weights[1][0] > 0.99);
        assert!(weights[2][1] > 0.99 && weights[3][1] > 0.99);

        let (indices, table) = influence_table(&weights, 4);
        assert_eq!(indices[2][0], 1);
        assert!(table.iter().all(|w| w.len() == 4 && (w.iter().sum::<f64>() - 1.0).abs() < 1e-9));

        // Pesos de otra malla: error en vez de índices sin sentido
        assert!(weights_on_quad_mesh(&mesh, &source[..3], &quad).is_err());
    }

    #[test]
    fn quad_mesh_exports_as_triangles() {
        use quadriflow_core::{QuadFace, QuadMesh};
        let quad = QuadMesh {
            vertices: vec![
                nalgebra::Vector3::new(0.0, 0.0, 0.0),
                nalgebra::Vector3::new(1.0, 0.0, 0.0),
                nalgebra::Vector3::new(1.0, 1.0, 0.0),
                nalgebra::Vector3::new(0.0, 1.0, 0.0),
            ],
            faces: vec![QuadFace { v: [0, 1, 2, 3] }],
        };
        let (scene, source) = quad_mesh_to_scene(&quad, None, &Scene::default());
        assert!(scene.validate().is_ok());
        let prims = scene.world_primitives();
        assert_eq!(prims[0].triangles, vec![[0, 1, 2], [0, 2, 3]]);
        assert_eq!(source, vec![0, 1, 2, 3]);
    }

    /// Dos quads que comparten una arista con UV distintas a cada lado: los
    /// vértices de esa arista se duplican y cada material va en su primitiva
    #[test]
    fn quad_mesh_with_uvs_splits_seams_and_materials() {
        use quadriflow_core::{QuadFace, QuadMesh};
        let v = |x: f64, y: f64| nalgebra::Vector3::new(x, y, 0.0);
        let quad = QuadMesh {
            vertices: vec![v(0.0, 0.0), v(1.0, 0.0), v(1.0, 1.0), v(0.0, 1.0), v(2.0, 0.0), v(2.0, 1.0)],
            faces: vec![QuadFace { v: [0, 1, 2, 3] }, QuadFace { v: [1, 4, 5, 2] }],
        };
        let uvs = uv_core::Skin {
            corners: vec![
                [[0.0, 0.0], [0.5, 0.0], [0.5, 1.0], [0.0, 1.0]],
                [[0.6, 0.0], [1.0, 0.0], [1.0, 1.0], [0.6, 1.0]],
            ],
            face_material: vec![Some(0), Some(0)],
            materials: vec![converter_scene::Material::default()],
            textures: vec![],
            info: uv_core::SkinInfo::Transferred { seam_faces: 0 },
            parts: None,
        };
        let base = Scene::default();
        let (scene, source) = quad_mesh_to_scene(&quad, Some(&uvs), &base);
        assert!(scene.validate().is_ok());
        let prims = scene.world_primitives();
        assert_eq!(prims.len(), 1);
        assert_eq!(prims[0].material, Some(0));
        assert_eq!(prims[0].positions.len(), 8, "la arista de la costura se duplica");
        assert_eq!(source, vec![0, 1, 2, 3, 1, 4, 5, 2]);
        assert_eq!(prims[0].uvs.as_ref().unwrap()[4], [0.6, 0.0]);

        // Mismas UV a ambos lados: la arista se comparte
        let mut continuous = uvs.clone();
        continuous.corners[1] = [[0.5, 0.0], [1.0, 0.0], [1.0, 1.0], [0.5, 1.0]];
        let (scene, _) = quad_mesh_to_scene(&quad, Some(&continuous), &base);
        assert_eq!(scene.world_primitives()[0].positions.len(), 6);
    }

    fn words(bytes: &[u8]) -> Vec<u32> {
        bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
    }

    /// El decodificador del frontend (apps/web/src/lib/buffers.ts) asume este
    /// formato exacto
    #[test]
    fn mesh_binary_layout() {
        let data = MeshData {
            positions: vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
            normals: vec![0.5; 9],
            indices: vec![0, 1, 2],
            uvs: Some(vec![0.25; 6]),
            groups: vec![],
            group_nodes: vec![],
            quad_indices: vec![],
            group_computed_normals: vec![],
            creases: vec![],
        };
        let bytes = data.to_bytes();
        let w = words(&bytes);
        assert_eq!(&w[..4], &[3, 3, 1, 0]);
        assert_eq!(bytes.len(), 4 * (4 + 9 + 9 + 6 + 3));
        assert_eq!(f32::from_bits(w[4 + 1]), 1.0);
        assert_eq!(f32::from_bits(w[4 + 9]), 0.5);
        assert_eq!(f32::from_bits(w[4 + 18]), 0.25);
        assert_eq!(&w[4 + 24..], &[0, 1, 2]);

        // Grupos por material al final: cantidad y [inicio, cantidad, material]
        let grouped = MeshData { groups: vec![[0, 3, 2], [3, 0, u32::MAX]], ..data.clone() };
        let w = words(&grouped.to_bytes());
        assert_eq!(&w[4 + 27..], &[2, 0, 3, 2, 3, 0, u32::MAX]);

        // Y después el nodo de cada grupo
        let with_nodes = MeshData { group_nodes: vec![5, u32::MAX], ..grouped.clone() };
        let w = words(&with_nodes.to_bytes());
        assert_eq!(&w[4 + 27..], &[2, 0, 3, 2, 3, 0, u32::MAX, 5, u32::MAX]);

        // Un cubo soldado tiene aristas vivas; una tira plana no
        let cube_p = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]];
        let cube_t = [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [3, 7, 6], [3, 6, 2], [0, 4, 7], [0, 7, 3], [1, 2, 6], [1, 6, 5]];
        let sharp = sharp_edges(&cube_p, &cube_t);
        assert!(sharp.welded);
        assert_eq!(sharp.vertices, vec![1.0; 8]);
        let flat = sharp_edges(&cube_p[..4], &cube_t[..2]);
        assert!(!flat.welded);
        assert_eq!(flat.vertices, vec![0.0; 4]);

        // Y las normales calculadas de cada grupo
        let flagged = MeshData { group_computed_normals: vec![1, 0], ..with_nodes.clone() };
        let w = words(&flagged.to_bytes());
        assert_eq!(&w[4 + 27..], &[2, 0, 3, 2, 3, 0, u32::MAX, 5, u32::MAX, 1, 0]);

        // Y las aristas vivas por vértice
        let creased = MeshData { creases: vec![1.0, 0.0, 1.0], ..flagged.clone() };
        let w = words(&creased.to_bytes());
        assert_eq!(&w[w.len() - 3..], &[1f32.to_bits(), 0, 1f32.to_bits()]);

        let quads = pack_mesh(&data.positions, &data.normals, None, &data.indices, &[0, 1, 2, 0]);
        let w = words(&quads);
        assert_eq!(&w[..4], &[3, 3, 0, 4]);
        assert_eq!(&w[w.len() - 7..], &[0, 1, 2, 0, 1, 2, 0]);
    }

    #[test]
    fn weights_binary_layout() {
        let data = WeightsData {
            num_vertices: 1,
            num_bones: 2,
            bone_names: vec!["raíz".into(), "brazo".into()],
            weights: vec![0.0, 0.75, 1.0, 0.25],
            max_influences: 2,
        };
        let bytes = data.to_bytes();
        let w = words(&bytes[..16]);
        let names_len = "raíz\nbrazo".len();
        assert_eq!(w, vec![1, 2, 2, names_len as u32]);
        assert_eq!(&bytes[16..16 + names_len], "raíz\nbrazo".as_bytes());
        let start = 16 + names_len.div_ceil(4) * 4;
        let weights: Vec<f32> = bytes[start..].chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect();
        assert_eq!(weights, data.weights);
    }
}

/// Guarda un archivo binario: renders, PNG de vistas de planos, imágenes del
/// chat (`writeBytes` en apps/web/src/lib/writeBytes.ts). El cuerpo de la
/// petición es el archivo tal cual (sin pasar por JSON: pesa megas) y la ruta va
/// en la cabecera `path`, con `encodeURIComponent`.
#[tauri::command]
pub async fn write_render_image(request: tauri::ipc::Request<'_>) -> Result<u64, String> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err("Falta la imagen del render".to_string());
    };
    let encoded = request
        .headers()
        .get("path")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| "Falta la ruta del render".to_string())?;
    let path = decode_uri_component(encoded).ok_or_else(|| "La ruta del render no es válida".to_string())?;
    std::fs::write(&path, bytes).map_err(|e| format!("No se pudo escribir {path}: {e}"))?;
    Ok(bytes.len() as u64)
}

/// Deshace `encodeURIComponent` (%XX en UTF-8)
fn decode_uri_component(text: &str) -> Option<String> {
    let raw = text.as_bytes();
    let mut out = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let hex = std::str::from_utf8(raw.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod render_image_tests {
    use super::decode_uri_component;

    #[test]
    fn decodifica_rutas_con_espacios_y_tildes() {
        assert_eq!(
            decode_uri_component("%2Fhome%2Fnick%2FMi%20carpeta%2Fmodelo%C3%B1.png").as_deref(),
            Some("/home/nick/Mi carpeta/modeloñ.png")
        );
        assert_eq!(decode_uri_component("%zz"), None);
    }
}

#[cfg(test)]
mod repair_loop_tests {
    use super::*;

    /// Dos cubos cerrados que se atraviesan (como un STL de dos cuerpos solapados)
    fn crossing_cubes() -> (Mesh, Scene) {
        let mut pos = Vec::new();
        let mut tris = Vec::new();
        for o in [0.0, 0.5] {
            let b = pos.len();
            for z in [0.0, 1.0] {
                for y in [0.0, 1.0] {
                    for x in [0.0, 1.0] {
                        pos.push(Vector3::new(x + o, y + o, z + o));
                    }
                }
            }
            let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
            for q in quads {
                tris.push([b + q[0], b + q[1], b + q[2]]);
                tris.push([b + q[0], b + q[2], b + q[3]]);
            }
        }
        let mesh = Mesh::from_triangles(&pos, &tris);
        let scene = mesh_to_scene(&mesh, "cubos", None);
        (scene_to_pinocchio_mesh(&scene).unwrap(), scene)
    }

    fn config(resolve: bool) -> RepairConfigInput {
        RepairConfigInput {
            merge_duplicates: Some(true),
            remove_degenerates: Some(true),
            fix_normals: Some(true),
            fix_non_manifold: Some(true),
            orient_outward: Some(true),
            remove_small_components: Some(false),
            fill_holes: Some(true),
            max_hole_edges: Some(0),
            refine_fill: Some(true),
            resolve_intersections: Some(resolve),
            check_self_intersections: Some(false),
        }
    }

    /// «Reparar» y «Analizar» dicen lo mismo, y reparar sin cambios no deja copia para deshacer
    #[test]
    fn repair_without_changes_matches_analyze_and_keeps_mesh() {
        let state = AppState::new();
        let (mesh, scene) = crossing_cubes();
        *state.mesh.lock().unwrap() = Some(mesh);
        *state.scene.lock().unwrap() = Some(scene);
        let analyze = RepairAnalysisConfigInput { check_self_intersections: Some(false) };
        assert!(!analyze_mesh_impl(&state, &analyze).unwrap().needs_repair);

        for _ in 0..2 {
            let r = repair_mesh_impl(&state, &config(false), &Channel::new(|_| Ok(()))).unwrap();
            assert!(!r.changed, "no había nada que reparar");
            assert!(!r.new_diagnostics.needs_repair, "no pide reparar lo que «Analizar» da por sano");
            assert!(state.mesh_before_repair.lock().unwrap().is_none(), "sin copia para deshacer");
            assert!(!analyze_mesh_impl(&state, &analyze).unwrap().needs_repair);
        }

        // Pidiendo contar cruces, ambos los ven
        let r = repair_mesh_impl(&state, &RepairConfigInput { check_self_intersections: Some(true), ..config(false) }, &Channel::new(|_| Ok(()))).unwrap();
        assert!(r.new_diagnostics.diagnostics.self_intersections > 0);
        let a = analyze_mesh_impl(&state, &RepairAnalysisConfigInput { check_self_intersections: Some(true) }).unwrap();
        assert_eq!(a.diagnostics.self_intersections, r.new_diagnostics.diagnostics.self_intersections);
    }
}
