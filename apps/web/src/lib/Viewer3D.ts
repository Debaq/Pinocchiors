/**
 * Pinocchio 3D Viewer - Three.js visualization
 * Rewritten for SolidJS integration
 */

import * as THREE from "three";
import { GlowHalo } from "./glowHalo";
import type { RayView } from "./rayRender";
import { disposeStudioSet, makeStudioSet, type StudioOptions } from "./studioSet";
import { makeShadowGround, renderFrameRect, renderStillImage, type RenderStillOptions, type StillImage } from "./renderStill";
import { THEME_EVENT, themeHex } from "./theme";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { CameraRig, type CameraPose } from "./cameraRig";
import type { CollabViewer } from "./collabViews";
import { TransformControls } from "three/addons/controls/TransformControls.js";
import { boneWeight, meshNeighbors, paintRow, VertexGrid } from "./weightPaint";
import { boneHue, estimateInfluence, estimateInfluenceAsync, type Influence } from "./boneInfluence";
import { BONE_STRIDE, rotationRows, skinPose } from "./poseSkin";
import { ScreenGrid } from "./cloudBrush";
import { createViewRenderer, gpuStatus, usingGpuRenderer } from "./gpuRenderer";
import { perfMark, timed } from "./perfLog";
import { RoomEnvironment } from "three/addons/environments/RoomEnvironment.js";
import { boundsAfter, type FloorCandidate } from "./placement";
import type { Pose, Quat, Vec3 } from "./animation";
import { chainAround, type BoneShape, type JointFrame, type RigControl } from "./rig";
import { boundaryPoints, diskDirection, type JointLimits } from "./jointLimits";
import { installDqSkinning, setDqSkinning } from "./dqSkinning";
import { installAutoSmooth, setAutoSmooth } from "./autoSmooth";
import { LightRig, configureRenderer, type LightSettings } from "./lightRig";
import { buildGridLines } from "./gridLines";
import { QuadViews } from "./quadViews";
import { disposeBvh, ensureBvh, markBvhStale, pickMesh } from "./meshBvh";
import { skinAttributes, type AnimationLodData } from "./lod";
import { isMotionFrame, MOTION_REST_MS, qualityScale } from "./adaptiveQuality";
import { t as tr } from "./i18n.ts";
import { GcodeView } from "./gcodeView";
import { ResinView } from "./resinView";
import type { PointEdit, ResinTool, ResinViewData, ResinViewOptions, SupportPoint, SupportZone } from "./resinPreview";
import { buildPrintBed, disposePrintBed } from "./printBed";
import type { GcodePreview, GcodeViewOptions } from "./gcodePreview";

installDqSkinning();
installAutoSmooth();

// ═══════════════════════════════════════════════════════════════════════════
// TYPES
// ═══════════════════════════════════════════════════════════════════════════

export interface MeshData {
  positions: Float32Array;
  normals: Float32Array;
  indices: Uint32Array;
  uvs?: Float32Array;
  /** Optional quad indices for quad wireframe visualization (4 indices per quad) */
  quadIndices?: Uint32Array;
  /** Rangos de índices por material: [inicio, cantidad, material] (0xffffffff = sin material) */
  groups?: Uint32Array;
  /** Nodo del archivo de cada grupo (0xffffffff = sin nodo) */
  groupNodes?: Uint32Array;
  /** Por grupo, 1 si las normales las calculó el programa (malla soldada) */
  computedNormals?: Uint32Array;
  /** Por vértice, 1 si toca una arista viva: esos triángulos se dibujan planos */
  creases?: Float32Array;
}

/** Marca de aristas vivas por vértice para el suavizado automático (`autoSmooth.ts`) */
function setCreases(geometry: THREE.BufferGeometry, data: MeshData): void {
  if (data.creases) geometry.setAttribute("crease", new THREE.BufferAttribute(data.creases, 1));
}

/** Material del archivo de origen, con sus texturas ya decodificadas */
export interface SceneMaterial {
  name: string;
  baseColor: [number, number, number, number];
  metallic: number;
  roughness: number;
  emissive: [number, number, number];
  normalScale: number;
  occlusionStrength: number;
  alphaMode: "opaque" | "mask" | "blend";
  alphaCutoff: number;
  unlit: boolean;
  /** Vidrio y líquidos (0 opaco, 1 transparente como el vidrio) */
  transmission?: number;
  ior?: number;
  /** Grosor del vidrio, en unidades del modelo */
  thickness?: number;
  /** Barniz sobre el material */
  clearcoat?: number;
  clearcoatRoughness?: number;
  /** Repetición de las texturas */
  uvScale?: [number, number];
  maps: {
    base?: ImageBitmap;
    metallicRoughness?: ImageBitmap;
    normal?: ImageBitmap;
    occlusion?: ImageBitmap;
    emissive?: ImageBitmap;
  };
}

/** Luces del visor */
// Las luces son las mismas en todos los visores (ver lightRig.ts)
export { defaultLights, type LightSettings } from "./lightRig";

export interface SkeletonData {
  bones: BoneData[];
  edges: [number, number][];
  /** Centro de escala y rotación del esqueleto entero (por defecto, el de su caja) */
  pivot?: [number, number, number];
}

export interface BoneData {
  name: string;
  position: [number, number, number];
  parent: number | null;
  isLeaf: boolean;
}

export interface WeightsData {
  numVertices: number;
  numBones: number;
  boneNames: string[];
  /** Por vértice, `maxInfluences` pares (hueso, peso) */
  weights: Float32Array;
  maxInfluences: number;
}

export interface ViewerSettings {
  showMesh: boolean;
  showWireframe: boolean;
  showSkeleton: boolean;
  showWeights: boolean;
  selectedBone: number;
  /** Materiales y texturas del archivo de origen */
  showTextures?: boolean;
  /** Rayos X: la malla translúcida, para ver el esqueleto y lo de atrás */
  xray?: boolean;
  /** Opacidad de la malla con rayos X (0–1) */
  xrayAlpha?: number;
  /** Forma de los huesos: octaedros o líneas */
  boneDisplay?: BoneDisplay;
  /**
   * Notebook: el desplazamiento (dos dedos, o botón central + TrackPoint, que
   * el sistema convierte en rueda) gira la cámara; Shift desplaza, Ctrl acerca
   */
  trackpadNavigation?: boolean;
}

export type BoneDisplay = "octahedral" | "stick";

/** Espacio de los ejes del gizmo y de X/Y/Z: del modelo, de la articulación o de su padre */
export type TransformSpace = "global" | "local" | "parent";

/**
 * Lo que el rig agrega al esqueleto (ver `lib/rig.ts`), por articulación:
 * cómo se dibuja cada hueso, qué se puede tocar y los controles.
 */
export interface RigDisplay {
  colors: (string | undefined)[];
  hidden: boolean[];
  /** No se seleccionan ni se transforman */
  locked: boolean[];
  shapes: (BoneShape | undefined)[];
  lockTranslation: boolean[];
  /** Mueve la malla; el peso de un hueso que no deforma pasa al primer ancestro que sí */
  deform: boolean[];
  /** Ejes locales de cada articulación */
  frames: JointFrame[];
  /** Límites que se aplican mientras se gira (giro local → giro permitido) */
  constrain?: (joint: number, rotation: Quat) => Quat;
  controls: RigControl[];
}

/** Unidades de la grilla del piso */
export interface GridUnits {
  /** Metros por unidad de la escena (según el archivo, o la que elija el usuario) */
  metersPerUnit: number;
  /** Metros por unidad en que se mide la grilla */
  unitMeters: number;
  /** "mm", "cm", "m", "in" */
  unitLabel: string;
}

/** Opciones del pincel de pesos */
export interface PaintSettings {
  /** Hueso que se pinta */
  bone: number;
  mode: "add" | "subtract" | "smooth";
  /** Radio en fracción de la diagonal de la malla */
  radius: number;
  /** Intensidad por pincelada, 0–1 */
  strength: number;
  /** Pintar también el vértice espejo con el hueso par */
  mirror: boolean;
}

/** Pincel de intensidad de las pieles: sube, baja o suaviza un valor 0–1 por vértice */
export interface MaskPaintSettings {
  mode: "add" | "subtract" | "smooth";
  /** Radio en fracción de la diagonal de la malla */
  radius: number;
  /** Cuánto cambia por pincelada, 0–1 */
  strength: number;
}

/** Un trazo del pincel de intensidad: los vértices tocados y su valor nuevo */
export interface MaskStroke {
  vertices: Uint32Array;
  values: Float32Array;
}

/** Un trazo del pincel: filas de influencias (pares hueso, peso) antes y después */
export interface PaintStroke {
  vertices: Uint32Array;
  before: Float32Array;
  after: Float32Array;
}

/** Qué se elige al orientar: el piso, el frente o un punto (origen) */
export type PlacementMode = "floor" | "front" | "point" | "pivotSpin" | "pivotMove" | "band";

/** Franja de una articulación en el visor (Fabricar → Articular), en coordenadas de la malla */
export interface BandOverlay {
  /** Contornos de los dos cortes (el primero de cada corte es el de afuera) */
  rings: [number, number, number][][];
  center: [number, number, number];
  normal: [number, number, number];
  /** La franja no sirve tal como está: se dibuja en rojo */
  issue: boolean;
}

/** Lo elegido con un clic al orientar */
export type PlacementPick =
  | { kind: "candidate"; index: number }
  | { kind: "surface"; point: [number, number, number]; normal: [number, number, number] };

export interface ViewerCallbacks {
  /** Doble clic sobre la malla: el nodo del archivo de ese triángulo */
  onNodePicked?: (node: number) => void;
  /** Clic o recuadro sobre las partes del archivo; `mode` dice cómo se combina con lo elegido */
  onNodesPicked?: (nodes: number[], mode: "set" | "add" | "remove" | "toggle") => void;
  /** Clic o recuadro sobre triángulos sueltos (índices de `MeshData.indices` / 3) */
  onFacesPicked?: (faces: number[], mode: "set" | "add" | "remove" | "toggle") => void;
  onWeightsPainted?: (stroke: PaintStroke) => void;
  /** La luz principal se movió arrastrando con L */
  onLightsChanged?: (lights: LightSettings) => void;
  onFpsUpdate?: (fps: number) => void;
  onPlacementPick?: (pick: PlacementPick) => void;
  /** Clic con `setBrickPicking`: el punto y la normal de la superficie tocada, o `null` si se tocó el vacío */
  onBrickPick?: (hit: { point: [number, number, number]; normal: [number, number, number] } | null) => void;
  /**
   * Articulados: se giró una articulación con su manija; la orientación de la manija en el mundo
   * (x, y, z, w). `done` al soltar
   */
  onArticulatedRotate?: (joint: number, quaternion: [number, number, number, number], done: boolean) => void;
  /** Se soltó la manija de una franja: su centro y dirección nuevos (coordenadas de la malla) */
  onBandMoved?: (index: number, center: [number, number, number], normal: [number, number, number]) => void;
  onBoneSelected?: (index: number) => void;
  onBoneMoved?: (index: number, position: [number, number, number]) => void;
  /** Fin de un movimiento con G: posición inicial y final (para deshacer) */
  onBoneMoveCommitted?: (
    index: number,
    from: [number, number, number],
    to: [number, number, number]
  ) => void;
  /** Texto de ayuda de la operación en curso (null al terminar) */
  onHint?: (text: string | null) => void;
  /** La grilla cambió de escala: texto con el tamaño de celda */
  onGridChanged?: (label: string) => void;
  /** Clic derecho en el visor (sin operación que cancelar): posición en pantalla */
  onContextMenu?: (x: number, y: number) => void;
  /** Radio o intensidad del pincel cambiados con F / Shift+F */
  onPaintSettingsChanged?: (change: Partial<PaintSettings>) => void;
  /** Terminó un trazo del pincel de intensidad (pieles) */
  onMaskPainted?: (stroke: MaskStroke) => void;
  /** Modo animación: se confirmó un giro (R) o desplazamiento (G) de estas articulaciones */
  onPoseEdited?: (joints: number[]) => void;
  /** Cambió la selección de articulaciones (Shift suma, doble clic toma la cadena) */
  onSelectionChanged?: (joints: number[], active: number) => void;
  /** Se eligió un control del rig (`null`: ninguno) */
  onControlSelected?: (id: string | null) => void;
  /** Modo animación: se confirmó un giro o desplazamiento del control */
  onControlPoseEdited?: (id: string) => void;
  /** Un control se está moviendo o girando (para rehacer el IK en vivo), como mucho una vez por cuadro */
  onControlsDragged?: () => void;
  /** Clic en la key de una trayectoria (id de la trayectoria y su cuadro) */
  onPathKeyPressed?: (id: string, frame: number) => void;
  /** Se soltó el gizmo del esqueleto entero: factor de escala o giro (x, y, z, w) alrededor del pivote */
  onSkeletonTransformed?: (change: { scale: number } | { rotation: [number, number, number, number] }) => void;
  /**
   * Se soltó el gizmo del modelo: transformación a aplicar (matriz 4×4 por
   * columnas, como `apply_placement`). La malla queda en la vista previa
   * hasta que llegue la nueva (o `clearObjectPreview` si falla)
   */
  onObjectTransformed?: (matrix: number[], mode: "translate" | "rotate" | "scale") => void;
  /** Texto de la herramienta Medir (null: sin medida) */
  onMeasure?: (text: string | null) => void;
}

/**
 * Aristas de triángulos en blanco translúcido: contrasta con el fondo y con la
 * malla, y en mallas densas no satura la vista como un blanco opaco.
 */
function wireframeMaterial(): THREE.MeshBasicMaterial {
  return new THREE.MeshBasicMaterial({
    color: 0xf8f8f2, // Dracula foreground
    opacity: 0.35,
    transparent: true,
    depthWrite: false,
    wireframe: true,
  });
}

// ═══════════════════════════════════════════════════════════════════════════
// HEATMAP COLORS
// ═══════════════════════════════════════════════════════════════════════════

// Escala clásica de los editores 3D: azul (sin peso) → cian → verde → amarillo → rojo (peso 1)
const HEATMAP_COLORS = [
  new THREE.Color(0x0000ff),
  new THREE.Color(0x00ffff),
  new THREE.Color(0x00ff00),
  new THREE.Color(0xffff00),
  new THREE.Color(0xff0000),
];

function getHeatmapColor(value: number): THREE.Color {
  const clamped = Math.max(0, Math.min(1, value));
  const segment = clamped * (HEATMAP_COLORS.length - 1);
  const index = Math.floor(segment);
  const t = segment - index;

  if (index >= HEATMAP_COLORS.length - 1) {
    return HEATMAP_COLORS[HEATMAP_COLORS.length - 1].clone();
  }

  return HEATMAP_COLORS[index].clone().lerp(HEATMAP_COLORS[index + 1], t);
}

/** Color propio de un hueso (el mismo en la malla y en su octaedro) */
function boneColor(bone: number): THREE.Color {
  return new THREE.Color().setHSL(boneHue(bone), 0.75, 0.55);
}

/** Zona sin influencia en la vista de todos los huesos */
const NO_INFLUENCE = new THREE.Color(0x44475a);

/** Espera al parar la reproducción antes de volver a la malla completa (evita parpadeos) */
const LOD_STOP_DELAY_MS = 300;

/**
 * Color del vértice `v`: con un hueso elegido, el mapa de calor de su peso;
 * con todos (−1), la mezcla de los colores de sus huesos según el peso.
 */
function weightColor(weights: Influence, v: number, bone: number, out: THREE.Color): THREE.Color {
  const k = weights.maxInfluences;
  const base = v * k * 2;
  if (bone >= 0) {
    let w = 0;
    for (let i = 0; i < k; i++) {
      if (weights.weights[base + i * 2] === bone) {
        w = weights.weights[base + i * 2 + 1];
        break;
      }
    }
    return out.copy(getHeatmapColor(w));
  }
  out.setRGB(0, 0, 0);
  let sum = 0;
  const c = new THREE.Color();
  for (let i = 0; i < k; i++) {
    const w = weights.weights[base + i * 2 + 1];
    if (w <= 0) continue;
    sum += w;
    c.copy(boneColor(weights.weights[base + i * 2]));
    out.r += c.r * w;
    out.g += c.g * w;
    out.b += c.b * w;
  }
  const rest = Math.max(0, 1 - sum);
  out.r += NO_INFLUENCE.r * rest;
  out.g += NO_INFLUENCE.g * rest;
  out.b += NO_INFLUENCE.b * rest;
  return out;
}

/**
 * Octaedro de un hueso de largo 1 sobre +Y, con la cintura al 10 % del largo
 * (el hueso "octaédrico" clásico de los editores 3D)
 */
function octahedronGeometry(): THREE.BufferGeometry {
  const w = 0.1;
  const head = [0, 0, 0];
  const tail = [0, 1, 0];
  const ring = [
    [w, w, 0],
    [0, w, -w],
    [-w, w, 0],
    [0, w, w],
  ];
  const positions: number[] = [];
  for (let i = 0; i < 4; i++) {
    const a = ring[i];
    const b = ring[(i + 1) % 4];
    positions.push(...head, ...b, ...a, ...tail, ...a, ...b);
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.Float32BufferAttribute(positions, 3));
  return geometry;
}

/** Estado de una articulación al empezar a transformarla (para seguir o cancelar) */
interface JointStart {
  joint: number;
  /** Giro local de sus huesos */
  rotation?: THREE.Quaternion;
  /** Posición local de sus huesos */
  positions: THREE.Vector3[];
}

/** Formas de hueso en el espacio del segmento (de 0 a 1 en Y) */
function boneShapeGeometries(): Record<"octahedral" | "sphere" | "box", { fill: THREE.BufferGeometry; edges: THREE.BufferGeometry }> {
  const octahedron = octahedronGeometry();
  const sphere = new THREE.SphereGeometry(0.16, 12, 8).translate(0, 0.5, 0);
  const box = new THREE.BoxGeometry(0.16, 1, 0.16).translate(0, 0.5, 0);
  return {
    octahedral: { fill: octahedron, edges: new THREE.EdgesGeometry(octahedron) },
    sphere: { fill: sphere, edges: new THREE.WireframeGeometry(new THREE.SphereGeometry(0.16, 8, 4).translate(0, 0.5, 0)) },
    box: { fill: box, edges: new THREE.EdgesGeometry(box) },
  };
}

/** Líneas de la forma de un control, de radio 1 */
function controlShapeGeometry(shape: RigControl["shape"]): THREE.BufferGeometry {
  const circle = (plane: "xy" | "xz" | "yz") => {
    const points: number[] = [];
    const n = 32;
    for (let i = 0; i < n; i++) {
      for (const k of [i, i + 1]) {
        const a = (k / n) * Math.PI * 2;
        const [c, s] = [Math.cos(a), Math.sin(a)];
        points.push(...(plane === "xy" ? [c, s, 0] : plane === "xz" ? [c, 0, s] : [0, c, s]));
      }
    }
    return points;
  };
  let points: number[];
  if (shape === "circle") points = circle("xz");
  else if (shape === "sphere") points = [...circle("xy"), ...circle("xz"), ...circle("yz")];
  else if (shape === "arrow") {
    points = [0, 0, 0, 0, 2, 0, 0, 2, 0, 0.4, 1.5, 0, 0, 2, 0, -0.4, 1.5, 0, 0, 2, 0, 0, 1.5, 0.4, 0, 2, 0, 0, 1.5, -0.4];
  } else {
    const box = new THREE.EdgesGeometry(new THREE.BoxGeometry(2, 2, 2));
    return box;
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute("position", new THREE.Float32BufferAttribute(points, 3));
  return geometry;
}

// ═══════════════════════════════════════════════════════════════════════════
// VIEWER CLASS
// ═══════════════════════════════════════════════════════════════════════════

/** Texturas ya decodificadas para la vista previa de la piel */
/** Nube de puntos del escáner: posiciones en mm (Y arriba) y color opcional */
export interface PointCloudData {
  count: number;
  /** Cambia con cada edición: la selección solo se conserva en la misma versión */
  version: number;
  positions: Float32Array;
  colors: Uint8Array | null;
  /** Otras tomas a la vista: se dibujan de fondo, en un solo tono, y no se
   *  seleccionan */
  ghost?: Float32Array | null;
}

/** Herramienta de selección sobre la nube */
/** "polygon": cuerda, clic a clic con tramos rectos */
export type CloudSelectTool = "rect" | "lasso" | "polygon" | "brush";

export interface MeshTextures {
  base?: ImageBitmap;
  normal?: ImageBitmap;
}

export class Viewer3D {
  // Core Three.js objects
  private canvas: HTMLCanvasElement;
  private scene: THREE.Scene;
  private camera: THREE.PerspectiveCamera;
  private renderer: THREE.WebGLRenderer;
  private controls: OrbitControls;
  /** Navegación sin tope, cubo de vistas y encuadre (los mismos que en Diseñar) */
  private cameraRig!: CameraRig;

  // Groups
  private meshGroup: THREE.Group;
  private skeletonGroup: THREE.Group;

  // Current objects
  private currentMesh: THREE.Mesh | null = null;
  private currentWireframe: THREE.Mesh | null = null;
  private quadWireframe: THREE.LineSegments | null = null;
  private weightsMesh: THREE.Mesh | null = null;

  // Texturas de la piel (color base y normal), si la malla tiene UV
  private textures: MeshTextures = {};

  // Data
  private meshData: MeshData | null = null;
  private weightsData: WeightsData | null = null;
  private skeletonData: SkeletonData | null = null;
  /** Influencia estimada mientras no hay pesos (se calcula al mostrarla, en el backend) */
  private estimatedInfluence: Influence | null = null;
  /** Hay que (re)calcular la estimación la próxima vez que se muestre */
  private influenceStale = true;
  /** Cálculo en curso (su número: los que llegan de un modelo anterior se botan) */
  private influenceJob = 0;
  private influenceRunning = false;
  /** Recalcular la estimación cuando el esqueleto deja de moverse */
  private influenceTimer: number | null = null;
  /** Octaedros de los huesos: relleno y aristas, por hueso (índice = articulación de la punta) */
  private boneShapes: { bone: number; fill: THREE.Mesh; edges: THREE.LineSegments }[] = [];

  // Pincel de pesos
  private paintSettings: PaintSettings | null = null;
  private paintMirror: { vertex: Uint32Array; bone: Uint32Array } | null = null;
  private paintNeighbors: { offsets: Uint32Array; list: Uint32Array } | null = null;
  private paintGrid: VertexGrid | null = null;
  /** Pincel de intensidad (pieles): opciones, valor por vértice, caras de la zona y trazo en curso */
  private maskPaint: MaskPaintSettings | null = null;
  private skinMask: Float32Array | null = null;
  private maskFaces: Uint32Array = new Uint32Array(0);
  private maskStroke: Set<number> | null = null;
  private maskStrokeMode: MaskPaintSettings["mode"] = "add";
  private maskOverlay: THREE.Mesh | null = null;
  /** Filas originales de los vértices tocados en el trazo en curso */
  private stroke: Map<number, Float32Array> | null = null;
  private lastDab: THREE.Vector3 | null = null;
  /** Modo del trazo en curso (depende de Ctrl/Shift al empezar) */
  private strokeMode: PaintSettings["mode"] = "add";
  private brushCursor: THREE.Mesh | null = null;

  /** Pose de prueba en curso: posiciones y normales de reposo para restaurar */
  /**
   * Vista previa de la pose en la GPU: mientras se arrastra una articulación la
   * malla se deforma con skinning en la tarjeta de video; al quedarse quieta
   * (`settlePose`) se calcula una vez en CPU, que es lo que leen elegir, pintar
   * y medir (PLAN_RENDIMIENTO R9)
   */
  private posePreview: {
    source: THREE.Mesh;
    weights: WeightsData;
    rest: Float32Array;
    mesh: THREE.SkinnedMesh;
    bones: THREE.Bone[];
    /** Lo que se ocultó mientras se ve la vista previa, con su visibilidad de antes */
    hidden: { object: THREE.Object3D; visible: boolean }[] | null;
  } | null = null;
  private poseSettleTimer: number | null = null;
  private pose: {
    positions: Float32Array;
    normals: Float32Array;
    /** Giro de cada articulación girada, relativo a su padre (se encadenan) */
    rotations: Map<number, THREE.Quaternion>;
  } | null = null;

  /**
   * Modo animación: la malla sigue al esqueleto con skinning en GPU. Un
   * `THREE.Bone` por hueso `b`, en la cabeza de su segmento (la posición del
   * padre), igual que el rig exportado; girar la articulación `J` gira los
   * huesos de sus hijos (la raíz, el suyo).
   */
  private animationMode = false;
  /** Última pose pedida: se vuelve a aplicar si el rig se rehace */
  private lastPose: Pose | null = null;
  private rig: {
    root: THREE.Group;
    bones: THREE.Bone[];
    parents: (number | null)[];
    children: number[][];
    /** Posición local de reposo de cada hueso */
    rest: THREE.Vector3[];
    /** Articulación respecto de la cabeza de su segmento (reposo) */
    tip: THREE.Vector3[];
    skeleton: THREE.Skeleton;
    /** Malla con skin; sin modelo (solo esqueleto) el rig son solo los huesos */
    mesh: THREE.SkinnedMesh | null;
    wireframe: THREE.SkinnedMesh | null;
  } | null = null;

  // Settings
  private settings: ViewerSettings = {
    showMesh: true,
    showWireframe: false,
    showSkeleton: true,
    showWeights: false,
    selectedBone: -1,
    showTextures: true,
    xray: false,
    xrayAlpha: 0.35,
    boneDisplay: "octahedral",
  };

  // Materiales del archivo de origen y sus texturas (compartidas entre materiales)
  private sceneMaterials: SceneMaterial[] = [];
  private sceneTextureCache = new Map<ImageBitmap, THREE.Texture>();
  /** Halo de los materiales con glow: su emisión sola, por grupo de la malla (null si ninguno brilla) */
  private glowMaterials: THREE.Material[] | null = null;
  private glowStrength = 0;
  private glowHalo: GlowHalo | null = null;

  // Luces
  private lightRig!: LightRig;
  /** Arrastre de la luz principal (L + clic izquierdo) */
  private lightDrag: { x: number; y: number; azimuth: number; elevation: number } | null = null;
  private sunMarker: THREE.Mesh | null = null;

  // Cuadros bajo demanda y FPS
  private frameCount = 0;
  private fpsTimer: number | null = null;
  /** Cuadros del último segundo (diagnóstico del conector) */
  private lastFps = 0;
  private animationId: number | null = null;
  /** Suelta de una vez los listeners globales en `dispose` */
  private readonly listeners = new AbortController();
  private resizeObserver: ResizeObserver | null = null;
  /** Cuatro vistas: las otras tres (ortográficas); null con la vista única */
  private quad: QuadViews | null = null;
  /** El último clic derecho canceló una operación modal */
  private suppressContextMenu = false;
  /** Dónde se apretó el derecho (sin moverse al soltar: menú) */
  private rightDown: { x: number; y: number } | null = null;

  // Callbacks
  private callbacks: ViewerCallbacks = {};

  // Orientación: planos candidatos a piso o clic sobre la superficie
  private raycaster: THREE.Raycaster;
  private mouse: THREE.Vector2;
  private placementMode: PlacementMode | null = null;
  private placementGroup = new THREE.Group();
  /** Puntos marcados por la verificación de impresión (paredes finas); siguen a la malla */
  private printMarkers: THREE.Object3D | null = null;
  /** Recuadros de los planos de corte de Fabricar; siguen a la malla */
  private cutPlanes: THREE.Group | null = null;
  /** Franjas de las articulaciones y la manija de la elegida */
  private bandGroup: THREE.Group | null = null;
  private bandGizmo: { object: THREE.Group; controls: TransformControls; index: number } | null = null;
  /** Articulados: las piezas sueltas que se mueven (el modelo se oculta mientras están) y la manija */
  private articGroup: THREE.Group | null = null;
  private articMeshes: THREE.Mesh[] = [];
  private articGizmo: { object: THREE.Group; controls: TransformControls; joint: number } | null = null;
  /** Vista previa del gcode laminado (oculta el modelo mientras se ve) */
  private gcodeView: GcodeView | null = null;
  private gcodeData: GcodePreview | null = null;
  private gcodeHid: { mesh: boolean } | null = null;
  /** Vista previa de resina (pieza elevada con soportes); oculta el modelo mientras se ve */
  private resinView: ResinView | null = null;
  private resinData: ResinViewData | null = null;
  private resinHid: { mesh: boolean } | null = null;
  /** Puntos de soporte a dibujar y quién recibe los clics al editarlos */
  private resinPoints: { points: SupportPoint[]; skipped: number[]; zones: SupportZone[]; drains: [number, number, number][]; drainRadius: number } = {
    points: [],
    skipped: [],
    zones: [],
    drains: [],
    drainRadius: 1.5,
  };
  private resinTool: ResinTool = "points";
  private resinEditor: ((e: PointEdit) => void) | null = null;
  /** Dónde se apretó el botón (para no tomar un arrastre como clic) */
  private resinDown = { x: 0, y: 0 };
  /** Cama de la impresora (Fabricar): tamaño en mm y su dibujo bajo el modelo */
  private printBed: { size: [number, number, number]; group: THREE.Group } | null = null;
  /** La grilla pedida por el usuario (se esconde sola con la cama o el gcode) */
  private gridWanted = true;
  private placementPlanes: THREE.Mesh[] = [];
  private hoveredPlane = -1;

  // Bone editing
  private boneSpheres: THREE.Mesh[] = [];
  private boneEditMode = false;
  private transformControls: TransformControls | null = null;
  private selectedBoneIndex = -1;
  private activeTool = "select";
  /** Asa del gizmo del esqueleto entero (herramienta Escalar, o Rotar sin pesos) */
  private skeletonPivot = new THREE.Object3D();
  /** Posiciones de las articulaciones al empezar a arrastrar ese gizmo */
  private pivotDragStart: THREE.Vector3[] | null = null;
  /** Las herramientas actúan sobre el modelo entero (no sobre el esqueleto) */
  private objectTools = false;
  /** Pivote del gizmo del modelo: la malla lo sigue como vista previa */
  private objectPivot = new THREE.Object3D();
  private objectDragStart: THREE.Matrix4 | null = null;
  /** Centros del gizmo elegidos por el usuario (`null`: el automático) */
  private pivotSpin: THREE.Vector3 | null = null;
  private pivotMove: THREE.Vector3 | null = null;
  /** Tras soltar el gizmo del modelo, la malla nueva llega sin mover la cámara */
  private keepCamera = false;
  /** Pose recién traída de Diseñar: la próxima malla que llegue la conserva (no reencuadra) */
  private pendingPose: { pose: CameraPose; until: number } | null = null;
  /** Pivote del gizmo de pose en la animación (el rig gira huesos, no esferas) */
  private posePivot = new THREE.Object3D();
  private poseDragStart: {
    joint: number;
    joints: JointStart[];
    pivot: THREE.Vector3;
    pivotRotation: THREE.Quaternion;
  } | null = null;

  /** Nube de puntos del escáner, su selección (1 = elegido) y colores de base */
  private cloud: {
    points: THREE.Points;
    count: number;
    version: number;
    base: Uint8Array;
    selected: Uint8Array;
  } | null = null;
  /** Las demás tomas, de fondo */
  private cloudGhost: THREE.Points | null = null;
  private cloudGroup = new THREE.Group();
  /** Objetos de la escena que no están activos: en gris translúcido, no se eligen */
  private ghostGroup = new THREE.Group();
  /** Vista previa de un remallado en alambre (ver `setPreviewOverlay`) */
  private previewOverlay: THREE.Mesh | THREE.LineSegments | null = null;
  /** Con la nube a la vista se ocultan el modelo y el esqueleto */
  private cloudFocus = false;
  private cloudPointSize = 2;
  private cloudTool: CloudSelectTool | null = null;
  private cloudBrushPx = 30;
  private cloudVisibleOnly = true;
  /** Recorte por caja o plano: el objeto con el gizmo y qué lado se toma */
  private cloudClip: { shape: "box" | "plane"; object: THREE.Group; controls: TransformControls; invert: boolean } | null = null;
  /** Alineación a mano: parejas de puntos (mm de la nube) marcadas en la toma activa y en las demás */
  private cloudPairs: { on: boolean; from: [number, number, number][]; to: [number, number, number][]; markers: THREE.Points[] } = {
    on: false,
    from: [],
    to: [],
    markers: [],
  };
  private cloudPairListener: ((from: number, to: number) => void) | null = null;
  /** Selección en curso: modo, trazo en px del lienzo y proyección de la nube */
  private cloudDrag: {
    mode: "set" | "add" | "remove";
    path: [number, number][];
    screen: Float32Array;
    /** Rejilla de la proyección para el pincel (se arma en el primer tramo) */
    grid?: ScreenGrid;
  } | null = null;
  /** Cuerda en curso: vértices en px del lienzo, cursor y último clic */
  private cloudPolygon: {
    mode: "set" | "add" | "remove";
    points: [number, number][];
    cursor: [number, number] | null;
    lastClick: number;
  } | null = null;
  private cloudOverlay: SVGSVGElement | null = null;
  private cloudListener: ((count: number) => void) | null = null;

  /** Herramienta Medir: puntos elegidos (0 a 2) y su dibujo */
  private measurePoints: THREE.Vector3[] = [];
  private measureGroup = new THREE.Group();

  // Gestos de Blender
  private keysDown = new Set<string>();
  private lastPointer = { x: 0, y: 0 };
  private modal: {
    kind: "grab" | "rotate" | "radius" | "strength";
    bone: number;
    mouse: { x: number; y: number };
    /** Posición inicial de la articulación, en coordenadas de mundo */
    start: THREE.Vector3;
    axis: "x" | "y" | "z" | null;
    /** Ejes de la restricción: los del modelo o los de la articulación (segunda pulsación) */
    axisSpace: "global" | "local";
    /** Valor tecleado: grados al girar, unidades al mover */
    numeric: string;
    /** Radio o intensidad inicial del pincel */
    value: number;
    /** Modo animación: giro y posiciones locales de cada articulación al empezar */
    joints?: JointStart[];
    /** Modo animación: el control que se transforma, como estaba al empezar */
    control?: { id: string; rotation: THREE.Quaternion; translation: THREE.Vector3 };
    /** IK automático: la cadena de la base a la punta que se arrastra */
    ikChain?: number[];
    /** Se confirma al soltar el botón (arrastre desde una trayectoria) */
    release?: boolean;
    /** Pose de prueba: giro de la articulación al empezar (acumulado y propio) */
    poseStart?: { world: THREE.Quaternion; local: THREE.Quaternion | null };
  } | null = null;
  /** Lo que el rig agrega al esqueleto (colores, formas, bloqueos, ejes, controles) */
  private rigDisplay: RigDisplay | null = null;
  /** IK automático al arrastrar con G */
  private autoIk = { enabled: false, toRoot: false };
  /** Rango de giro de una articulación dibujado en 3D: cono (rótula) o abanico (bisagra) */
  private limitGizmo: { joint: number; group: THREE.Group } | null = null;
  private dragFrame: number | null = null;
  /** Articulaciones seleccionadas; la activa es `selectedBoneIndex` */
  private selectedSet = new Set<number>();
  /** Último clic en una articulación (doble clic toma la cadena) */
  private lastJointClick = { joint: -1, time: 0 };
  private transformSpace: TransformSpace = "global";
  /** Controles del rig, dibujados en el espacio del modelo */
  private controlsGroup = new THREE.Group();
  private controlObjects: { control: RigControl; object: THREE.Group }[] = [];
  private selectedControl: string | null = null;
  /** Pose de los controles respecto de su reposo */
  private controlPoses = new Map<string, { rotation: THREE.Quaternion; translation: THREE.Vector3 }>();
  /** Control que se arrastra con el gizmo, como estaba al empezar */
  private controlDragStart: string | null = null;
  /** Ejes locales de la articulación activa */
  private axesHelper: THREE.LineSegments | null = null;
  /** Geometrías de las formas de hueso (cuerpo y aristas) */
  private shapeGeometry: Record<"octahedral" | "sphere" | "box", { fill: THREE.BufferGeometry; edges: THREE.BufferGeometry }> | null = null;
  private pendingMove: { bone: number; position: [number, number, number] } | null = null;
  private moveFrame: number | null = null;
  private hintTimer: number | null = null;
  /** Grilla del piso: líneas menores, mayores (cada 10) y ejes X/Z */
  private grid = new THREE.Group();
  private gridUnits: GridUnits = { metersPerUnit: 1, unitMeters: 1, unitLabel: "m" };

  constructor(canvas: HTMLCanvasElement) {
    this.canvas = canvas;

    // Se dibuja solo cuando algo cambia (quieto no gasta CPU): todo cambio
    // pasa por un método del visor, sea de la API o de un evento, y cada
    // método pide un cuadro al terminar. La cámara lo pide al moverse
    const self = this as unknown as Record<string, unknown>;
    for (const name of Object.getOwnPropertyNames(Viewer3D.prototype)) {
      const method = Object.getOwnPropertyDescriptor(Viewer3D.prototype, name)?.value;
      if (name === "constructor" || name === "requestRender" || name === "dispose") continue;
      if (typeof method !== "function") continue;
      self[name] = (...args: unknown[]) => {
        const result = method.apply(this, args);
        this.requestRender();
        return result;
      };
    }

    // Fondo y grilla salen del tema (styles/app.css)
    this.scene = new THREE.Scene();
    this.scene.background = new THREE.Color(themeHex("viewport"));
    window.addEventListener(THEME_EVENT, () => this.applyTheme(), { signal: this.listeners.signal });

    // Camera
    const aspect = canvas.clientWidth / canvas.clientHeight;
    this.camera = new THREE.PerspectiveCamera(45, aspect, 0.01, 1000);
    this.camera.position.set(2, 1.5, 2);

    // Renderer
    // Con la aceleración GPU (opción experimental), el dibujador nuevo de three
    this.renderer = createViewRenderer({ canvas: this.canvas, antialias: true }, () => this.requestRender());
    configureRenderer(this.renderer);
    this.fullRatio = this.renderer.getPixelRatio();
    this.renderer.setSize(canvas.clientWidth, canvas.clientHeight);

    // Controls
    this.controls = new OrbitControls(this.camera, this.canvas);
    this.controls.enableDamping = true;
    this.controls.dampingFactor = 0.05;
    this.controls.target.set(0, 0.5, 0);
    this.controls.update();
    // También durante la amortiguación, tras soltar el botón
    this.controls.addEventListener("change", () => {
      this.markMotion();
      this.requestRender();
    });
    this.cameraRig = new CameraRig(this.camera, this.controls, this.canvas, () => this.requestRender());

    // Groups
    this.meshGroup = new THREE.Group();
    this.skeletonGroup = new THREE.Group();
    this.scene.add(this.meshGroup);
    this.meshGroup.add(this.controlsGroup);
    this.scene.add(this.placementGroup);
    this.scene.add(this.skeletonGroup);
    this.scene.add(this.measureGroup);
    this.scene.add(this.cloudGroup);
    this.scene.add(this.ghostGroup);

    // Grid - Dracula style
    this.scene.add(this.grid);
    this.rebuildGrid();

    // Lights
    this.setupLights();

    // Raycaster
    this.raycaster = new THREE.Raycaster();
    // Solo lo leen las mallas con BVH (meshBvh.ts): devuelven el impacto más cercano sin juntar todos
    this.raycaster.firstHitOnly = true;
    this.mouse = new THREE.Vector2();

    // Event listeners
    this.setupEventListeners();

    this.fpsTimer = window.setInterval(() => {
      this.callbacks.onFpsUpdate?.(this.frameCount);
      this.lastFps = this.frameCount;
      this.frameCount = 0;
    }, 1000);
    this.requestRender();
  }

  private setupLights(): void {
    this.lightRig = new LightRig(this.scene, this.camera, this.renderer, () => this.requestRender());
    this.placeLights();
  }

  /** Cambia las luces */
  setLights(lights: LightSettings): void {
    this.lightRig.set(lights);
    this.placeLights();
  }

  /** Luces actuales */
  getLights(): LightSettings {
    return this.lightRig.get();
  }

  /** Ubica las luces alrededor del modelo */
  private placeLights(): void {
    const radius = this.currentMesh
      ? Math.max(new THREE.Box3().setFromObject(this.currentMesh).getSize(new THREE.Vector3()).length(), 1e-3)
      : 5;
    this.lightRig.place(this.controls.target, radius);
    if (this.sunMarker) {
      this.sunMarker.position.copy(this.lightRig.key.position);
      this.sunMarker.scale.setScalar(radius * 0.03);
    }
  }

  /** L + arrastrar: gira la luz principal alrededor del modelo */
  private onLightDown(event: PointerEvent): void {
    const l = this.lightRig.get();
    this.lightDrag = { x: event.clientX, y: event.clientY, azimuth: l.azimuth, elevation: l.elevation };
    this.controls.enabled = false;
    if (!this.sunMarker) {
      this.sunMarker = new THREE.Mesh(
        new THREE.SphereGeometry(1, 16, 12),
        new THREE.MeshBasicMaterial({ color: 0xf1fa8c, depthTest: false })
      );
      this.sunMarker.renderOrder = 3;
      this.scene.add(this.sunMarker);
    }
    this.sunMarker.visible = true;
    this.placeLights();
  }

  private onLightMove(event: PointerEvent): void {
    const drag = this.lightDrag;
    if (!drag) return;
    const azimuth = drag.azimuth - (event.clientX - drag.x) * 0.4;
    const elevation = THREE.MathUtils.clamp(drag.elevation + (event.clientY - drag.y) * 0.4, -10, 89);
    this.lightRig.set({ ...this.lightRig.get(), azimuth: ((azimuth % 360) + 540) % 360 - 180, elevation });
    this.placeLights();
    this.callbacks.onLightsChanged?.(this.getLights());
  }

  private onLightUp(): void {
    if (!this.lightDrag) return;
    this.lightDrag = null;
    this.controls.enabled = true;
    if (this.sunMarker) this.sunMarker.visible = false;
  }

  private setupEventListeners(): void {
    // Resize
    this.resizeObserver = new ResizeObserver(() => this.onResize());
    this.resizeObserver.observe(this.canvas.parentElement!);
    const signal = this.listeners.signal;

    // Mouse events for ground selection
    this.canvas.addEventListener("pointerdown", (e) => {
      this.resinDown = { x: e.clientX, y: e.clientY };
    }, { signal });
    this.canvas.addEventListener("click", (e) => {
      if (!this.onResinClick(e)) this.onCanvasClick(e);
    }, { signal });
    this.canvas.addEventListener("mousemove", (e) => this.onCanvasMouseMove(e), { signal });
    this.canvas.addEventListener("dblclick", (e) => this.onCanvasDoubleClick(e), { signal });

    // Navegación como Blender: antes que OrbitControls (fase de captura),
    // se decide qué hace cada botón según los modificadores
    window.addEventListener("pointerdown", (e) => {
      if (e.target !== this.canvas) return;
      // El cubo de orientación va primero: ni la cámara ni la selección ven el clic
      if (e.button === 0 && !this.modal && this.onViewCubeDown(e)) {
        e.preventDefault();
        e.stopImmediatePropagation();
        return;
      }
      this.configureNavigation(e);
    }, { capture: true, signal });
    // El menú va al soltar el derecho sin arrastrar (arrastrando desplaza la
    // vista, como en Diseñar); el evento del navegador llega al apretar
    this.canvas.addEventListener("contextmenu", (e) => e.preventDefault(), { signal });
    this.canvas.addEventListener("pointerup", (e) => {
      if (e.button !== 2) return;
      const down = this.rightDown;
      this.rightDown = null;
      // El clic derecho que canceló G/R/F no abre el menú
      if (this.suppressContextMenu) {
        this.suppressContextMenu = false;
        return;
      }
      if (down && Math.hypot(e.clientX - down.x, e.clientY - down.y) <= 4) this.callbacks.onContextMenu?.(e.clientX, e.clientY);
    }, { signal });
    window.addEventListener("wheel", (e) => {
      if (e.target === this.canvas) this.onTrackpadWheel(e);
    }, { capture: true, passive: false, signal });

    // Clic: modal, luz, pincel, gizmo o selección (en ese orden)
    this.canvas.addEventListener("pointerdown", (e) => this.onPointerDown(e), { signal });
    window.addEventListener("pointermove", (e) => this.onPointerMove(e), { signal });
    window.addEventListener("pointerup", (e) => {
      this.onNodeUp(e);
      this.onCloudUp();
      this.onLightUp();
      this.finishStroke();
      this.finishMaskStroke();
      if (this.modal?.release) this.confirmModal();
    }, { signal });

    // Cuerda en curso: Enter cierra, Esc cancela, Retroceso quita el último punto
    window.addEventListener("keydown", (e) => this.onPolygonKey(e), { capture: true, signal });
    // Teclas mientras hay una operación modal (G, R, F…): antes que los atajos
    window.addEventListener("keydown", (e) => this.onModalKey(e), { capture: true, signal });
    window.addEventListener("keydown", (e) => {
      this.keysDown.add(e.key.toLowerCase());
      this.updateGizmoSnap();
    }, { signal });
    window.addEventListener("keyup", (e) => {
      this.keysDown.delete(e.key.toLowerCase());
      this.updateGizmoSnap();
    }, { signal });
    window.addEventListener("blur", () => {
      this.keysDown.clear();
      this.updateGizmoSnap();
    }, { signal });
  }

  /** Ajuste al mover con el gizmo: a las celdas de la grilla o al vértice más cercano */
  private gizmoSnap: "off" | "grid" | "vertex" = "off";
  private gridStepScene = 0;

  setGizmoSnap(mode: "off" | "grid" | "vertex"): void {
    this.gizmoSnap = mode;
    this.applyTranslationSnap();
  }

  private applyTranslationSnap(): void {
    const snap = this.gizmoSnap === "grid" && this.gridStepScene > 0 ? this.gridStepScene : null;
    if (this.transformControls && this.transformControls.translationSnap !== snap) this.transformControls.setTranslationSnap(snap);
  }

  /**
   * Con el ajuste a vértices, lo que se arrastra (articulación, esqueleto, control) salta al vértice
   * de la malla más cercano si está a menos del 3 % del tamaño del modelo; el modelo entero se
   * ajusta a los vértices de los otros objetos. Busca por distancia en 3D (sin proyectar).
   */
  private snapToVertex(object: THREE.Object3D): void {
    if (this.gizmoSnap !== "vertex") return;
    const wholeObject = object === this.objectPivot;
    const sources = wholeObject ? (this.ghostGroup.children as THREE.Mesh[]) : this.currentMesh ? [this.currentMesh] : [];
    if (sources.length === 0) return;
    const world = object.getWorldPosition(new THREE.Vector3());
    const mesh0 = this.currentMesh ?? sources[0];
    const diag = new THREE.Box3().setFromObject(mesh0).getSize(new THREE.Vector3()).length();
    const limit2 = (0.03 * diag) ** 2;
    let best: THREE.Vector3 | null = null;
    let bestD = limit2;
    const p = new THREE.Vector3();
    // El modelo propio: con la rejilla del pincel, en sus coordenadas (sin recorrer la malla)
    const own = this.currentMesh;
    if (!wholeObject && own && this.meshData && own.geometry.getAttribute("position")?.array === this.meshData.positions) {
      own.updateWorldMatrix(true, false);
      const local = own.worldToLocal(world.clone());
      // El radio en coordenadas de la malla, con la escala más chica (no se escapa ninguno)
      const scale = new THREE.Vector3();
      own.matrixWorld.decompose(new THREE.Vector3(), new THREE.Quaternion(), scale);
      const minScale = Math.max(Math.min(Math.abs(scale.x), Math.abs(scale.y), Math.abs(scale.z)), 1e-12);
      const near = this.brushGrid().within(local.x, local.y, local.z, Math.sqrt(limit2) / minScale);
      const positions = this.meshData.positions;
      for (const v of near.vertices) {
        p.set(positions[3 * v], positions[3 * v + 1], positions[3 * v + 2]).applyMatrix4(own.matrixWorld);
        const d = p.distanceToSquared(world);
        if (d < bestD) {
          bestD = d;
          best = (best ?? new THREE.Vector3()).copy(p);
        }
      }
      if (best) {
        object.parent?.updateWorldMatrix(true, false);
        object.position.copy(object.parent ? object.parent.worldToLocal(best) : best);
      }
      return;
    }
    for (const mesh of sources) {
      const attr = mesh.geometry?.getAttribute?.("position");
      if (!attr) continue;
      mesh.updateWorldMatrix(true, false);
      const stride = Math.max(1, Math.ceil(attr.count / 300_000));
      for (let i = 0; i < attr.count; i += stride) {
        p.fromBufferAttribute(attr, i).applyMatrix4(mesh.matrixWorld);
        const d = p.distanceToSquared(world);
        if (d < bestD) {
          bestD = d;
          best = (best ?? new THREE.Vector3()).copy(p);
        }
      }
    }
    if (!best) return;
    // De mundo a lo local del padre del objeto
    object.parent?.updateWorldMatrix(true, false);
    object.position.copy(object.parent ? object.parent.worldToLocal(best) : best);
  }

  /** Con Ctrl el gizmo gira de a 5° (Ctrl+Shift, 15°) */
  private updateGizmoSnap(): void {
    const controls = this.transformControls;
    if (!controls) return;
    const snap = this.keysDown.has("control") ? THREE.MathUtils.degToRad(this.keysDown.has("shift") ? 15 : 5) : null;
    if (controls.rotationSnap !== snap) controls.setRotationSnap(snap);

  }

  // ═══════════════════════════════════════════════════════════════════════════
  // GESTOS DE BLENDER
  // ═══════════════════════════════════════════════════════════════════════════

  /**
   * Botón central orbita (Shift desplaza, Ctrl hace zoom); sin botón
   * central, lo mismo con Alt + izquierdo. El izquierdo solo no mueve la
   * cámara: selecciona, pinta o confirma.
   */
  private configureNavigation(e: PointerEvent): void {
    // Girar y desplazar van por `nav` (sin tope en los polos); Ctrl hace zoom
    // con OrbitControls
    const dolly = (e.ctrlKey || e.metaKey) && !e.shiftKey;
    const button = e.button === 1 || (e.button === 0 && e.altKey && !this.modal);
    if (button && !dolly && this.controls.enabled) this.cameraRig.nav.start(e, e.shiftKey ? "pan" : "rotate");
    // El derecho arrastrando desplaza (sin bloquear el puntero: soltado quieto abre el menú)
    if (e.button === 2 && !this.modal) {
      this.rightDown = { x: e.clientX, y: e.clientY };
      if (this.controls.enabled) this.cameraRig.nav.start(e, "pan", false);
    }
    const none = null as unknown as THREE.MOUSE;
    this.controls.mouseButtons = {
      LEFT: e.altKey && !this.modal && dolly ? THREE.MOUSE.DOLLY : none,
      MIDDLE: dolly ? THREE.MOUSE.DOLLY : none,
      RIGHT: none,
    };
  }

  /**
   * Modo notebook: la rueda gira (Shift desplaza) en vez de acercar. Ctrl y el
   * gesto de pellizco (que llega como Ctrl + rueda) siguen haciendo zoom.
   */
  private onTrackpadWheel(e: WheelEvent): void {
    if (this.settings.trackpadNavigation) this.cameraRig.trackpadWheel(e);
  }

  /** Clic en el cubo: la cámara va a la vista de esa cara, arista o vértice */
  private onViewCubeDown(e: PointerEvent): boolean {
    return this.cameraRig.cubeDown(e.clientX, e.clientY);
  }

  /** Lleva la cámara (con un giro corto) a mirar desde `dir` hacia el centro de la vista */
  lookFrom(direction: Vec3): void {
    this.cameraRig.lookFrom(new THREE.Vector3(...direction));
  }

  private updateViewCubeHover(e: PointerEvent): void {
    this.cameraRig.cubeHover(e.clientX, e.clientY, e.target === this.canvas && !this.modal && e.buttons === 0);
  }

  private onPointerDown(e: PointerEvent): void {
    this.lastPointer = { x: e.clientX, y: e.clientY };
    if (this.modal) {
      if (e.button === 0) this.confirmModal();
      else if (e.button === 2) {
        this.cancelModal();
        this.suppressContextMenu = true;
      }
      return;
    }
    if (e.button !== 0 || e.altKey) return;
    if (this.keysDown.has("l")) {
      this.onLightDown(e);
      return;
    }
    if (this.cloudPairs.on && this.cloud && this.cloudFocus) {
      this.onCloudPairDown(e);
      return;
    }
    if (this.cloudTool && this.cloud && this.cloudFocus) {
      this.onCloudDown(e);
      return;
    }
    if (this.paintSettings) {
      this.onPaintDown(e);
      return;
    }
    if (this.maskPaint) {
      this.onMaskDown(e);
      return;
    }
    if (this.placementMode) return;
    if (this.activeTool === "measure") {
      this.onMeasureDown(e);
      return;
    }
    // Sobre el gizmo de las herramientas, lo maneja el gizmo
    if (this.transformControls?.dragging || this.transformControls?.axis) return;
    if (this.bandGizmo?.controls.dragging || this.bandGizmo?.controls.axis) return;
    if (this.articGizmo?.controls.dragging || this.articGizmo?.controls.axis) return;
    // Triángulos sueltos: clic elige uno y arrastrar dibuja un recuadro
    if (this.facePicking && this.callbacks.onFacesPicked && this.activeTool === "select" && this.pickJoint(e) < 0) {
      this.nodeDrag = { start: this.canvasPoint(e), current: this.canvasPoint(e), moved: false };
      return;
    }
    // Partes del archivo: clic las elige y arrastrar dibuja un recuadro
    if (this.nodePicking && this.callbacks.onNodesPicked && this.activeTool === "select" && this.pickJoint(e) < 0) {
      this.nodeDrag = { start: this.canvasPoint(e), current: this.canvasPoint(e), moved: false };
      return;
    }
    // Una key de una trayectoria: la app va a ese cuadro y empieza a arrastrarla
    const pathKey = this.pickPathKey(e);
    if (pathKey) {
      this.callbacks.onPathKeyPressed?.(pathKey.id, pathKey.frame);
      return;
    }
    // Un control se elige por su contorno; adentro de él manda la articulación
    const picked = this.pickControl(e);
    const control = picked && (picked.onOutline || this.pickJoint(e) < 0) ? picked.id : null;
    if (control) {
      if (control !== this.selectedControl) {
        this.selectBone(-1);
        this.selectControl(control);
        this.callbacks.onBoneSelected?.(-1);
        this.callbacks.onSelectionChanged?.([], -1);
        this.callbacks.onControlSelected?.(control);
      }
      return;
    }
    if (this.selectedControl) {
      this.selectControl(null);
      this.callbacks.onControlSelected?.(null);
    }
    const joint = this.pickJoint(e);
    const now = performance.now();
    const double = joint >= 0 && joint === this.lastJointClick.joint && now - this.lastJointClick.time < 350;
    this.lastJointClick = { joint, time: now };
    const before = [...this.selectedSet].join();
    const beforeActive = this.selectedBoneIndex;
    let active = joint;
    let set: Set<number>;
    if (double && this.skeletonData) {
      // Doble clic: la cadena sin ramificar que la contiene
      const bones = this.skeletonData.bones;
      const children = bones.map((_, j) => bones.flatMap((b, i) => (b.parent === j ? [i] : [])));
      const chain = chainAround(bones, children, joint).filter((j) => this.isSelectable(j));
      set = new Set(e.shiftKey ? [...this.selectedSet, ...chain] : chain);
    } else if (e.shiftKey && joint >= 0) {
      set = new Set(this.selectedSet);
      if (set.has(joint) && this.selectedBoneIndex === joint) {
        set.delete(joint);
        active = [...set].pop() ?? -1;
      } else {
        set.add(joint);
      }
    } else {
      set = new Set(joint >= 0 ? [joint] : []);
    }
    if (e.shiftKey && joint < 0) return;
    if ([...set].join() === before && active === beforeActive) return;
    this.setSelection([...set], active);
    this.callbacks.onBoneSelected?.(active);
    this.callbacks.onSelectionChanged?.([...set], active);
  }

  /** Se puede elegir con el clic: visible y no bloqueada */
  private isSelectable(joint: number): boolean {
    const d = this.rigDisplay;
    return !d || (!d.hidden[joint] && !d.locked[joint]);
  }

  private isJointHidden(joint: number): boolean {
    return this.rigDisplay?.hidden[joint] === true;
  }

  /**
   * Control bajo el cursor: cerca de su contorno (a 8 px del radio dibujado)
   * o, si no, dentro de su dibujo. `onOutline` dice cuál de las dos.
   */
  private pickControl(e: PointerEvent): { id: string; onOutline: boolean } | null {
    if (!this.settings.showSkeleton || this.controlObjects.length === 0) return null;
    const rect = this.canvas.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const toScreen = (p: THREE.Vector3) => {
      const q = p.clone().project(this.camera);
      return q.z > 1 ? null : { x: ((q.x + 1) / 2) * rect.width, y: ((1 - q.y) / 2) * rect.height };
    };
    let best: { id: string; onOutline: boolean } | null = null;
    let bestScore = Infinity;
    for (const { control, object } of this.controlObjects) {
      const center = object.getWorldPosition(new THREE.Vector3());
      const c = toScreen(center);
      if (!c) continue;
      const edge = toScreen(center.clone().add(this.camera.up.clone().multiplyScalar(control.size)));
      const radius = edge ? Math.hypot(edge.x - c.x, edge.y - c.y) : 0;
      const d = Math.hypot(c.x - mx, c.y - my);
      const fromOutline = Math.abs(d - radius);
      const onOutline = fromOutline < 8;
      if (!onOutline && d > Math.max(16, radius)) continue;
      // El contorno cercano gana; si no, el centro más cercano
      const score = onOutline ? fromOutline : 100 + d;
      if (score < bestScore) {
        bestScore = score;
        best = { id: control.id, onOutline };
      }
    }
    return best;
  }

  private onPointerMove(e: PointerEvent): void {
    this.updateViewCubeHover(e);
    if (e.target === this.canvas || this.modal) this.lastPointer = { x: e.clientX, y: e.clientY };
    if (this.modal) {
      this.modalMove(e.clientX, e.clientY);
      return;
    }
    this.onLightMove(e);
    this.onCloudMove(e);
    this.onNodeMove(e);
    if (e.target === this.canvas) {
      this.onPaintMove(e);
      this.onMaskMove(e);
    }
  }

  /**
   * Articulación a menos de 16 px del cursor en pantalla; si no hay, el hueso
   * (segmento padre → articulación) a menos de 10 px, que se elige por su
   * articulación hija: es la que lleva sus pesos. -1 si ninguno.
   */
  private pickJoint(e: PointerEvent): number {
    if (!this.settings.showSkeleton || this.boneSpheres.length === 0) return -1;
    const rect = this.canvas.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    const p = new THREE.Vector3();
    const screen = this.boneSpheres.map((sphere) => {
      sphere.getWorldPosition(p).project(this.camera);
      return p.z > 1 ? null : { x: ((p.x + 1) / 2) * rect.width, y: ((1 - p.y) / 2) * rect.height };
    });
    let best = -1;
    let bestDistance = 16;
    screen.forEach((s, i) => {
      if (!s || !this.isSelectable(i)) return;
      const d = Math.hypot(s.x - mx, s.y - my);
      if (d < bestDistance) {
        bestDistance = d;
        best = i;
      }
    });
    if (best >= 0 || !this.skeletonData) return best;

    bestDistance = 10;
    for (const [parent, child] of this.skeletonData.edges) {
      const a = screen[parent];
      const b = screen[child];
      if (!a || !b || !this.isSelectable(child)) continue;

      const dx = b.x - a.x;
      const dy = b.y - a.y;
      const len2 = dx * dx + dy * dy;
      const t = len2 > 0 ? Math.max(0, Math.min(1, ((mx - a.x) * dx + (my - a.y) * dy) / len2)) : 0;
      const d = Math.hypot(a.x + t * dx - mx, a.y + t * dy - my);
      if (d < bestDistance) {
        bestDistance = d;
        best = child;
      }
    }
    return best;
  }

  /**
   * Empieza una operación modal como en Blender: "grab" (G) mueve la
   * articulación seleccionada, "rotate" (R) la gira como pose de prueba,
   * "radius" (F) y "strength" (Shift+F) ajustan el pincel. En la animación
   * actúan sobre todas las articulaciones seleccionadas, o sobre el control
   * elegido. Devuelve `false` si no se puede (sin selección, sin pesos…).
   */
  startModal(kind: "grab" | "rotate" | "radius" | "strength"): boolean {
    if (this.modal) return false;
    const rig = this.rig;
    const base = { kind, mouse: { ...this.lastPointer }, axis: null, axisSpace: "global" as const, numeric: "" };
    const control = rig && this.selectedControl ? this.controlObjects.find((c) => c.control.id === this.selectedControl) : undefined;
    if ((kind === "grab" || kind === "rotate") && control) {
      const pose = this.controlPose(control.control.id);
      this.modal = {
        ...base,
        bone: -1,
        start: control.object.getWorldPosition(new THREE.Vector3()),
        value: 0,
        control: { id: control.control.id, rotation: pose.rotation.clone(), translation: pose.translation.clone() },
      };
      this.controls.enabled = false;
      this.transformControls?.detach();
      this.showModalHint();
      return true;
    }
    const bone = this.selectedBoneIndex;
    if ((kind === "grab" || kind === "rotate") && (bone < 0 || !this.boneSpheres[bone])) {
      this.flashHint(tr("Selecciona una articulación (clic izquierdo cerca de ella)"));
      return false;
    }
    // IK automático: G arrastra la punta y la cadena la sigue
    if (rig && kind === "grab" && this.autoIk.enabled && this.isSelectable(bone)) {
      const chain = this.autoIkChain(bone);
      if (chain.length >= 2) {
        this.modal = {
          ...base,
          bone,
          start: this.boneSpheres[bone].getWorldPosition(new THREE.Vector3()),
          value: 0,
          joints: chain.slice(0, -1).map((j) => this.jointStart(j)),
          ikChain: chain,
        };
        this.controls.enabled = false;
        this.transformControls?.detach();
        this.showModalHint();
        return true;
      }
    }
    if (kind === "rotate" && !this.canPose()) {
      this.flashHint(tr("Calcula los pesos para probar poses con R"));
      return false;
    }
    if (rig && kind === "grab" && this.posableSelection().filter((j) => this.canTranslate(j)).length === 0) {
      this.flashHint(
        this.jointBones(bone).length === 0
          ? tr("Esta articulación es una punta: no se desplaza")
          : tr("El desplazamiento de este hueso está bloqueado")
      );
      return false;
    }
    if (rig && kind === "rotate" && this.posableSelection().every((j) => this.jointBones(j).length === 0)) {
      this.flashHint(tr("Esta articulación es una punta: no tiene nada que girar"));
      return false;
    }
    if ((kind === "radius" || kind === "strength") && !this.paintSettings) return false;
    const start = bone >= 0 && this.boneSpheres[bone] ? this.boneSpheres[bone].getWorldPosition(new THREE.Vector3()) : new THREE.Vector3();
    this.modal = {
      ...base,
      bone,
      start,
      value: kind === "radius" ? this.paintSettings!.radius : kind === "strength" ? this.paintSettings!.strength : 0,
      joints: rig ? this.posableSelection().map((j) => this.jointStart(j)) : undefined,
    };
    this.controls.enabled = false;
    this.transformControls?.detach();
    this.showModalHint();
    return true;
  }

  /** Aviso breve (se borra solo) */
  private flashHint(text: string): void {
    this.callbacks.onHint?.(text);
    if (this.hintTimer !== null) clearTimeout(this.hintTimer);
    this.hintTimer = window.setTimeout(() => {
      this.hintTimer = null;
      if (!this.modal) this.callbacks.onHint?.(null);
    }, 2500);
  }

  /** Hay una operación modal en curso */
  isModal(): boolean {
    return this.modal !== null;
  }

  private canPose(): boolean {
    if (this.rig) return true;
    const mesh = this.meshData;
    const weights = this.weightsData;
    return !!mesh && !!weights && weights.numVertices * 3 === mesh.positions.length;
  }

  private showModalHint(): void {
    const m = this.modal;
    if (!m) return;
    const ax = m.axis?.toUpperCase() ?? "";
    const axis = !m.axis
      ? ""
      : m.axisSpace === "local"
        ? this.transformSpace === "parent"
          ? tr(" · eje {axis} del padre", { axis: ax })
          : tr(" · eje {axis} local", { axis: ax })
        : tr(" · eje {axis} global", { axis: ax });
    const numeric = m.numeric ? ` · ${m.numeric}${m.kind === "rotate" ? "°" : ""}` : "";
    const texts = {
      grab: m.ikChain
        ? tr("Mover con IK automático ({n} articulaciones siguen) · X/Y/Z restringe al eje · teclea un valor", { n: m.ikChain.length - 1 })
        : tr("Mover: arrastra el mouse · X/Y/Z restringe al eje (otra vez: global/local) · teclea un valor"),

      rotate: this.rig
        ? tr("Rotar: gira el mouse alrededor de la articulación · X/Y/Z eje (otra vez: global/local) · Ctrl pasos de 5° (Shift 15°) · teclea grados")
        : tr("Rotar (pose de prueba): gira el mouse alrededor de la articulación · X/Y/Z eje"),
      radius: tr("Radio del pincel: mueve el mouse a los lados"),
      strength: tr("Intensidad del pincel: mueve el mouse a los lados"),
    };
    this.callbacks.onHint?.(tr("{texto}{axis}{numeric} · clic o Enter confirma · clic derecho o Esc cancela", { texto: texts[m.kind], axis, numeric }));
  }

  private onModalKey(e: KeyboardEvent): void {
    const m = this.modal;
    if (!m) return;
    const key = e.key.toLowerCase();
    const transform = m.kind === "grab" || m.kind === "rotate";
    if (key === "escape") this.cancelModal();
    else if (key === "enter" || key === " ") this.confirmModal();
    else if ((key === "x" || key === "y" || key === "z") && transform) {
      // Primera pulsación: ejes del espacio elegido; segunda: el otro; tercera: libre
      const first = this.transformSpace === "global" || !this.rig ? "global" : "local";
      const other = first === "global" ? "local" : "global";
      if (m.axis !== key) {
        m.axis = key;
        m.axisSpace = first;
      } else if (m.axisSpace === first && this.rig) {
        m.axisSpace = other;
      } else {
        m.axis = null;
      }
      this.showModalHint();
      this.modalMove(this.lastPointer.x, this.lastPointer.y);
    } else if (transform && (/^[0-9.]$/.test(key) || key === "-" || key === "backspace")) {
      if (key === "backspace") m.numeric = m.numeric.slice(0, -1);
      else if (key === "-") m.numeric = m.numeric.startsWith("-") ? m.numeric.slice(1) : `-${m.numeric}`;
      else m.numeric += key;
      this.showModalHint();
      this.modalMove(this.lastPointer.x, this.lastPointer.y);
    } else if (key === "control" || key === "shift") {
      // Pasos de giro: se ven al apretar, sin mover el mouse
      queueMicrotask(() => this.modalMove(this.lastPointer.x, this.lastPointer.y));
      return;
    } else {
      return;
    }
    // La tecla la usa la operación: los atajos de la app no la ven
    e.preventDefault();
    e.stopImmediatePropagation();
  }

  /** Eje de la tecla X/Y/Z como se muestra (Z arriba), en coordenadas del visor */
  private axisVector(axis: "x" | "y" | "z"): THREE.Vector3 {
    return new THREE.Vector3(axis === "x" ? 1 : 0, axis === "z" ? 1 : 0, axis === "y" ? -1 : 0);
  }

  /** Eje de la restricción en mundo: del modelo, o los de la articulación (o control) al empezar */
  private modalAxis(m: NonNullable<Viewer3D["modal"]>): THREE.Vector3 | null {
    if (!m.axis) return null;
    if (m.axisSpace === "global") return this.axisVector(m.axis);
    const local = new THREE.Vector3(m.axis === "x" ? 1 : 0, m.axis === "y" ? 1 : 0, m.axis === "z" ? 1 : 0);
    let orientation: THREE.Quaternion;
    if (m.control) {
      orientation = this.controlFollowQuaternion(m.control.id).multiply(m.control.rotation);
    } else {
      // Local: los ejes de la articulación con su giro; del padre: sin él
      const start = m.joints?.find((s) => s.joint === m.bone);
      orientation = this.jointAxesWorld(m.bone, this.transformSpace === "parent" ? null : (start?.rotation ?? null));
    }
    return local.applyQuaternion(orientation).normalize();
  }

  /** Valor tecleado, o `null` */
  private modalNumber(m: NonNullable<Viewer3D["modal"]>): number | null {
    if (!m.numeric || m.numeric === "-" || m.numeric === ".") return null;
    const v = parseFloat(m.numeric);
    return Number.isFinite(v) ? v : null;
  }

  private modalMove(x: number, y: number): void {
    const m = this.modal;
    if (!m) return;
    this.markMotion();
    const rect = this.canvas.getBoundingClientRect();
    const dx = x - m.mouse.x;
    const dy = y - m.mouse.y;
    if (m.kind === "radius" || m.kind === "strength") {
      const settings = this.paintSettings!;
      const value = m.kind === "radius"
        ? THREE.MathUtils.clamp(m.value * Math.exp(dx * 0.01), 0.002, 0.3)
        : THREE.MathUtils.clamp(m.value + dx * 0.004, 0.02, 1);
      this.paintSettings = { ...settings, [m.kind]: value };
      this.callbacks.onPaintSettingsChanged?.({ [m.kind]: value });
      return;
    }
    const sphere = this.boneSpheres[m.bone];
    if (!m.control && !sphere?.parent) return;
    const axis = this.modalAxis(m);
    const typed = this.modalNumber(m);
    if (m.kind === "grab") {
      // El punto sigue al mouse en el plano de la pantalla, a la misma profundidad
      const s = m.start.clone().project(this.camera);
      const target = new THREE.Vector3(s.x + (dx / rect.width) * 2, s.y - (dy / rect.height) * 2, s.z).unproject(this.camera);
      if (typed !== null) {
        // Valor tecleado: unidades a lo largo del eje (X si no hay eje)
        target.copy(m.start).addScaledVector(axis ?? this.axisVector("x"), typed);
      } else if (axis) {
        // Como Blender: el movimiento del mouse proyectado sobre el eje tal
        // como se ve en pantalla (píxeles por unidad a lo largo del eje)
        const toPixels = (p: THREE.Vector3) => {
          const q = p.clone().project(this.camera);
          return new THREE.Vector2((q.x + 1) * rect.width / 2, (1 - q.y) * rect.height / 2);
        };
        const along = toPixels(m.start.clone().add(axis)).sub(toPixels(m.start));
        const t = along.lengthSq() > 1e-6 ? (dx * along.x + dy * along.y) / along.lengthSq() : 0;
        target.copy(m.start).addScaledVector(axis, t);
      }
      if (m.control) {
        this.moveControlTo(m.control.id, m.control.translation, target.clone().sub(m.start));
        return;
      }
      if (m.ikChain && m.joints) {
        this.solveAutoIk(m.ikChain, m.joints, target);
        return;
      }
      if (this.rig && m.joints) {
        this.translateJoints(m.joints, target.clone().sub(m.start));
        return;
      }
      sphere.position.copy(sphere.parent!.worldToLocal(target.clone()));
      this.updateBoneLines();
      this.scheduleBoneMoved(m.bone, sphere.position);
      return;
    }
    // Rotar: ángulo del mouse alrededor de la articulación en pantalla
    const c = m.start.clone().project(this.camera);
    const cx = rect.left + ((c.x + 1) / 2) * rect.width;
    const cy = rect.top + ((1 - c.y) / 2) * rect.height;
    let angle = -(Math.atan2(y - cy, x - cx) - Math.atan2(m.mouse.y - cy, m.mouse.x - cx));
    if (typed !== null) angle = THREE.MathUtils.degToRad(typed);
    else if (this.rig && this.keysDown.has("control")) {
      const step = THREE.MathUtils.degToRad(this.keysDown.has("shift") ? 15 : 5);
      angle = Math.round(angle / step) * step;
    }
    const axisWorld = axis ?? this.camera.getWorldDirection(new THREE.Vector3()).negate();
    const delta = new THREE.Quaternion().setFromAxisAngle(axisWorld.clone().normalize(), angle);
    if (m.control) {
      this.rotateControl(m.control.id, m.control.rotation, delta);
      return;
    }
    if (this.rig && m.joints) {
      for (const s of m.joints) if (s.rotation) this.rotateJoint(s.joint, s.rotation, delta);
      return;
    }
    // Al espacio de la malla (el grupo puede estar girado por "suelo")
    const groupRotation = this.meshGroup.getWorldQuaternion(new THREE.Quaternion());
    const axisLocal = axisWorld.applyQuaternion(groupRotation.clone().invert()).normalize();
    // Se suma al giro que ya tenía la articulación (y sus padres)
    m.poseStart ??= {
      world: this.boneSpheres[m.bone].quaternion.clone(),
      local: this.pose?.rotations.get(m.bone)?.clone() ?? null,
    };
    this.applyPose(m.bone, new THREE.Quaternion().setFromAxisAngle(axisLocal, angle).multiply(m.poseStart.world));
  }

  /** Avisa el movimiento de una articulación, como mucho una vez por cuadro */
  private scheduleBoneMoved(bone: number, position: THREE.Vector3): void {
    this.pendingMove = { bone, position: [position.x, position.y, position.z] };
    if (this.moveFrame !== null) return;
    this.moveFrame = requestAnimationFrame(() => {
      this.moveFrame = null;
      const move = this.pendingMove;
      this.pendingMove = null;
      if (move) this.callbacks.onBoneMoved?.(move.bone, move.position);
    });
  }

  private confirmModal(): void {
    const m = this.modal;
    if (!m) return;
    this.modal = null;
    this.settlePose();
    this.controls.enabled = true;
    this.callbacks.onHint?.(null);
    if (m.control && (m.kind === "grab" || m.kind === "rotate")) {
      this.callbacks.onControlPoseEdited?.(m.control.id);
      this.attachGizmo();
      return;
    }
    if (this.rig && (m.kind === "grab" || m.kind === "rotate")) {
      this.callbacks.onPoseEdited?.((m.joints ?? []).map((s) => s.joint));
      this.attachGizmo();
      return;
    }
    if (m.kind === "grab") {
      const sphere = this.boneSpheres[m.bone];
      const from = sphere.parent!.worldToLocal(m.start.clone());
      this.callbacks.onBoneMoveCommitted?.(m.bone, [from.x, from.y, from.z], [sphere.position.x, sphere.position.y, sphere.position.z]);
    }
    if (this.boneEditMode) this.selectBone(this.selectedBoneIndex);
  }

  private cancelModal(): void {
    const m = this.modal;
    if (!m) return;
    this.modal = null;
    this.controls.enabled = true;
    this.callbacks.onHint?.(null);
    if (m.control && (m.kind === "grab" || m.kind === "rotate")) {
      this.setControlPose(m.control.id, m.control.rotation, m.control.translation);
      this.attachGizmo();
      return;
    }
    if (this.rig && (m.kind === "grab" || m.kind === "rotate")) {
      for (const s of m.joints ?? []) this.restoreJoint(s);
      this.updatePosedSpheres();
      this.attachGizmo();
      return;
    }
    if (m.kind === "grab") {
      const sphere = this.boneSpheres[m.bone];
      sphere.position.copy(sphere.parent!.worldToLocal(m.start.clone()));
      this.updateBoneLines();
      this.scheduleBoneMoved(m.bone, sphere.position);
    } else if (m.kind === "rotate") {
      // Solo se deshace el giro de esta operación; las demás articulaciones quedan
      if (m.poseStart && this.pose) {
        if (m.poseStart.local) this.pose.rotations.set(m.bone, m.poseStart.local);
        else this.pose.rotations.delete(m.bone);
        if (this.pose.rotations.size === 0) this.resetPose();
        else this.updatePose();
      }
    } else {
      const value = m.value;
      this.paintSettings = this.paintSettings ? { ...this.paintSettings, [m.kind]: value } : null;
      this.callbacks.onPaintSettingsChanged?.({ [m.kind]: value });
    }
    if (this.boneEditMode) this.selectBone(this.selectedBoneIndex);
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // PINCEL DE PESOS
  // ═══════════════════════════════════════════════════════════════════════════

  /** Activa el pincel con esas opciones (`null` lo apaga) */
  setPaintMode(settings: PaintSettings | null): void {
    this.paintSettings = settings;
    if (!settings) {
      this.finishStroke();
      if (this.brushCursor) this.brushCursor.visible = false;
    }
    this.canvas.style.cursor = settings ? "none" : "default";
  }

  /** Vértice espejo de cada vértice y hueso par de cada hueso (`0xffffffff` = ninguno) */
  setPaintMirror(vertex: Uint32Array, bone: Uint32Array): void {
    this.paintMirror = { vertex, bone };
  }

  /** Reemplaza filas de influencias (deshacer/rehacer un trazo) */
  applyWeightRows(vertices: Uint32Array, rows: Float32Array): void {
    const weights = this.weightsData;
    if (!weights) return;
    const width = weights.maxInfluences * 2;
    this.invalidateLod();
    vertices.forEach((v, i) => {
      weights.weights.set(rows.subarray(i * width, (i + 1) * width), v * width);
      this.recolorVertex(v);
    });
    this.markColorsDirty();
  }

  private paintableMesh(): THREE.Mesh | null {
    const weights = this.weightsData;
    const mesh = this.meshData;
    if (!this.paintSettings || !weights || !mesh || weights.numVertices * 3 !== mesh.positions.length) return null;
    return this.weightsMesh ?? this.currentMesh;
  }

  private brushHit(event: PointerEvent): THREE.Intersection | null {
    const target = this.paintableMesh();
    if (!target) return null;
    this.raycaster.setFromCamera(this.getMousePosition(event), this.camera);
    return pickMesh(this.raycaster, target);
  }

  private brushRadius(): number {
    const radius = this.paintSettings?.radius ?? this.maskPaint?.radius;
    if (radius === undefined || !this.currentMesh) return 0;
    const size = new THREE.Box3().setFromObject(this.currentMesh).getSize(new THREE.Vector3());
    return radius * size.length();
  }

  private updateBrushCursor(hit: THREE.Intersection | null): void {
    if (!hit || !hit.face) {
      if (this.brushCursor) this.brushCursor.visible = false;
      return;
    }
    if (!this.brushCursor) {
      const ring = new THREE.RingGeometry(0.92, 1, 48);
      const material = new THREE.MeshBasicMaterial({ color: 0xff79c6, side: THREE.DoubleSide, depthTest: false, transparent: true });
      this.brushCursor = new THREE.Mesh(ring, material);
      this.brushCursor.renderOrder = 2;
      this.scene.add(this.brushCursor);
    }
    const radius = this.brushRadius();
    this.brushCursor.visible = true;
    this.brushCursor.scale.setScalar(radius);
    this.brushCursor.position.copy(hit.point);
    const normal = hit.face.normal.clone().transformDirection(hit.object.matrixWorld);
    this.brushCursor.lookAt(hit.point.clone().add(normal));
  }

  private onPaintDown(event: PointerEvent): void {
    if (event.button !== 0) return;
    const hit = this.brushHit(event);
    if (!hit) return;
    this.controls.enabled = false;
    // Como en Blender: Ctrl invierte (sumar ↔ restar) y Shift suaviza
    const mode = this.paintSettings!.mode;
    this.strokeMode = event.shiftKey
      ? "smooth"
      : event.ctrlKey || event.metaKey
        ? mode === "subtract" ? "add" : "subtract"
        : mode;
    this.stroke = new Map();
    this.lastDab = null;
    this.dab(this.meshGroup.worldToLocal(hit.point.clone()));
  }

  private onPaintMove(event: PointerEvent): void {
    if (!this.paintSettings) return;
    const hit = this.brushHit(event);
    this.updateBrushCursor(hit);
    if (!this.stroke || !hit) return;
    const point = this.meshGroup.worldToLocal(hit.point.clone());
    // Una pincelada cada cuarto de radio: el trazo no depende de la velocidad
    if (this.lastDab && this.lastDab.distanceTo(point) < 0.25 * this.brushRadius()) return;
    this.dab(point);
  }

  private finishStroke(): void {
    const stroke = this.stroke;
    this.stroke = null;
    this.controls.enabled = true;
    const weights = this.weightsData;
    if (!stroke || stroke.size === 0 || !weights) return;
    const width = weights.maxInfluences * 2;
    const vertices = Uint32Array.from(stroke.keys());
    const before = new Float32Array(vertices.length * width);
    const after = new Float32Array(vertices.length * width);
    vertices.forEach((v, i) => {
      before.set(stroke.get(v)!, i * width);
      after.set(weights.weights.subarray(v * width, (v + 1) * width), i * width);
    });
    this.callbacks.onWeightsPainted?.({ vertices, before, after });
  }

  /** Una pincelada centrada en `center` (coordenadas de la malla) */
  private dab(center: THREE.Vector3): void {
    timed("visor: pincelada de pesos", () => this.dabNow(center));
  }

  private dabNow(center: THREE.Vector3): void {
    const settings = this.paintSettings;
    const mesh = this.meshData;
    const weights = this.weightsData;
    if (!settings || !mesh || !weights) return;
    this.lastDab = center.clone();
    const radius = this.brushRadius();
    const r2 = radius * radius;
    const near = this.brushGrid().within(center.x, center.y, center.z, radius);
    const hits: [number, number][] = [];
    near.vertices.forEach((v, i) => {
      if (v >= weights.numVertices) return;
      const t = 1 - near.d2[i] / r2;
      hits.push([v, t * t]);
    });
    const mirror = settings.mirror ? this.paintMirror : null;
    // El suavizado lee los pesos de antes de la pincelada
    const smoothTargets = this.strokeMode === "smooth" ? this.smoothTargets(hits, settings.bone) : null;
    hits.forEach(([v, falloff], i) => {
      this.paintVertex(v, settings.bone, falloff * settings.strength, smoothTargets?.[i]);
      const mv = mirror?.vertex[v];
      if (mirror && mv !== undefined && mv !== 0xffffffff && mv !== v) {
        const pair = mirror.bone[settings.bone];
        const mb = pair === 0xffffffff ? settings.bone : pair;
        const target = this.strokeMode === "smooth" ? this.smoothTargets([[mv, 1]], mb)[0] : undefined;
        this.paintVertex(mv, mb, falloff * settings.strength, target);
      }
    });
    this.markColorsDirty();
  }

  private boneWeight(v: number, bone: number): number {
    const weights = this.weightsData!;
    return boneWeight(weights.weights, v * weights.maxInfluences * 2, weights.maxInfluences, bone);
  }

  /** Promedio del peso de `bone` en los vecinos de cada vértice */
  private smoothTargets(hits: [number, number][], bone: number): number[] {
    const neighbors = this.neighborsOf();
    return hits.map(([v]) => {
      let sum = 0;
      let count = 0;
      for (let j = neighbors.offsets[v]; j < neighbors.offsets[v + 1]; j++) {
        sum += this.boneWeight(neighbors.list[j], bone);
        count++;
      }
      return count > 0 ? sum / count : this.boneWeight(v, bone);
    });
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // PINCEL DE INTENSIDAD (pieles imprimibles)
  // ═══════════════════════════════════════════════════════════════════════════

  /** Activa el pincel de intensidad con esas opciones (`null` lo apaga) */
  setMaskPaint(settings: MaskPaintSettings | null): void {
    const was = !!this.maskPaint;
    this.maskPaint = settings;
    if (!settings) {
      this.finishMaskStroke();
      if (this.brushCursor && !this.paintSettings) this.brushCursor.visible = false;
    }
    if (was !== !!settings) {
      this.canvas.style.cursor = settings ? "none" : "default";
      this.updateMaskOverlay();
      this.requestRender();
    }
  }

  /** Intensidad por vértice de la malla (`null`: todo al 100 %) y las caras de la zona donde se ve */
  setSkinMask(mask: Float32Array | null, faces: ArrayLike<number>): void {
    // Un trazo en curso manda sobre lo que llega (es el mismo valor que la app va a guardar)
    if (this.maskStroke) return;
    const n = this.meshData ? this.meshData.positions.length / 3 : 0;
    this.skinMask = mask && mask.length === n ? Float32Array.from(mask) : n > 0 ? new Float32Array(n).fill(1) : null;
    this.maskFaces = Uint32Array.from(faces);
    this.updateMaskOverlay();
    this.requestRender();
  }

  /** Zona pintada en el visor: rosa al 100 %, gris oscuro en 0 */
  private updateMaskOverlay(): void {
    if (this.maskOverlay) {
      this.meshGroup.remove(this.maskOverlay);
      this.maskOverlay.geometry.dispose();
      (this.maskOverlay.material as THREE.Material).dispose();
      this.maskOverlay = null;
    }
    const data = this.meshData;
    const mesh = this.currentMesh;
    const mask = this.skinMask;
    if (!this.maskPaint || !data || !mesh || !mask || this.maskFaces.length === 0) return;
    const index = new Uint32Array(this.maskFaces.length * 3);
    let at = 0;
    for (const face of this.maskFaces) {
      if (face * 3 + 2 >= data.indices.length) continue;
      index.set(data.indices.subarray(face * 3, face * 3 + 3), at);
      at += 3;
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", mesh.geometry.getAttribute("position"));
    geometry.setAttribute("color", new THREE.BufferAttribute(new Float32Array(mask.length * 3), 3));
    geometry.setIndex(new THREE.BufferAttribute(index.subarray(0, at), 1));
    const material = new THREE.MeshBasicMaterial({
      vertexColors: true,
      transparent: true,
      opacity: 0.6,
      depthWrite: false,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: -2,
      polygonOffsetUnits: -2,
    });
    this.maskOverlay = new THREE.Mesh(geometry, material);
    this.maskOverlay.renderOrder = 2;
    this.meshGroup.add(this.maskOverlay);
    for (let v = 0; v < mask.length; v++) this.recolorMask(v);
  }

  private recolorMask(v: number): void {
    const colors = this.maskOverlay?.geometry.getAttribute("color") as THREE.BufferAttribute | undefined;
    const mask = this.skinMask;
    if (!colors || !mask) return;
    const k = Math.max(0, Math.min(1, mask[v]));
    // De gris azulado (0) a rosa (1)
    colors.setXYZ(v, 0.16 + k * (1 - 0.16), 0.17 + k * (0.475 - 0.17), 0.24 + k * (0.776 - 0.24));
    colors.needsUpdate = true;
  }

  private maskHit(event: PointerEvent): THREE.Intersection | null {
    const mesh = this.currentMesh;
    if (!this.maskPaint || !mesh?.visible || !this.skinMask) return null;
    this.raycaster.setFromCamera(this.getMousePosition(event), this.camera);
    return pickMesh(this.raycaster, mesh);
  }

  private onMaskDown(event: PointerEvent): void {
    if (event.button !== 0) return;
    const hit = this.maskHit(event);
    if (!hit) return;
    this.controls.enabled = false;
    // Como el pincel de pesos: Ctrl invierte (subir ↔ bajar) y Shift suaviza
    const mode = this.maskPaint!.mode;
    this.maskStrokeMode = event.shiftKey ? "smooth" : event.ctrlKey || event.metaKey ? (mode === "subtract" ? "add" : "subtract") : mode;
    this.maskStroke = new Set();
    this.lastDab = null;
    this.maskDab(this.meshGroup.worldToLocal(hit.point.clone()));
  }

  private onMaskMove(event: PointerEvent): void {
    if (!this.maskPaint) return;
    const hit = this.maskHit(event);
    this.updateBrushCursor(hit);
    if (!this.maskStroke || !hit) return;
    const point = this.meshGroup.worldToLocal(hit.point.clone());
    if (this.lastDab && this.lastDab.distanceTo(point) < 0.25 * this.brushRadius()) return;
    this.maskDab(point);
  }

  private finishMaskStroke(): void {
    const stroke = this.maskStroke;
    if (!stroke) return;
    this.maskStroke = null;
    this.controls.enabled = true;
    const mask = this.skinMask;
    if (stroke.size === 0 || !mask) return;
    const vertices = Uint32Array.from(stroke);
    const values = Float32Array.from(vertices, (v) => mask[v]);
    this.callbacks.onMaskPainted?.({ vertices, values });
  }

  /** Una pincelada de intensidad centrada en `center` (coordenadas de la malla) */
  private maskDab(center: THREE.Vector3): void {
    timed("visor: pincelada de intensidad", () => this.maskDabNow(center));
  }

  private maskDabNow(center: THREE.Vector3): void {
    const settings = this.maskPaint;
    const mesh = this.meshData;
    const mask = this.skinMask;
    if (!settings || !mesh || !mask) return;
    this.lastDab = center.clone();
    const radius = this.brushRadius();
    const r2 = radius * radius;
    const near = this.brushGrid().within(center.x, center.y, center.z, radius);
    const hits: [number, number][] = [];
    near.vertices.forEach((v, i) => {
      if (v >= mask.length) return;
      const t = 1 - near.d2[i] / r2;
      hits.push([v, t * t * settings.strength]);
    });
    // El suavizado lee los valores de antes de la pincelada
    let targets: number[] | null = null;
    if (this.maskStrokeMode === "smooth") {
      const neighbors = this.neighborsOf();
      targets = hits.map(([v]) => {
        let sum = 0;
        let count = 0;
        for (let j = neighbors.offsets[v]; j < neighbors.offsets[v + 1]; j++) {
          sum += mask[neighbors.list[j]];
          count++;
        }
        return count > 0 ? sum / count : mask[v];
      });
    }
    hits.forEach(([v, amount], i) => {
      const old = mask[v];
      const next =
        this.maskStrokeMode === "add" ? old + amount : this.maskStrokeMode === "subtract" ? old - amount : old + (targets![i] - old) * Math.min(1, amount * 2);
      mask[v] = Math.max(0, Math.min(1, next));
      if (mask[v] !== old) {
        this.maskStroke?.add(v);
        this.recolorMask(v);
      }
    });
    this.requestRender();
  }

  /** Rejilla de los vértices de la malla para el pincel, armada una vez */
  private brushGrid(): VertexGrid {
    this.paintGrid ??= timed("visor: rejilla del pincel", () => new VertexGrid(this.meshData!.positions));
    return this.paintGrid;
  }

  /** Vecinos por aristas de la malla (formato CSR), calculados una vez */
  private neighborsOf(): { offsets: Uint32Array; list: Uint32Array } {
    this.paintNeighbors ??= timed("visor: vecinos del pincel", () => meshNeighbors(this.meshData!.positions, this.meshData!.indices));
    return this.paintNeighbors;
  }

  /** Aplica el pincel al vértice `v` y guarda su fila original en el trazo */
  private paintVertex(v: number, bone: number, amount: number, smoothTarget?: number): void {
    const weights = this.weightsData!;
    const k = weights.maxInfluences;
    const base = v * k * 2;
    if (this.stroke && !this.stroke.has(v)) {
      this.stroke.set(v, weights.weights.slice(base, base + k * 2));
    }
    if (paintRow(weights.weights, base, k, bone, this.strokeMode, amount, smoothTarget, this.fallbackBone(bone))) {
      this.invalidateLod();
      this.recolorVertex(v);
    }
  }

  /**
   * Hueso que recibe el peso que pierde `bone` donde es la única influencia:
   * su padre, o si el padre es la raíz (sin segmento), su primer hijo.
   */
  private fallbackBone(bone: number): number | undefined {
    const bones = this.skeletonData?.bones;
    if (!bones) return undefined;
    const parent = bones[bone]?.parent;
    if (parent !== null && parent !== undefined && bones[parent].parent !== null) return parent;
    const child = bones.findIndex((b) => b.parent === bone);
    return child >= 0 ? child : undefined;
  }

  /** Color del mapa de calor de un vértice según el hueso seleccionado */
  private recolorVertex(v: number): void {
    const colors = this.weightsMesh?.geometry.getAttribute("color") as THREE.BufferAttribute | undefined;
    if (!colors || !this.weightsData) return;
    const color = weightColor(this.weightsData, v, this.settings.selectedBone, new THREE.Color());
    colors.setXYZ(v, color.r, color.g, color.b);
  }

  private markColorsDirty(): void {
    const colors = this.weightsMesh?.geometry.getAttribute("color");
    if (colors) colors.needsUpdate = true;
  }

  private onResize(): void {
    const parent = this.canvas.parentElement;
    if (!parent || this.stillBusy) return;

    const width = parent.clientWidth;
    const height = parent.clientHeight;
    // Ventana minimizada o panel plegado: 0/0 dejaría la cámara con NaN
    if (!width || !height) return;

    // Con cuatro vistas, la principal ocupa un cuadrante
    const k = this.quad ? 0.5 : 1;
    const w = Math.max(1, Math.floor(width * k));
    const h = Math.max(1, Math.floor(height * k));
    this.camera.aspect = w / h;
    this.camera.updateProjectionMatrix();
    this.renderer.setSize(w, h);
    this.glowHalo?.setSize(w, h);
    this.gcodeView?.setResolution(w, h);
    this.updateRenderFrame();
  }

  /** Cuatro vistas (principal, superior, frontal y derecha) o la vista única */
  setQuadView(on: boolean): void {
    if (on === (this.quad !== null)) return;
    if (on) {
      const host = this.canvas.parentElement;
      if (!host) return;
      this.quad = new QuadViews(
        host,
        this.renderer,
        this.scene,
        () => {
          const box = this.cloudBox() ?? (this.currentMesh ? new THREE.Box3().setFromObject(this.currentMesh) : this.skeletonBox());
          return box && !box.isEmpty() ? box.getBoundingSphere(new THREE.Sphere()) : null;
        },
        (dir) => this.lookFrom([dir.x, dir.y, dir.z]),
        () => this.requestRender(),
      );
    } else {
      this.quad?.dispose();
      this.quad = null;
    }
    this.onResize();
  }

  get quadView(): boolean {
    return this.quad !== null;
  }

  /** Pide un cuadro; varias peticiones antes del próximo se juntan en uno */
  requestRender(): void {
    // Ya liberado: una llamada tardía no vuelve a dibujar
    if (this.listeners.signal.aborted) return;
    if (this.animationId === null) {
      this.animationId = requestAnimationFrame(this.animate);
    }
  }

  // Calidad adaptativa: cuadros seguidos (animación, arrastre, órbita, scrub) = movimiento,
  // y mientras dura se baja el pixel ratio; en reposo vuelve al completo. Son propiedades
  // flecha (no métodos) para que el envoltorio de arriba no pida un cuadro en cada llamada
  private fullRatio = 1;
  private adaptiveQuality = true;
  private lastMotionAt: number | null = null;
  private motionTimer: ReturnType<typeof setTimeout> | null = null;

  /** Aplica la escala al pixel ratio solo si cambió (cambiarlo reasigna el búfer) */
  private applyQualityScale = (scale: number): void => {
    const ratio = this.fullRatio * scale;
    if (Math.abs(this.renderer.getPixelRatio() - ratio) > 1e-6) this.renderer.setPixelRatio(ratio);
  };

  /** Vuelve al pixel ratio completo y borra el estado de movimiento */
  private restoreQuality = (): void => {
    if (this.motionTimer !== null) clearTimeout(this.motionTimer);
    this.motionTimer = null;
    this.lastMotionAt = null;
    this.applyQualityScale(1);
  };

  /**
   * Marca movimiento real (cámara, reproducción, scrub, arrastre). Solo anota el instante:
   * cuadros pedidos por el mouse sobre la UI o por un clic no cuentan como movimiento
   */
  private markMotion = (): void => {
    this.lastMotionAt = performance.now();
  };

  /** Se llama en cada cuadro: decide la escala y arma la vuelta a calidad completa */
  private trackMotion = (): void => {
    const now = performance.now();
    const moving = isMotionFrame(now, this.lastMotionAt);
    // Con halo de brillo o cuatro vistas hay otros búferes con su propio tamaño: no se tocan
    const blocked = this.glowMaterials !== null || this.quad !== null;
    this.applyQualityScale(qualityScale(this.adaptiveQuality, moving, blocked));
    if (this.motionTimer !== null) clearTimeout(this.motionTimer);
    this.motionTimer = null;
    if (this.renderer.getPixelRatio() === this.fullRatio) return;
    this.motionTimer = setTimeout(() => {
      this.restoreQuality();
      this.requestRender();
    }, MOTION_REST_MS);
  };

  /** Ajuste "Calidad adaptativa al mover": al apagarlo se restaura la calidad completa */
  setAdaptiveQuality(on: boolean): void {
    this.adaptiveQuality = on;
    if (!on) this.restoreQuality();
  }

  private animate = (): void => {
    this.animationId = null;
    if (this.stillBusy) return;
    if (this.cameraRig.moving) {
      this.markMotion();
      this.cameraRig.step();
      // Sin arrastre residual de la amortiguación durante el giro
      this.controls.enableDamping = !this.cameraRig.moving;
    }
    // Si la cámara sigue amortiguando, su evento "change" pide el siguiente
    this.controls.update();
    this.trackMotion();
    const t0 = performance.now();
    this.quad?.render();
    this.renderer.render(this.scene, this.camera);
    this.renderGlow();
    this.cameraRig.renderCube(this.renderer);
    perfMark("visor: cuadro", performance.now() - t0);
    this.frameCount++;
  };

  // ═══════════════════════════════════════════════════════════════════════════
  // PUBLIC API
  // ═══════════════════════════════════════════════════════════════════════════

  setCallbacks(callbacks: ViewerCallbacks): void {
    this.callbacks = callbacks;
  }

  loadMesh(data: MeshData): void {
    this.resetPose();
    this.resetObjectPreview();
    this.clearMeasure();
    this.meshData = data;
    this.invalidateLod();
    this.paintNeighbors = null;
    this.paintGrid = null;
    this.maskStroke = null;
    this.skinMask = null;
    this.maskFaces = new Uint32Array(0);
    this.clearInfluence();
    this.clearMesh();

    // Create geometry
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.BufferAttribute(data.positions, 3));
    geometry.setAttribute("normal", new THREE.BufferAttribute(data.normals, 3));
    if (data.uvs) {
      geometry.setAttribute("uv", new THREE.BufferAttribute(data.uvs, 2));
    }
    setCreases(geometry, data);
    geometry.setIndex(new THREE.BufferAttribute(data.indices, 1));

    const material = this.buildMaterial(geometry);
    this.updateGlow(material);

    this.currentMesh = new THREE.Mesh(geometry, material);
    this.currentMesh.visible = this.settings.showMesh && !this.settings.showWeights && !this.articGroup;
    this.meshGroup.add(this.currentMesh);

    // Wireframe - use quad wireframe if quad indices are available
    if (data.quadIndices && data.quadIndices.length > 0) {
      // Create quad wireframe (draws the 4 edges of each quad)
      const quadWireframeGeometry = this.createQuadWireframeGeometry(data.positions, data.quadIndices);
      const quadWireframeMaterial = new THREE.LineBasicMaterial({
        color: 0x50fa7b, // Dracula green - high contrast against model
        depthTest: false,
      });
      this.quadWireframe = new THREE.LineSegments(quadWireframeGeometry, quadWireframeMaterial);
      this.quadWireframe.renderOrder = 1;
      this.quadWireframe.visible = this.settings.showWireframe;
      this.meshGroup.add(this.quadWireframe);
    } else {
      // Fallback to triangle wireframe. Comparte la geometría y dibuja en modo
      // wireframe: WireframeGeometry deduplica aristas con claves de texto en
      // JS y congela la ventana varios segundos con mallas de millones de caras.
      this.currentWireframe = new THREE.Mesh(geometry, wireframeMaterial());
      this.currentWireframe.visible = this.settings.showWireframe;
      this.meshGroup.add(this.currentWireframe);
    }

    // Tras mover el modelo con el gizmo, la cámara queda donde estaba
    const pending = this.pendingPose && performance.now() < this.pendingPose.until ? this.pendingPose.pose : null;
    this.pendingPose = null;
    if (pending) {
      this.cameraRig.setPose(pending, this.gridUnits.metersPerUnit);
      this.placeLights();
    } else if (this.keepCamera) this.placeLights();
    else this.fitCamera();
    this.keepCamera = false;
    this.rebuildGrid();
    this.applySettings();
    this.buildRig();
    this.attachGizmo();
    this.applyHiddenToOverlays();
    this.updateNodeHighlight();
  }

  /** La próxima malla que se cargue (el detalle que reemplaza a una vista previa) no mueve la cámara */
  keepCameraOnNextLoad(): void {
    this.keepCamera = true;
  }

  /** Vista previa de un remallado: hay una en alambre sobre el modelo (para las pruebas) */
  get hasPreviewOverlay(): boolean {
    return this.previewOverlay !== null;
  }

  /**
   * Resultado de un remallado en alambre sobre el modelo (vista previa), o
   * nada. Se despega un poco por las normales: las dos superficies casi
   * coinciden y la del modelo taparía la mitad de las aristas.
   */
  setPreviewOverlay(data?: MeshData): void {
    if (this.previewOverlay) {
      this.meshGroup.remove(this.previewOverlay);
      this.previewOverlay.geometry.dispose();
      (this.previewOverlay.material as THREE.Material).dispose();
      this.previewOverlay = null;
    }
    if (!data) return;
    const positions = new Float32Array(data.positions);
    const box = new THREE.Box3().setFromArray(positions);
    const lift = 0.002 * box.getSize(new THREE.Vector3()).length();
    for (let i = 0; i < positions.length; i++) positions[i] += data.normals[i] * lift;
    // Con quads, sus cuatro aristas (sin las diagonales)
    if (data.quadIndices && data.quadIndices.length > 0) {
      const lines = this.createQuadWireframeGeometry(positions, data.quadIndices);
      const material = new THREE.LineBasicMaterial({ color: themeHex("accent"), transparent: true, opacity: 0.9, depthWrite: false });
      this.previewOverlay = new THREE.LineSegments(lines, material);
      this.previewOverlay.renderOrder = 2;
      this.meshGroup.add(this.previewOverlay);
      return;
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
    geometry.setIndex(new THREE.BufferAttribute(data.indices, 1));
    const material = new THREE.MeshBasicMaterial({
      color: themeHex("accent"),
      wireframe: true,
      transparent: true,
      opacity: 0.9,
      depthWrite: false,
    });
    this.previewOverlay = new THREE.Mesh(geometry, material);
    this.previewOverlay.renderOrder = 2;
    this.meshGroup.add(this.previewOverlay);
  }

  /** La malla con que se compara la actual (retopología), al lado: sólida y con su alambre */
  private compareGroup: THREE.Group | null = null;

  /**
   * Pone `data` junto a la malla actual, a su derecha, para compararlas a simple vista. El alambre
   * es el de los quads si los trae. `null` la quita.
   */
  setCompareMesh(data: MeshData | null): void {
    if (this.compareGroup) {
      this.scene.remove(this.compareGroup);
      this.compareGroup.traverse((o) => {
        if (o instanceof THREE.Mesh || o instanceof THREE.LineSegments) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
      this.compareGroup = null;
    }
    const base = this.currentMesh;
    if (!data || !base) return;
    const baseBox = new THREE.Box3().setFromObject(base);
    const box = new THREE.Box3().setFromArray(data.positions);
    const gap = 0.15 * Math.max(baseBox.getSize(new THREE.Vector3()).x, box.getSize(new THREE.Vector3()).x);
    // A la derecha de la actual, alineada por el piso y el centro de profundidad
    const shift = new THREE.Vector3(
      baseBox.max.x + gap - box.min.x,
      baseBox.min.y - box.min.y,
      (baseBox.min.z + baseBox.max.z) / 2 - (box.min.z + box.max.z) / 2,
    );
    const group = new THREE.Group();
    group.position.copy(shift);
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.BufferAttribute(data.positions, 3));
    geometry.setAttribute("normal", new THREE.BufferAttribute(data.normals, 3));
    geometry.setIndex(new THREE.BufferAttribute(data.indices, 1));
    const solid = new THREE.Mesh(
      geometry,
      new THREE.MeshStandardMaterial({ color: themeHex("comment"), roughness: 0.8, side: THREE.DoubleSide, polygonOffset: true, polygonOffsetFactor: 1, polygonOffsetUnits: 1 }),
    );
    group.add(solid);
    const wireColor = themeHex("accent");
    if (data.quadIndices && data.quadIndices.length > 0) {
      const lines = new THREE.LineSegments(this.createQuadWireframeGeometry(data.positions, data.quadIndices), new THREE.LineBasicMaterial({ color: wireColor }));
      lines.renderOrder = 1;
      group.add(lines);
    } else {
      const wire = new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({ color: wireColor, wireframe: true, transparent: true, opacity: 0.5 }));
      wire.renderOrder = 1;
      group.add(wire);
    }
    this.compareGroup = group;
    this.scene.add(group);
    // La cámara abarca las dos
    const both = baseBox.clone().union(box.clone().translate(shift));
    this.cameraRig.frame(both.getBoundingSphere(new THREE.Sphere()));
    this.placeLights();
  }

  /** Cuántos objetos en gris hay (para las pruebas) */
  get ghostCount(): number {
    return this.ghostGroup.children.length;
  }

  /** Los demás objetos de la escena, en gris (reemplaza a los anteriores) */
  setGhosts(list: MeshData[], selected: boolean[] = []): void {
    for (const child of [...this.ghostGroup.children]) {
      const mesh = child as THREE.Mesh;
      mesh.geometry.dispose();
      (mesh.material as THREE.Material).dispose();
      this.ghostGroup.remove(mesh);
    }
    for (const [k, data] of list.entries()) {
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("position", new THREE.BufferAttribute(data.positions, 3));
      geometry.setAttribute("normal", new THREE.BufferAttribute(data.normals, 3));
      setCreases(geometry, data);
      geometry.setIndex(new THREE.BufferAttribute(data.indices, 1));
      // Los elegidos junto con el activo (Ctrl + clic en el Outliner), con el acento
      const material = new THREE.MeshStandardMaterial({
        color: themeHex(selected[k] ? "accent" : "comment"),
        transparent: true,
        opacity: selected[k] ? 0.6 : 0.4,
        depthWrite: false,
        roughness: 0.9,
      });
      setAutoSmooth(material, !!data.creases);
      const mesh = new THREE.Mesh(geometry, material);
      mesh.renderOrder = -1;
      this.ghostGroup.add(mesh);
    }
  }

  /** Texturas de la piel; se aplican solo si la malla actual tiene UV */
  setTextures(textures: MeshTextures): void {
    this.textures = textures;
    // Con los materiales del archivo de origen la piel del paso UV no aplica
    // (sí con el neutro, aunque haya nodos ocultos)
    const material = this.currentMesh?.material;
    const neutral = Array.isArray(material) ? (material[0]?.userData.neutral ? material[0] : undefined) : material;
    if (this.currentMesh && neutral) {
      this.applyTextures(neutral as THREE.MeshStandardMaterial, this.currentMesh.geometry);
    }
  }

  /** Materiales del archivo de origen (el índice es el de los grupos de la malla) */
  setSceneMaterials(materials: SceneMaterial[]): void {
    // Editar un color no debe volver a subir las imágenes: solo se sueltan las que ya no se usan
    const used = new Set<ImageBitmap>(materials.flatMap((m) => Object.values(m.maps).filter((i): i is ImageBitmap => !!i)));
    for (const [image, texture] of this.sceneTextureCache) {
      if (used.has(image)) continue;
      texture.dispose();
      this.sceneTextureCache.delete(image);
    }
    this.sceneMaterials = materials;
    this.refreshMeshMaterial();
  }

  private disposeGlowMaterials(): void {
    this.glowMaterials?.forEach((m) => m.dispose());
    this.glowMaterials = null;
  }

  /** Materiales de solo emisión para el halo de los que brillan (los demás, negros) */
  private updateGlow(material: THREE.Material | THREE.Material[]): void {
    this.disposeGlowMaterials();
    this.glowStrength = 0;
    if (!Array.isArray(material) || this.settings.showTextures === false) return;
    const black = () => new THREE.MeshBasicMaterial({ color: 0x000000, side: THREE.DoubleSide });
    const glow = material.map((m, i) => {
      if (!m.visible) return m;
      const source = this.sceneMaterials[i];
      const standard = m as THREE.MeshStandardMaterial;
      if (!source || !m.userData.sceneMaterial || !standard.emissive) return black();
      const strength = Math.max(...source.emissive);
      if (strength <= 0.01) return black();
      this.glowStrength = Math.max(this.glowStrength, strength);
      return new THREE.MeshBasicMaterial({ color: standard.emissive.clone().multiplyScalar(0.3), map: standard.emissiveMap, side: THREE.DoubleSide });
    });
    this.glowMaterials = this.glowStrength > 0 ? glow : null;
  }

  // Propiedad flecha, no método: el constructor envuelve los métodos del prototipo para que pidan un
  // cuadro, y `animate` llama a esto en cada cuadro (sería un bucle de render permanente)
  private renderGlow = (): void => {
    const mesh = this.rig?.mesh ?? this.currentMesh;
    // El halo usa el posproceso de WebGL: con el dibujador nuevo no se dibuja
    if (!this.glowMaterials || !mesh?.visible || usingGpuRenderer()) return;
    this.glowHalo ??= new GlowHalo(this.renderer, this.canvas.clientWidth, this.canvas.clientHeight);
    this.glowHalo.render(this.scene, this.camera, mesh, this.glowMaterials, this.glowStrength);
  };

  private refreshMeshMaterial(): void {
    const mesh = this.currentMesh;
    if (!mesh) return;
    this.disposeMaterial(mesh.material);
    mesh.material = this.buildMaterial(mesh.geometry);
    this.updateGlow(mesh.material);
    if (this.rig?.mesh) this.rig.mesh.material = mesh.material;
    this.syncLodGroups();
    this.applyXray();
  }

  /**
   * Rayos X: la malla (y el mapa de pesos) translúcida y sin escribir
   * profundidad, así se ven el esqueleto y las caras de atrás. Guarda la
   * opacidad propia de cada material para volver a ella.
   */
  private applyXray(): void {
    const xray = this.settings.xray === true;
    const alpha = this.settings.xrayAlpha ?? 0.35;
    for (const mesh of [this.currentMesh, this.weightsMesh]) {
      if (!mesh) continue;
      // Los colores de los pesos se leen mal muy translúcidos: algo más opacos
      const opacity = mesh === this.weightsMesh ? 0.3 + 0.7 * alpha : alpha;
      for (const m of Array.isArray(mesh.material) ? mesh.material : [mesh.material]) {
        const base = (m.userData.opaque ??= { opacity: m.opacity, transparent: m.transparent, depthWrite: m.depthWrite }) as {
          opacity: number;
          transparent: boolean;
          depthWrite: boolean;
        };
        const transparent = xray || base.transparent;
        if (transparent !== m.transparent) m.needsUpdate = true;
        m.transparent = transparent;
        m.opacity = base.opacity * (xray ? opacity : 1);
        m.depthWrite = xray ? false : base.depthWrite;
      }
    }
  }

  private disposeMaterial(material: THREE.Material | THREE.Material[]): void {
    for (const m of Array.isArray(material) ? material : [material]) {
      // Las texturas de los materiales de origen son compartidas (caché)
      if (!m.userData.sceneMaterial) {
        const standard = m as THREE.MeshStandardMaterial;
        standard.map?.dispose();
        standard.normalMap?.dispose();
      }
      m.dispose();
    }
  }

  private defaultMaterial(): THREE.MeshStandardMaterial {
    const m = new THREE.MeshStandardMaterial({ color: 0x6272a4, metalness: 0.1, roughness: 0.7, side: THREE.DoubleSide });
    setAutoSmooth(m, this.autoSmooth());
    return m;
  }

  /**
   * Normales calculadas (malla soldada: pieza del CAD, STL...) en la mayor
   * parte de la malla: se suaviza solo hasta un ángulo y las aristas vivas
   * se ven vivas. Las normales que trae el archivo se respetan.
   */
  private autoSmooth(): boolean {
    const d = this.meshData;
    if (!d?.computedNormals || !d.groups) return false;
    let computed = 0;
    let total = 0;
    for (let g = 0; g < d.computedNormals.length; g++) {
      const count = d.groups[g * 3 + 1];
      total += count;
      if (d.computedNormals[g]) computed += count;
    }
    return total > 0 && computed * 2 >= total;
  }

  /**
   * Material de la malla: los del archivo de origen por grupo (si la malla
   * los trae y "texturas" está activo), o el neutro con la piel del paso UV.
   */
  private buildMaterial(geometry: THREE.BufferGeometry): THREE.Material | THREE.Material[] {
    const groups = this.meshData?.groups;
    const nodes = this.meshData?.groupNodes;
    geometry.clearGroups();
    // Con nodos ocultos, sus grupos van a un material invisible (el último)
    const hiding = !!groups && !!nodes && this.hiddenNodes.size > 0;
    const hidden = (g: number) => hiding && this.hiddenNodes.has(nodes![g / 3]);
    const invisible = () => {
      const m = new THREE.MeshBasicMaterial();
      m.visible = false;
      return m;
    };
    if (this.settings.showTextures !== false && groups && groups.length >= 3 && this.sceneMaterials.length > 0) {
      const fallback = this.sceneMaterials.length;
      for (let g = 0; g + 2 < groups.length; g += 3) {
        geometry.addGroup(groups[g], groups[g + 1], hidden(g) ? fallback + 1 : groups[g + 2] < fallback ? groups[g + 2] : fallback);
      }
      const hasUv = geometry.getAttribute("uv") !== undefined;
      return [...this.sceneMaterials.map((m) => this.threeMaterial(m, hasUv)), this.defaultMaterial(), ...(hiding ? [invisible()] : [])];
    }
    const material = this.defaultMaterial();
    this.applyTextures(material, geometry);
    if (!hiding) return material;
    for (let g = 0; g + 2 < groups!.length; g += 3) geometry.addGroup(groups![g], groups![g + 1], hidden(g) ? 1 : 0);
    material.userData.neutral = true;
    return [material, invisible()];
  }

  /** Textura compartida de una imagen (convención glTF: sin voltear) */
  private sharedTexture(image: ImageBitmap, srgb: boolean): THREE.Texture {
    let texture = this.sceneTextureCache.get(image);
    if (!texture) {
      texture = new THREE.Texture(image);
      texture.flipY = false;
      texture.wrapS = texture.wrapT = THREE.RepeatWrapping;
      texture.anisotropy = this.renderer.capabilities.getMaxAnisotropy();
      if (srgb) texture.colorSpace = THREE.SRGBColorSpace;
      texture.needsUpdate = true;
      this.sceneTextureCache.set(image, texture);
    }
    return texture;
  }

  /** Material de Three para un material PBR de glTF */
  private threeMaterial(m: SceneMaterial, hasUv: boolean): THREE.Material {
    const [repeatX, repeatY] = m.uvScale ?? [1, 1];
    const map = (image: ImageBitmap | undefined, srgb: boolean) => {
      if (!hasUv || !image) return null;
      const texture = this.sharedTexture(image, srgb);
      // Las imágenes se comparten entre materiales: vale la repetición del último que la pide
      texture.repeat.set(repeatX, repeatY);
      return texture;
    };
    // Los factores de glTF son lineales, como el espacio de trabajo de Three
    const color = new THREE.Color().setRGB(m.baseColor[0], m.baseColor[1], m.baseColor[2]);
    const common = {
      color,
      map: map(m.maps.base, true),
      transparent: m.alphaMode === "blend",
      opacity: m.baseColor[3],
      alphaTest: m.alphaMode === "mask" ? m.alphaCutoff : 0,
      side: THREE.DoubleSide,
      // Lo translúcido no tapa lo que tiene detrás ni a sí mismo
      depthWrite: m.alphaMode !== "blend",
    };
    let material: THREE.Material;
    if (m.unlit) {
      material = new THREE.MeshBasicMaterial(common);
    } else {
      const metalRough = map(m.maps.metallicRoughness, false);
      const transmission = m.transmission ?? 0;
      const clearcoat = m.clearcoat ?? 0;
      const physical = transmission > 0 || clearcoat > 0 || (m.ior ?? 1.5) !== 1.5;
      const Standard = physical ? THREE.MeshPhysicalMaterial : THREE.MeshStandardMaterial;
      material = new Standard({
        ...common,
        ...(physical
          ? {
              transmission,
              ior: m.ior ?? 1.5,
              thickness: m.thickness ?? 0,
              // El vidrio grueso se tiñe con su color (como lo exporta el glTF)
              ...((m.thickness ?? 0) > 0 ? { attenuationColor: color.clone(), attenuationDistance: m.thickness! * 1.5 } : {}),
              clearcoat,
              clearcoatRoughness: m.clearcoatRoughness ?? 0,
              // Lo que atraviesa la luz no se mezcla por transparencia: la transmisión ya lo resuelve
              transparent: m.alphaMode === "blend" && transmission === 0,
            }
          : {}),
        metalness: m.metallic,
        roughness: m.roughness,
        // glTF guarda rugosidad en G y metal en B, como lee Three
        metalnessMap: metalRough,
        roughnessMap: metalRough,
        normalMap: map(m.maps.normal, false),
        // Sin tangentes Three usa derivadas de pantalla, con Y opuesto a glTF
        normalScale: new THREE.Vector2(m.normalScale, -m.normalScale),
        aoMap: map(m.maps.occlusion, false),
        aoMapIntensity: m.occlusionStrength,
        emissive: new THREE.Color().setRGB(m.emissive[0], m.emissive[1], m.emissive[2]),
        emissiveMap: map(m.maps.emissive, true),
      });
    }
    material.name = m.name;
    material.userData.sceneMaterial = true;
    setAutoSmooth(material, this.autoSmooth());
    return material;
  }

  private applyTextures(material: THREE.MeshStandardMaterial, geometry: THREE.BufferGeometry): void {
    material.map?.dispose();
    material.normalMap?.dispose();
    const hasUv = geometry.getAttribute("uv") !== undefined;
    // Convención glTF: UV (0, 0) = esquina superior izquierda, sin voltear
    const texture = (image: ImageBitmap | undefined, srgb: boolean) => {
      if (!hasUv || !image) return null;
      const t = new THREE.Texture(image);
      t.flipY = false;
      t.wrapS = t.wrapT = THREE.RepeatWrapping;
      t.anisotropy = this.renderer.capabilities.getMaxAnisotropy();
      if (srgb) t.colorSpace = THREE.SRGBColorSpace;
      t.needsUpdate = true;
      return t;
    };
    material.map = texture(this.textures.base, true);
    material.normalMap = texture(this.textures.normal, false);
    // Sin atributo de tangentes Three usa derivadas de pantalla, con el eje Y
    // opuesto al de glTF (igual que GLTFLoader)
    material.normalScale.set(1, -1);
    material.color.set(material.map ? 0xffffff : 0x6272a4);
    material.needsUpdate = true;
  }

  loadSkeleton(data: SkeletonData): void {
    this.resetPose();
    const sameStructure =
      this.skeletonData !== null &&
      this.boneSpheres.length === data.bones.length &&
      data.bones.every((b, i) => b.parent === this.skeletonData!.bones[i].parent);
    if (!sameStructure) this.invalidateLod();
    this.skeletonData = data;
    // Misma estructura (mover un hueso, centrar, espejo): actualizar en el
    // lugar, así el gizmo sigue enganchado a su esfera durante el arrastre
    if (sameStructure) {
      data.bones.forEach((bone, i) => this.boneSpheres[i].position.set(...bone.position));
      this.updateBoneLines();
      this.refreshEstimatedWeights();
      this.buildRig();
      this.attachGizmo();
      return;
    }
    this.clearSkeleton();
    this.boneSpheres = [];
    this.clearInfluence();
    this.selectedSet = new Set([...this.selectedSet].filter((j) => j < data.bones.length));

    const bonesGroup = new THREE.Group();
    bonesGroup.name = "bones";
    this.skeletonGroup.add(bonesGroup);

    // Joint spheres. Siempre por delante de la malla ("In Front" de Blender):
    // el esqueleto va dentro del modelo y si no quedaría tapado
    const jointGeometry = new THREE.SphereGeometry(this.jointRadius(), 16, 16);
    const jointMaterial = new THREE.MeshBasicMaterial({ color: 0xffb86c, depthTest: false }); // Dracula orange
    const leafMaterial = new THREE.MeshBasicMaterial({ color: 0x50fa7b, depthTest: false }); // Dracula green

    for (let i = 0; i < data.bones.length; i++) {
      const bone = data.bones[i];
      const material = bone.isLeaf ? leafMaterial.clone() : jointMaterial.clone();
      const sphere = new THREE.Mesh(jointGeometry, material);
      sphere.position.set(bone.position[0], bone.position[1], bone.position[2]);
      sphere.userData.boneName = bone.name;
      sphere.userData.boneIndex = i;
      sphere.userData.isLeaf = bone.isLeaf;
      sphere.renderOrder = 6;
      bonesGroup.add(sphere);
      this.boneSpheres.push(sphere);
    }

    // Bone lines
    const linePoints: number[] = [];
    for (const [parentIdx, childIdx] of data.edges) {
      const parent = data.bones[parentIdx];
      const child = data.bones[childIdx];
      linePoints.push(
        parent.position[0], parent.position[1], parent.position[2],
        child.position[0], child.position[1], child.position[2]
      );
    }

    if (linePoints.length > 0) {
      const lineGeometry = new THREE.BufferGeometry();
      lineGeometry.setAttribute("position", new THREE.Float32BufferAttribute(linePoints, 3));
      const lineMaterial = new THREE.LineBasicMaterial({
        color: 0xffb86c,
        linewidth: 2,
        depthTest: false,
      });
      const lines = new THREE.LineSegments(lineGeometry, lineMaterial);
      lines.renderOrder = 5;
      lines.name = "boneLines";
      this.skeletonGroup.add(lines);
    }

    // Octaedros (u otra forma), uno por hueso (segmento padre → articulación)
    const shapes = new THREE.Group();
    shapes.name = "boneShapes";
    this.skeletonGroup.add(shapes);
    this.shapeGeometry = boneShapeGeometries();
    const octahedron = this.shapeGeometry.octahedral.fill;
    const octahedronEdges = this.shapeGeometry.octahedral.edges;
    this.boneShapes = data.edges.map(([, child]) => {
      const fill = new THREE.Mesh(
        octahedron,
        new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.35, depthTest: false, depthWrite: false, side: THREE.DoubleSide })
      );
      fill.renderOrder = 4;
      const edges = new THREE.LineSegments(octahedronEdges, new THREE.LineBasicMaterial({ depthTest: false }));
      edges.renderOrder = 5;
      shapes.add(fill, edges);
      return { bone: child, fill, edges };
    });
    this.applyBoneDisplay();

    this.skeletonGroup.visible = this.settings.showSkeleton && !this.cloudFocus;
    // Las esferas son nuevas: volver a marcar (y enganchar) la seleccionada
    if (this.selectedBoneIndex >= 0 && this.selectedBoneIndex < this.boneSpheres.length) {
      this.selectBone(this.selectedBoneIndex, false);
    }
    // Sin modelo, el esqueleto es lo que hay que encuadrar
    if (!this.currentMesh) this.fitCamera();
    this.buildRig();
    this.attachGizmo();
  }

  /** Radio de las esferas de las articulaciones, proporcional a la malla (o al esqueleto, sin malla) */
  private jointRadius(): number {
    const size = this.currentMesh
      ? new THREE.Box3().setFromObject(this.currentMesh).getSize(new THREE.Vector3())
      : this.skeletonBox()?.getSize(new THREE.Vector3());
    return size ? Math.max(size.length() * 0.012, 1e-4) : 0.02;
  }

  /** Caja de las articulaciones en reposo, en el espacio del visor */
  private skeletonBox(): THREE.Box3 | null {
    const bones = this.skeletonData?.bones;
    if (!bones || bones.length === 0) return null;
    const box = new THREE.Box3();
    for (const b of bones) box.expandByPoint(new THREE.Vector3(...b.position));
    return box.applyMatrix4(this.meshGroup.matrixWorld);
  }

  /** Redibuja las líneas de los huesos con las posiciones de las esferas */
  private updateBoneLines(): void {
    const lines = this.skeletonGroup.getObjectByName("boneLines") as THREE.LineSegments | undefined;
    if (!lines || !this.skeletonData) return;
    const attr = lines.geometry.getAttribute("position") as THREE.BufferAttribute;
    this.skeletonData.edges.forEach(([parent, child], k) => {
      const a = this.boneSpheres[parent].position;
      // Solo los huesos dibujados como línea (y visibles) tienen segmento
      const stick = this.boneShapeOf(child) === "stick" && !this.isJointHidden(child);
      const b = stick ? this.boneSpheres[child].position : a;
      attr.setXYZ(2 * k, a.x, a.y, a.z);
      attr.setXYZ(2 * k + 1, b.x, b.y, b.z);
    });
    attr.needsUpdate = true;
    lines.geometry.computeBoundingSphere();

    const up = new THREE.Vector3(0, 1, 0);
    const dir = new THREE.Vector3();
    this.skeletonData.edges.forEach(([parent, child], k) => {
      const shape = this.boneShapes[k];
      if (!shape) return;
      const a = this.boneSpheres[parent].position;
      dir.subVectors(this.boneSpheres[child].position, a);
      const length = dir.length();
      if (length > 0) dir.divideScalar(length);
      for (const o of [shape.fill, shape.edges]) {
        o.position.copy(a);
        o.scale.setScalar(Math.max(length, 1e-9));
        if (length > 0) o.quaternion.setFromUnitVectors(up, dir);
      }
    });
  }

  /**
   * Colores de los octaedros: el propio de cada hueso con la vista de todos
   * los pesos, violeta el elegido, naranja el resto
   */
  private recolorBoneShapes(): void {
    const byBone = this.settings.showWeights && this.settings.selectedBone < 0 && this.displayWeights() !== null;
    for (const { bone, fill, edges } of this.boneShapes) {
      const own = this.rigDisplay?.colors[bone];
      const color =
        bone === this.selectedBoneIndex
          ? new THREE.Color(0xbd93f9)
          : this.selectedSet.has(bone)
            ? new THREE.Color(0xff79c6)
            : byBone
              ? boneColor(bone)
              : new THREE.Color(own ?? 0xffb86c);
      (fill.material as THREE.MeshBasicMaterial).color.copy(color);
      (edges.material as THREE.LineBasicMaterial).color.copy(color);
    }
    const lines = this.skeletonGroup.getObjectByName("boneLines") as THREE.LineSegments | undefined;
    if (lines && this.skeletonData) {
      const colors: number[] = [];
      const c = new THREE.Color();
      for (const [, child] of this.skeletonData.edges) {
        const own = this.rigDisplay?.colors[child];
        c.set(child === this.selectedBoneIndex ? 0xbd93f9 : this.selectedSet.has(child) ? 0xff79c6 : (own ?? 0xffb86c));
        colors.push(c.r, c.g, c.b, c.r, c.g, c.b);
      }
      lines.geometry.setAttribute("color", new THREE.Float32BufferAttribute(colors, 3));
      const material = lines.material as THREE.LineBasicMaterial;
      if (!material.vertexColors) {
        material.vertexColors = true;
        material.color.setHex(0xffffff);
        material.needsUpdate = true;
      }
    }
  }

  /** Forma de un hueso: la propia (rig) o la de la barra del visor */
  private boneShapeOf(bone: number): BoneShape {
    return this.rigDisplay?.shapes[bone] ?? (this.settings.boneDisplay === "stick" ? "stick" : "octahedral");
  }

  /** Forma y visibilidad de cada hueso (y de su articulación) */
  private applyBoneDisplay(): void {
    const shapes = this.skeletonGroup.getObjectByName("boneShapes");
    const lines = this.skeletonGroup.getObjectByName("boneLines");
    if (shapes) shapes.visible = true;
    if (lines) lines.visible = true;
    const geometries = this.shapeGeometry;
    for (const shape of this.boneShapes) {
      const kind = this.boneShapeOf(shape.bone);
      const visible = kind !== "stick" && !this.isJointHidden(shape.bone);
      if (geometries && kind !== "stick" && shape.fill.geometry !== geometries[kind].fill) {
        shape.fill.geometry = geometries[kind].fill;
        shape.edges.geometry = geometries[kind].edges;
      }
      shape.fill.visible = visible;
      shape.edges.visible = visible;
    }
    this.boneSpheres.forEach((sphere, i) => (sphere.visible = !this.isJointHidden(i)));
    this.updateBoneLines();
    this.recolorBoneShapes();
  }

  /**
   * Pose de prueba: gira la articulación `joint` hasta `rotation` (su giro
   * acumulado, en el espacio de la malla, como el del gizmo) y deforma la
   * malla con los pesos (skinning lineal), para ver si los pesos doblan bien.
   * Los giros se encadenan: girar el hombro y después el codo suma los dos.
   * El peso de un hueso es el de su segmento padre → hueso, así que cada
   * vértice sigue a la articulación de la que cuelga su hueso.
   */
  private applyPose(joint: number, rotation: THREE.Quaternion): void {
    const mesh = this.meshData;
    const weights = this.weightsData;
    const skeleton = this.skeletonData;
    if (!mesh || !weights || !skeleton || weights.numVertices * 3 !== mesh.positions.length) return;
    this.pose ??= { positions: mesh.positions.slice(), normals: mesh.normals.slice(), rotations: new Map() };
    // Lo que ya gira el padre no es de esta articulación
    const parent = skeleton.bones[joint].parent;
    const parentWorld = parent !== null ? this.boneSpheres[parent].quaternion.clone() : new THREE.Quaternion();
    this.pose.rotations.set(joint, parentWorld.invert().multiply(rotation).normalize());
    this.updatePose();
  }

  /** Aplica los giros de la pose de prueba a la malla y a las articulaciones */
  private updatePose(forceCpu = false): void {
    const t0 = performance.now();
    this.updatePoseNow(forceCpu);
    perfMark(this.posePreview?.hidden && !forceCpu ? "visor: pose (GPU)" : "visor: pose (CPU)", performance.now() - t0);
  }

  private updatePoseNow(forceCpu: boolean): void {
    const mesh = this.meshData;
    const weights = this.weightsData;
    const skeleton = this.skeletonData;
    const pose = this.pose;
    if (!mesh || !weights || !skeleton || !pose || weights.numVertices * 3 !== mesh.positions.length) return;
    const bones = skeleton.bones;

    // Transformación de cada articulación (x → Q·x + t), de la raíz a las puntas
    const rotations: (THREE.Quaternion | undefined)[] = new Array(bones.length);
    const offsets: (THREE.Vector3 | undefined)[] = new Array(bones.length);
    const solve = (b: number): void => {
      if (rotations[b]) return;
      const parent = bones[b].parent;
      let q = new THREE.Quaternion();
      let t = new THREE.Vector3();
      if (parent !== null) {
        solve(parent);
        q = rotations[parent]!.clone();
        t = offsets[parent]!.clone();
      }
      const local = pose.rotations.get(b);
      if (local) {
        // Girar alrededor de la articulación en reposo: x → q·(x − c) + c
        const c = new THREE.Vector3(...bones[b].position);
        const pivot = c.clone().sub(c.clone().applyQuaternion(local));
        t.add(pivot.applyQuaternion(q));
        q.multiply(local);
      }
      rotations[b] = q;
      offsets[b] = t;
    };
    bones.forEach((_, b) => solve(b));
    // El segmento de un hueso cuelga de su padre
    const identity = new THREE.Quaternion();
    const zero = new THREE.Vector3();
    const segment = (b: number) => {
      const parent = bones[b]?.parent ?? null;
      return parent !== null ? { q: rotations[parent]!, t: offsets[parent]! } : { q: identity, t: zero };
    };

    const previewBones = forceCpu ? null : this.showPosePreview(weights, bones.length);
    if (previewBones) {
      // En la GPU: cada hueso lleva la transformación de su segmento; la CPU espera a que se suelte
      const one = new THREE.Vector3(1, 1, 1);
      bones.forEach((_, b) => {
        const { q, t } = segment(b);
        previewBones[b].matrixWorld.compose(t, q, one);
      });
      this.scheduleSettlePose();
      this.requestRender();
    } else {
      // Matriz del segmento de cada hueso, armada una vez (poseSkin.ts)
      const matrices = new Float64Array(bones.length * BONE_STRIDE);
      const moved = new Uint8Array(bones.length);
      bones.forEach((_, b) => {
        const { q, t } = segment(b);
        if (q === identity || (Math.abs(q.w) >= 1 - 1e-12 && t.lengthSq() === 0)) return;
        moved[b] = 1;
        rotationRows(q.x, q.y, q.z, q.w, matrices, b * BONE_STRIDE);
        matrices[b * BONE_STRIDE + 9] = t.x;
        matrices[b * BONE_STRIDE + 10] = t.y;
        matrices[b * BONE_STRIDE + 11] = t.z;
      });
      skinPose(pose.positions, pose.normals, weights.weights, weights.maxInfluences, weights.numVertices, matrices, moved, mesh.positions, mesh.normals);
      this.markMeshDirty();
    }

    // Cada articulación se mueve con su padre y lleva su giro acumulado (el gizmo parte de ahí)
    bones.forEach((bone, b) => {
      const sphere = this.boneSpheres[b];
      if (!sphere) return;
      const { q, t } = segment(b);
      sphere.position.set(...bone.position).applyQuaternion(q).add(t);
      sphere.quaternion.copy(rotations[b]!);
    });
    this.updateBoneLines();
  }

  /** Vuelve a la pose de reposo (malla y esqueleto) */
  resetPose(): void {
    this.disposePosePreview();
    const pose = this.pose;
    this.pose = null;
    if (!pose) return;
    if (this.meshData && this.meshData.positions.length === pose.positions.length) {
      this.meshData.positions.set(pose.positions);
      this.meshData.normals.set(pose.normals);
      this.markMeshDirty();
    }
    if (this.skeletonData) {
      this.skeletonData.bones.forEach((bone, b) => {
        this.boneSpheres[b]?.position.set(...bone.position);
        this.boneSpheres[b]?.quaternion.identity();
      });
      this.updateBoneLines();
    }
  }

  /**
   * Muestra (armándola si hace falta) la malla con skin de la vista previa en
   * lugar de la malla visible; devuelve sus huesos, o `null` si no se puede
   * (sin malla a la vista): entonces se deforma en CPU como siempre
   */
  private showPosePreview(weights: WeightsData, numBones: number): THREE.Bone[] | null {
    const pose = this.pose;
    const source = this.weightsMesh?.visible ? this.weightsMesh : this.currentMesh?.visible ? this.currentMesh : null;
    if (!pose || !source?.parent) return null;
    let preview = this.posePreview;
    if (preview && (preview.source !== source || preview.weights !== weights || preview.rest !== pose.positions || preview.bones.length !== numBones)) {
      this.disposePosePreview();
      preview = null;
    }
    if (!preview) {
      const numVertices = pose.positions.length / 3;
      // Sin pasar el peso de los huesos que no deforman: igual que el cálculo en CPU
      const targets = Array.from({ length: numBones }, (_, b) => b);
      const { skinIndex, skinWeight } = skinAttributes(weights, numVertices, numBones, targets);
      // Comparte todo con la malla visible (colores de pesos, UV…) menos la posición y la normal de reposo
      const geometry = new THREE.BufferGeometry();
      for (const [name, attribute] of Object.entries(source.geometry.attributes)) {
        if (name !== "position" && name !== "normal") geometry.setAttribute(name, attribute);
      }
      geometry.setAttribute("position", new THREE.BufferAttribute(pose.positions, 3));
      geometry.setAttribute("normal", new THREE.BufferAttribute(pose.normals, 3));
      geometry.setIndex(source.geometry.index);
      for (const group of source.geometry.groups) geometry.addGroup(group.start, group.count, group.materialIndex);
      geometry.setAttribute("skinIndex", new THREE.Uint16BufferAttribute(skinIndex, 4));
      geometry.setAttribute("skinWeight", new THREE.Float32BufferAttribute(skinWeight, 4));
      // Huesos sueltos (fuera de la escena): su matriz es directamente x → q·x + t en el espacio de la malla
      const bones = Array.from({ length: numBones }, () => new THREE.Bone());
      const skeleton = new THREE.Skeleton(bones, bones.map(() => new THREE.Matrix4()));
      const mesh = new THREE.SkinnedMesh(geometry, source.material);
      mesh.bindMode = THREE.DetachedBindMode;
      mesh.bind(skeleton, new THREE.Matrix4());
      mesh.frustumCulled = false;
      mesh.position.copy(source.position);
      mesh.quaternion.copy(source.quaternion);
      mesh.scale.copy(source.scale);
      mesh.renderOrder = source.renderOrder;
      mesh.visible = false;
      source.parent.add(mesh);
      preview = this.posePreview = { source, weights, rest: pose.positions, mesh, bones, hidden: null };
    }
    if (!preview.hidden) {
      const shown = [this.currentMesh, this.weightsMesh, this.currentWireframe].filter((o): o is THREE.Mesh => !!o?.visible);
      preview.hidden = shown.map((object) => ({ object, visible: object.visible }));
      shown.forEach((object) => (object.visible = false));
      preview.mesh.visible = true;
    }
    return preview.bones;
  }

  /** La pose se queda quieta un momento: se calcula en CPU */
  private scheduleSettlePose(): void {
    if (this.poseSettleTimer !== null) clearTimeout(this.poseSettleTimer);
    this.poseSettleTimer = window.setTimeout(() => {
      this.poseSettleTimer = null;
      this.settlePose();
    }, 200);
  }

  /** Pasa de la vista previa en GPU a la malla posada en CPU (lo que leen elegir, pintar y medir) */
  private settlePose(): void {
    if (this.poseSettleTimer !== null) {
      clearTimeout(this.poseSettleTimer);
      this.poseSettleTimer = null;
    }
    const preview = this.posePreview;
    if (!preview?.hidden) return;
    if (this.pose) this.updatePose(true);
    this.restorePosePreview();
    this.requestRender();
  }

  /** Vuelve a mostrar lo que tapaba la vista previa */
  private restorePosePreview(): void {
    const preview = this.posePreview;
    if (!preview?.hidden) return;
    preview.mesh.visible = false;
    preview.hidden.forEach(({ object, visible }) => (object.visible = visible));
    preview.hidden = null;
  }

  private disposePosePreview(): void {
    if (this.poseSettleTimer !== null) {
      clearTimeout(this.poseSettleTimer);
      this.poseSettleTimer = null;
    }
    const preview = this.posePreview;
    if (!preview) return;
    this.restorePosePreview();
    preview.mesh.parent?.remove(preview.mesh);
    // Solo lo propio (los atributos compartidos y el material son de la malla visible)
    preview.mesh.geometry.deleteAttribute("skinIndex");
    preview.mesh.geometry.deleteAttribute("skinWeight");
    preview.mesh.skeleton.dispose();
    this.posePreview = null;
  }

  /** Dibujador WebGL aparte para el render de imagen cuando el visor usa el nuevo, y sus reflejos */
  private stillRenderer: THREE.WebGLRenderer | null = null;
  private stillEnvironment: THREE.Texture | null = null;
  private webglStillRenderer(): THREE.WebGLRenderer {
    if (!this.stillRenderer) {
      const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true, preserveDrawingBuffer: true });
      configureRenderer(renderer);
      renderer.setPixelRatio(1);
      const pmrem = new THREE.PMREMGenerator(renderer);
      this.stillEnvironment = pmrem.fromScene(new RoomEnvironment(), 0.04).texture;
      pmrem.dispose();
      this.stillRenderer = renderer;
    }
    return this.stillRenderer;
  }

  /** Hay una pose de prueba aplicada */
  isPosed(): boolean {
    return this.pose !== null;
  }

  private markMeshDirty(): void {
    // Los vértices se movieron (posar): la rejilla del pincel se rearma al pintar
    this.paintGrid = null;
    for (const mesh of [this.currentMesh, this.weightsMesh]) {
      if (!mesh) continue;
      mesh.geometry.getAttribute("position").needsUpdate = true;
      mesh.geometry.getAttribute("normal").needsUpdate = true;
      mesh.geometry.computeBoundingSphere();
      markBvhStale(mesh); // los vértices cambiaron: el BVH se ajusta (refit) en el próximo picking
    }
  }

  /** Quita el esqueleto (y el rig que lo usa) del visor */
  unloadSkeleton(): void {
    if (!this.skeletonData) return;
    this.resetPose();
    this.disposeRig();
    this.clearSkeleton();
    this.invalidateLod();
    this.boneSpheres = [];
    this.skeletonData = null;
    this.clearInfluence();
    this.selectedBoneIndex = -1;
    this.selectedSet.clear();
    this.updateAxesHelper();
    this.applySettings();
    this.attachGizmo();
  }

  /** Quita los pesos: sin heatmap ni rig */
  unloadWeights(): void {
    if (!this.weightsData) return;
    this.resetPose();
    this.disposeRig();
    this.invalidateLod();
    this.weightsData = null;
    if (this.weightsMesh) {
      this.meshGroup.remove(this.weightsMesh);
      disposeBvh(this.weightsMesh);
      this.weightsMesh.geometry.dispose();
      (this.weightsMesh.material as THREE.Material).dispose();
      this.weightsMesh = null;
    }
    this.applySettings();
    this.attachGizmo();
  }

  loadWeights(data: WeightsData): void {
    this.resetPose();
    this.invalidateLod();
    this.weightsData = data;
    this.applySettings();
    this.buildRig();
    // Con pesos, Rotar pasa a probar poses por articulación
    this.attachGizmo();
  }

  updateSettings(settings: Partial<ViewerSettings>): void {
    const texturesChanged = settings.showTextures !== undefined && settings.showTextures !== this.settings.showTextures;
    this.settings = { ...this.settings, ...settings };
    if (texturesChanged) this.refreshMeshMaterial();
    this.applySettings();
  }

  /**
   * Modo de orientación: con "floor" se dibujan los planos candidatos (verdes
   * los estables); con "front" y "point" se elige un punto de la superficie.
   */
  setPlacementMode(mode: PlacementMode | null, candidates: FloorCandidate[] = []): void {
    this.placementMode = mode;
    this.canvas.style.cursor = mode ? "crosshair" : "default";
    // Al elegir piso, frente u origen el gizmo del modelo estorba
    this.attachGizmo();
    for (const child of [...this.placementGroup.children]) {
      this.placementGroup.remove(child);
      if (child instanceof THREE.Mesh || child instanceof THREE.LineLoop) {
        child.geometry.dispose();
        (child.material as THREE.Material).dispose();
      }
    }
    this.placementPlanes = [];
    this.hoveredPlane = -1;
    if (mode !== "floor") return;

    // Un poco hacia afuera para que no parpadee contra la malla
    const size = this.meshData ? boundsAfter(this.meshData.positions).getSize(new THREE.Vector3()).length() : 1;
    for (const c of candidates) {
      const normal = new THREE.Vector3(...c.normal);
      const lift = normal.clone().multiplyScalar(size * 2e-3);
      const ring = c.polygon.map((p) => new THREE.Vector3(...p).add(lift));
      const fan: number[] = [];
      for (let i = 1; i + 1 < ring.length; i++) {
        for (const p of [ring[0], ring[i], ring[i + 1]]) fan.push(p.x, p.y, p.z);
      }
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("position", new THREE.Float32BufferAttribute(fan, 3));
      const plane = new THREE.Mesh(
        geometry,
        new THREE.MeshBasicMaterial({
          color: c.stable ? 0x50fa7b : 0xff5555,
          transparent: true,
          opacity: this.planeOpacity(c.stable, false),
          side: THREE.DoubleSide,
          depthWrite: false,
        })
      );
      plane.userData.stable = c.stable;
      plane.renderOrder = 998;
      this.placementPlanes.push(plane);
      this.placementGroup.add(plane);
      const outline = new THREE.LineLoop(
        new THREE.BufferGeometry().setFromPoints(ring),
        new THREE.LineBasicMaterial({ color: c.stable ? 0x50fa7b : 0xff5555, transparent: true, opacity: 0.6 })
      );
      this.placementGroup.add(outline);
    }
  }

  /**
   * Articulados (Fabricar → Articular → Probar): cada pieza como malla aparte, de su color, en
   * lugar del modelo. `null` las quita y vuelve a mostrar el modelo
   */
  setArticulatedPreview(pieces: { positions: Float32Array; indices: Uint32Array }[] | null): void {
    this.setArticulatedGizmo(null);
    if (this.articGroup) {
      this.meshGroup.remove(this.articGroup);
      for (const m of this.articMeshes) {
        m.geometry.dispose();
        (m.material as THREE.Material).dispose();
      }
      this.articGroup = null;
      this.articMeshes = [];
    }
    if (pieces) {
      const group = new THREE.Group();
      this.articMeshes = pieces.map((piece, i) => {
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute("position", new THREE.BufferAttribute(piece.positions, 3));
        geometry.setIndex(new THREE.BufferAttribute(piece.indices, 1));
        geometry.computeVertexNormals();
        const color = new THREE.Color().setHSL((i * 0.618034) % 1, 0.55, 0.58);
        const mesh = new THREE.Mesh(geometry, new THREE.MeshStandardMaterial({ color, roughness: 0.6, metalness: 0.05 }));
        mesh.userData.color = color.clone();
        mesh.matrixAutoUpdate = false;
        group.add(mesh);
        return mesh;
      });
      this.articGroup = group;
      this.meshGroup.add(group);
    }
    if (this.currentMesh) this.currentMesh.visible = this.settings.showMesh && !this.settings.showWeights && !this.articGroup;
    this.requestRender();
  }

  /** Pose de las piezas: una matriz por pieza (por columnas, coordenadas de la malla); las que chocan, en rojo */
  setArticulatedPose(matrices: ArrayLike<number>[], colliding: ReadonlySet<number>): void {
    this.articMeshes.forEach((mesh, i) => {
      const m = matrices[i];
      if (m) mesh.matrix.fromArray(m as number[]);
      else mesh.matrix.identity();
      mesh.matrixWorldNeedsUpdate = true;
      (mesh.material as THREE.MeshStandardMaterial).color.copy(colliding.has(i) ? new THREE.Color(0xff3b3b) : mesh.userData.color);
    });
    this.requestRender();
  }

  /**
   * Manija para girar una articulación: en su centro y con sus ejes (X = eje de la bisagra o lado de
   * referencia, Z = hacia la parte que cuelga). La bisagra solo muestra su eje; el giro, el de Z
   */
  setArticulatedGizmo(gizmo: { joint: number; position: [number, number, number]; quaternion: [number, number, number, number]; kind: string } | null): void {
    if (this.articGizmo && (!gizmo || gizmo.joint !== this.articGizmo.joint)) {
      const { object, controls } = this.articGizmo;
      controls.detach();
      this.scene.remove(controls.getHelper());
      controls.dispose();
      this.meshGroup.remove(object);
      this.articGizmo = null;
    }
    if (!gizmo) {
      this.requestRender();
      return;
    }
    if (!this.articGizmo) {
      const object = new THREE.Group();
      this.meshGroup.add(object);
      const controls = new TransformControls(this.camera, this.canvas);
      controls.setSize(0.8);
      controls.setSpace("local");
      controls.setMode("rotate");
      controls.attach(object);
      this.scene.add(controls.getHelper());
      const emit = (done: boolean) => {
        const g = this.articGizmo;
        if (!g) return;
        const q = g.object.quaternion;
        this.callbacks.onArticulatedRotate?.(g.joint, [q.x, q.y, q.z, q.w], done);
      };
      controls.addEventListener("change", () => this.requestRender());
      controls.addEventListener("objectChange", () => emit(false));
      controls.addEventListener("dragging-changed", (event) => {
        this.controls.enabled = !event.value;
        if (!event.value) emit(true);
      });
      this.articGizmo = { object, controls, joint: gizmo.joint };
    }
    const { object, controls } = this.articGizmo;
    controls.showX = gizmo.kind !== "swivel";
    controls.showY = gizmo.kind === "ball" || gizmo.kind === "link";
    controls.showZ = gizmo.kind !== "hinge";
    if (!controls.dragging) {
      object.position.set(...gizmo.position);
      object.quaternion.set(...gizmo.quaternion);
    }
    this.requestRender();
  }

  /**
   * Franjas de las articulaciones: los anillos de sus dos cortes (naranja la elegida, celeste las
   * demás, rojo las que no sirven) y, en la elegida, una manija para moverla o girarla. Al soltar la
   * manija avisa `onBandMoved`; la franja nueva llega después con otra llamada
   */
  setBands(bands: BandOverlay[] | null, selected: number | null, mode: "translate" | "rotate" = "translate"): void {
    if (this.bandGroup) {
      this.meshGroup.remove(this.bandGroup);
      this.bandGroup.traverse((o) => {
        if (o instanceof THREE.Mesh || o instanceof THREE.LineLoop) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
      this.bandGroup = null;
    }
    const keepGizmo = this.bandGizmo && selected === this.bandGizmo.index && bands?.[selected];
    if (this.bandGizmo && !keepGizmo) {
      const { object, controls } = this.bandGizmo;
      controls.detach();
      this.scene.remove(controls.getHelper());
      controls.dispose();
      this.meshGroup.remove(object);
      this.bandGizmo = null;
    }
    if (bands?.length) {
      const group = new THREE.Group();
      bands.forEach((band, i) => {
        const color = band.issue ? 0xff5555 : i === selected ? 0xffa64d : 0x5fc8ff;
        for (const ring of band.rings) {
          if (ring.length < 3) continue;
          const pts = ring.map((p) => new THREE.Vector3(...p));
          const line = new THREE.LineLoop(
            new THREE.BufferGeometry().setFromPoints(pts),
            new THREE.LineBasicMaterial({ color, transparent: true, opacity: 0.95, depthTest: false }),
          );
          line.renderOrder = 999;
          group.add(line);
          // Relleno suave desde el centro del contorno para que se vea dónde corta
          const c = pts.reduce((a, p) => a.add(p), new THREE.Vector3()).multiplyScalar(1 / pts.length);
          const fan: THREE.Vector3[] = [];
          for (let k = 0; k < pts.length; k++) fan.push(c, pts[k], pts[(k + 1) % pts.length]);
          const fill = new THREE.Mesh(
            new THREE.BufferGeometry().setFromPoints(fan),
            new THREE.MeshBasicMaterial({ color, transparent: true, opacity: i === selected ? 0.22 : 0.12, side: THREE.DoubleSide, depthWrite: false }),
          );
          fill.renderOrder = 998;
          group.add(fill);
        }
      });
      this.bandGroup = group;
      this.meshGroup.add(group);
    }
    const band = selected !== null ? bands?.[selected] : undefined;
    if (band && selected !== null) {
      const placeGizmo = (object: THREE.Object3D) => {
        object.position.set(...band.center);
        object.quaternion.setFromUnitVectors(new THREE.Vector3(0, 0, 1), new THREE.Vector3(...band.normal).normalize());
      };
      if (this.bandGizmo) {
        if (!this.bandGizmo.controls.dragging) placeGizmo(this.bandGizmo.object);
        this.bandGizmo.controls.setMode(mode);
      } else {
        const object = new THREE.Group();
        placeGizmo(object);
        this.meshGroup.add(object);
        const controls = new TransformControls(this.camera, this.canvas);
        controls.setSize(0.6);
        controls.setSpace("local");
        controls.attach(object);
        controls.setMode(mode);
        this.scene.add(controls.getHelper());
        controls.addEventListener("change", () => this.requestRender());
        controls.addEventListener("dragging-changed", (event) => {
          this.controls.enabled = !event.value;
          if (event.value || !this.bandGizmo) return;
          const o = this.bandGizmo.object;
          const n = new THREE.Vector3(0, 0, 1).applyQuaternion(o.quaternion).normalize();
          this.callbacks.onBandMoved?.(this.bandGizmo.index, [o.position.x, o.position.y, o.position.z], [n.x, n.y, n.z]);
        });
        this.bandGizmo = { object, controls, index: selected };
      }
    }
    this.requestRender();
  }

  /** Dibuja los planos de corte como recuadros translúcidos (esquinas en coordenadas de la malla); `null` los quita */
  setCutPlanes(planes: { corners: [number, number, number][] }[] | null): void {
    if (this.cutPlanes) {
      this.meshGroup.remove(this.cutPlanes);
      this.cutPlanes.traverse((o) => {
        if (o instanceof THREE.Mesh || o instanceof THREE.LineLoop) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
      this.cutPlanes = null;
    }
    if (!planes?.length) return;
    const group = new THREE.Group();
    for (const plane of planes) {
      const c = plane.corners.map((p) => new THREE.Vector3(...p));
      const fill = new THREE.BufferGeometry().setFromPoints([c[0], c[1], c[2], c[0], c[2], c[3]]);
      const mesh = new THREE.Mesh(fill, new THREE.MeshBasicMaterial({ color: 0x50a8ff, transparent: true, opacity: 0.18, side: THREE.DoubleSide, depthWrite: false }));
      mesh.renderOrder = 997;
      group.add(mesh);
      const outline = new THREE.LineLoop(new THREE.BufferGeometry().setFromPoints(c), new THREE.LineBasicMaterial({ color: 0x50a8ff, transparent: true, opacity: 0.9, depthTest: false }));
      outline.renderOrder = 998;
      group.add(outline);
    }
    this.cutPlanes = group;
    this.meshGroup.add(group);
  }

  /** Muestra el gcode laminado sobre su cama (en lugar del modelo); `null` vuelve al modelo */
  setGcodePreview(data: GcodePreview | null, options: GcodeViewOptions): void {
    if (data !== this.gcodeData) {
      if (this.gcodeView) {
        this.scene.remove(this.gcodeView.group);
        this.gcodeView.dispose();
        this.gcodeView = null;
      }
      this.gcodeData = data;
      if (data) {
        const size = this.renderer.getSize(new THREE.Vector2());
        this.gcodeView = new GcodeView(data, size);
        this.scene.add(this.gcodeView.group);
        if (!this.gcodeHid) {
          this.gcodeHid = { mesh: this.meshGroup.visible };
          this.meshGroup.visible = false;
        }
        this.cameraRig.frame(this.gcodeView.bounds());
      } else if (this.gcodeHid) {
        this.meshGroup.visible = this.gcodeHid.mesh;
        this.gcodeHid = null;
        this.fitCamera();
      }
      this.placePrintBed();
    }
    this.gcodeView?.update(options);
  }

  /** Muestra la pieza preparada para resina sobre la pantalla (en lugar del modelo); `null` vuelve al modelo */
  setResinPreview(data: ResinViewData | null, options: ResinViewOptions): void {
    if (data !== this.resinData) {
      if (this.resinView) {
        this.scene.remove(this.resinView.group);
        this.resinView.dispose();
        this.resinView = null;
      }
      this.resinData = data;
      if (data) {
        this.renderer.localClippingEnabled = true;
        this.resinView = new ResinView(data);
        this.resinView.setPoints(this.resinPoints.points, this.resinPoints.skipped, !!this.resinEditor);
        this.resinView.setZones(this.resinPoints.zones, !!this.resinEditor, this.resinPoints.drains, this.resinPoints.drainRadius);
        this.scene.add(this.resinView.group);
        if (!this.resinHid) {
          this.resinHid = { mesh: this.meshGroup.visible };
          this.meshGroup.visible = false;
        }
        this.cameraRig.frame(this.resinView.bounds());
      } else if (this.resinHid) {
        this.meshGroup.visible = this.resinHid.mesh;
        this.resinHid = null;
        this.fitCamera();
      }
      this.placePrintBed();
    }
    this.resinView?.update(options);
  }

  /** Puntos de soporte de resina, zonas pintadas y drenajes; con `editor`, editarlos con clics según `tool` (se ven solo al editar) */
  setResinPoints(
    points: SupportPoint[],
    skipped: number[],
    editor: ((e: PointEdit) => void) | null,
    zones: SupportZone[] = [],
    tool: ResinTool = "points",
    drains: [number, number, number][] = [],
    drainRadius = 1.5,
  ): void {
    this.resinPoints = { points, skipped, zones, drains, drainRadius };
    this.resinTool = tool;
    this.resinEditor = editor;
    this.resinView?.setPoints(points, skipped, !!editor);
    this.resinView?.setZones(zones, !!editor, drains, drainRadius);
  }

  /** Clic al editar puntos de resina (sin arrastrar: arrastrar gira la vista) */
  private onResinClick(event: MouseEvent): boolean {
    if (!this.resinEditor || !this.resinView || event.button !== 0 || event.altKey) return false;
    const down = this.resinDown;
    if (Math.hypot(event.clientX - down.x, event.clientY - down.y) > 4) return true;
    this.raycaster.setFromCamera(this.getMousePosition(event), this.camera);
    const edit = this.resinView.pick(this.raycaster, this.resinTool);
    if (edit) this.resinEditor(edit);
    return true;
  }

  /** Marca puntos de la malla (coordenadas de la malla) con esferas rojas visibles a través de ella; `null` las quita */
  setPrintMarkers(points: [number, number, number][] | null): void {
    if (this.printMarkers) {
      this.meshGroup.remove(this.printMarkers);
      this.printMarkers.traverse((o) => {
        if (o instanceof THREE.Mesh) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
      this.printMarkers = null;
    }
    if (!points?.length || !this.meshData) return;
    const size = boundsAfter(this.meshData.positions).getSize(new THREE.Vector3()).length();
    const radius = Math.max(size * 0.006, 1e-6);
    const geometry = new THREE.SphereGeometry(radius, 10, 8);
    const material = new THREE.MeshBasicMaterial({ color: 0xff5555, transparent: true, opacity: 0.85, depthTest: false });
    const group = new THREE.Group();
    for (const p of points) {
      const dot = new THREE.Mesh(geometry, material);
      dot.position.set(...p);
      dot.renderOrder = 999;
      group.add(dot);
    }
    this.printMarkers = group;
    this.meshGroup.add(group);
  }

  private planeOpacity(stable: boolean, hovered: boolean): number {
    if (hovered) return 0.6;
    return stable ? 0.22 : 0.08;
  }

  resetView(): void {
    this.meshGroup.quaternion.identity();
    this.meshGroup.position.set(0, 0, 0);
    this.skeletonGroup.quaternion.identity();
    this.skeletonGroup.position.set(0, 0, 0);
    this.fitCamera();
  }

  setBoneEditMode(enabled: boolean): void {
    this.boneEditMode = enabled;
    if (enabled) this.ensureTransformControls();
    this.attachGizmo();
  }

  /** Centro del gizmo para girar y escalar (`spin`) y para mover (`move`); `null` = automático */
  setObjectPivots(spin: [number, number, number] | null, move: [number, number, number] | null): void {
    this.pivotSpin = spin && new THREE.Vector3(...spin);
    this.pivotMove = move && new THREE.Vector3(...move);
    this.attachGizmo();
  }

  /** Herramientas sobre el modelo entero (Preparar, Fabricar) o sobre el esqueleto */
  setObjectTools(enabled: boolean): void {
    if (enabled === this.objectTools) return;
    this.objectTools = enabled;
    this.attachGizmo();
  }

  /**
   * Colores del gizmo como en la vista (Z arriba): el eje vertical del visor
   * (Y) es Z, azul; el de profundidad (Z) es Y, verde. Los materiales son
   * compartidos entre asas: se cambian una vez cada uno.
   */
  private recolorGizmo(controls: TransformControls): void {
    const colors = new Map([
      [0xff0000, themeHex("axis-x")],
      [0x00ff00, themeHex("axis-z")],
      [0x0000ff, themeHex("axis-y")],
    ]);
    const seen = new Set<THREE.Material>();
    controls.getHelper().traverse((object) => {
      const material = (object as THREE.Mesh).material as THREE.MeshBasicMaterial | undefined;
      if (!material?.color || seen.has(material)) return;
      seen.add(material);
      const color = colors.get(material.color.getHex());
      if (color !== undefined) material.color.setHex(color);
    });
  }

  private gizmoMode(): "translate" | "rotate" | "scale" {
    return this.activeTool === "rotate" ? "rotate" : this.activeTool === "scale" ? "scale" : "translate";
  }

  /** El gizmo se crea la primera vez que una herramienta lo necesita */
  private ensureTransformControls(): TransformControls {
    if (this.transformControls) return this.transformControls;
    const controls = new TransformControls(this.camera, this.canvas);
    this.transformControls = controls;
    controls.setMode(this.gizmoMode());
    controls.setSize(0.5);
    this.recolorGizmo(controls);
    this.scene.add(controls.getHelper());
    this.applyTranslationSnap();
    // Resalta ejes al pasar el mouse sin pasar por métodos del visor
    controls.addEventListener("change", () => this.requestRender());
    // Solo arrastrar el gizmo es movimiento (el resaltado al pasar el mouse no)
    controls.addEventListener("objectChange", () => this.markMotion());

    controls.addEventListener("dragging-changed", (event) => {
      this.controls.enabled = !event.value;
      if (!event.value) this.settlePose();
      const object = controls.object;
      if (object === this.objectPivot) {
        if (event.value) this.objectDragStart = this.pivotMatrix(this.objectPivot);
        else this.commitObjectGizmo();
      } else if (object === this.posePivot) {
        if (event.value) this.startPoseGizmo();
        else this.commitPoseGizmo();
      } else if (this.selectedControl && object?.name === `control:${this.selectedControl}`) {
        if (event.value) this.controlDragStart = this.selectedControl;
        else {
          const id = this.controlDragStart;
          this.controlDragStart = null;
          if (id) this.callbacks.onControlPoseEdited?.(id);
          this.attachGizmo();
        }
      } else if (object === this.skeletonPivot) {
        if (event.value) this.pivotDragStart = this.boneSpheres.map((s) => s.position.clone());
        else this.commitSkeletonGizmo();
      }
    });

    controls.addEventListener("objectChange", () => {
      const object = controls.object;
      if (object && controls.getMode() === "translate") this.snapToVertex(object);
      if (object === this.objectPivot) {
        this.previewObjectGizmo();
        return;
      }
      if (object === this.posePivot) {
        this.previewPoseGizmo();
        return;
      }
      if (this.controlDragStart && object?.name === `control:${this.controlDragStart}`) {
        this.controlFromObject(this.controlDragStart);
        return;
      }
      if (object === this.skeletonPivot) {
        this.previewSkeletonGizmo();
        return;
      }
      if (this.selectedBoneIndex < 0 || !object) return;
      if (controls.getMode() === "rotate") {
        // Rotar una articulación con pesos calculados: pose de prueba
        this.applyPose(this.selectedBoneIndex, object.quaternion);
      } else {
        const pos = object.position;
        this.callbacks.onBoneMoved?.(this.selectedBoneIndex, [pos.x, pos.y, pos.z]);
      }
    });
    return controls;
  }

  /** Articulación activa; `single` deja solo esa elegida (si no, conserva la selección múltiple) */
  selectBone(index: number, single = true): void {
    this.selectedBoneIndex = index;
    if (single) this.selectedSet = new Set(index >= 0 ? [index] : []);
    if (index >= 0 && this.selectedControl) {
      this.selectedControl = null;
      this.recolorControls();
    }
    this.refreshSelectionColors();
    this.updateAxesHelper();
    this.attachGizmo();
  }

  /**
   * Herramienta que actúa sobre el esqueleto entero: Escalar siempre (escalar
   * una articulación no significa nada) y Rotar mientras no haya pesos para
   * probar poses
   */
  private wholeSkeletonTool(): "scale" | "rotate" | null {
    if (this.rig || this.boneSpheres.length === 0) return null;
    if (this.activeTool === "scale") return "scale";
    if (this.activeTool === "rotate" && !this.canPose()) return "rotate";
    return null;
  }

  /** Engancha el gizmo a lo que corresponde según la herramienta y la selección */
  private attachGizmo(): void {
    if (this.transformControls?.dragging) return;
    if (this.objectTools) {
      const wanted = ["move", "rotate", "scale"].includes(this.activeTool);
      if (!wanted || !this.currentMesh || this.placementMode) {
        this.transformControls?.detach();
        return;
      }
      const controls = this.ensureTransformControls();
      controls.setMode(this.gizmoMode());
      controls.setSize(0.9);
      this.placeObjectPivot();
      controls.attach(this.objectPivot);
      return;
    }
    const controls = this.transformControls;
    if (!controls) return;
    if (!this.boneEditMode) {
      controls.detach();
      return;
    }
    controls.setSize(0.5);
    if (this.wholeSkeletonTool()) {
      const pivot = this.skeletonPivot;
      if (pivot.parent !== this.skeletonGroup) this.skeletonGroup.add(pivot);
      pivot.position.copy(this.skeletonCenter());
      pivot.quaternion.identity();
      pivot.scale.setScalar(1);
      controls.attach(pivot);
      return;
    }
    const joint = this.selectedBoneIndex;
    const sphere = this.boneSpheres[joint];
    const rig = this.rig;
    const space = this.transformSpace === "global" ? "world" : "local";
    const control = rig && this.selectedControl ? this.controlObjects.find((c) => c.control.id === this.selectedControl) : undefined;
    if (control) {
      // Animación: el gizmo mueve o gira el dibujo del control; su pose sale de ahí
      if (this.activeTool !== "move" && this.activeTool !== "rotate") {
        controls.detach();
        return;
      }
      controls.setSpace(space);
      controls.attach(control.object);
      return;
    }
    if (sphere && rig) {
      // Animación: girar articulaciones con hijos; mover las que no tienen bloqueado el desplazamiento
      const can =
        this.isSelectable(joint) &&
        ((this.activeTool === "rotate" && this.jointBones(joint).length > 0) ||
          (this.activeTool === "move" && this.canTranslate(joint)));
      if (!can) {
        controls.detach();
        return;
      }
      const pivot = this.posePivot;
      if (pivot.parent !== this.scene) this.scene.add(pivot);
      sphere.getWorldPosition(pivot.position);
      if (this.transformSpace === "global") pivot.quaternion.identity();
      else {
        const own = this.transformSpace === "local" ? this.jointBones(joint)[0]?.quaternion ?? null : null;
        pivot.quaternion.copy(this.jointAxesWorld(joint, own));
      }
      pivot.scale.setScalar(1);
      controls.setSpace(space);
      controls.attach(pivot);
      return;
    }
    controls.setSpace("world");
    if (sphere) controls.attach(sphere);
    else controls.detach();
  }

  private pivotMatrix(object: THREE.Object3D): THREE.Matrix4 {
    return new THREE.Matrix4().compose(object.position, object.quaternion, object.scale);
  }

  /** Pivote del modelo: el elegido o, si no, centro de la caja para girar y de la base para mover y escalar */
  private placeObjectPivot(): void {
    const geometry = this.currentMesh!.geometry;
    if (!geometry.boundingBox) geometry.computeBoundingBox();
    const box = geometry.boundingBox!;
    const pivot = this.objectPivot;
    const custom = this.activeTool === "move" ? this.pivotMove : this.pivotSpin;
    if (custom) pivot.position.copy(custom);
    else {
      box.getCenter(pivot.position);
      if (this.activeTool !== "rotate") pivot.position.y = box.min.y;
    }
    pivot.quaternion.identity();
    pivot.scale.setScalar(1);
    if (pivot.parent !== this.scene) this.scene.add(pivot);
  }

  /** Cambio del pivote desde que empezó el arrastre */
  private objectDelta(): THREE.Matrix4 {
    return this.pivotMatrix(this.objectPivot).multiply(this.objectDragStart!.clone().invert());
  }

  /** Mientras se arrastra el gizmo del modelo: la malla lo sigue */
  private previewObjectGizmo(): void {
    if (!this.objectDragStart) return;
    const pivot = this.objectPivot;
    if (this.transformControls?.getMode() === "scale") {
      // apply_placement solo acepta escala pareja: manda el eje que más cambió
      const s = pivot.scale;
      const factor = [s.x, s.y, s.z].reduce((a, b) => (Math.abs(b - 1) > Math.abs(a - 1) ? b : a), 1);
      pivot.scale.setScalar(Math.max(factor, 0.01));
    }
    this.objectDelta().decompose(this.meshGroup.position, this.meshGroup.quaternion, this.meshGroup.scale);
  }

  private commitObjectGizmo(): void {
    if (!this.objectDragStart) return;
    const delta = this.objectDelta();
    this.objectDragStart = null;
    const identity = new THREE.Matrix4();
    if (delta.elements.every((v, i) => Math.abs(v - identity.elements[i]) < 1e-7)) {
      this.resetObjectPreview();
      return;
    }
    this.keepCamera = true;
    this.callbacks.onObjectTransformed?.(delta.toArray(), this.transformControls?.getMode() ?? "translate");
  }

  private resetObjectPreview(): void {
    this.meshGroup.position.set(0, 0, 0);
    this.meshGroup.quaternion.identity();
    this.meshGroup.scale.setScalar(1);
    this.meshGroup.updateMatrixWorld(true);
  }

  /** Deshace la vista previa del gizmo del modelo (la transformación no se aplicó) */
  clearObjectPreview(): void {
    this.keepCamera = false;
    this.resetObjectPreview();
    this.attachGizmo();
  }

  /** Animación: arranca un giro o desplazamiento de la selección con el gizmo */
  private startPoseGizmo(): void {
    const rig = this.rig;
    const joint = this.selectedBoneIndex;
    if (!rig || !rig.bones[joint]) return;
    this.poseDragStart = {
      joint,
      joints: this.posableSelection().map((j) => this.jointStart(j)),
      pivot: this.posePivot.position.clone(),
      pivotRotation: this.posePivot.quaternion.clone(),
    };
  }

  private previewPoseGizmo(): void {
    const start = this.poseDragStart;
    const rig = this.rig;
    if (!start || !rig) return;
    if (this.transformControls?.getMode() === "rotate") {
      // Giro en mundo desde que se agarró el gizmo
      const delta = this.posePivot.quaternion.clone().multiply(start.pivotRotation.clone().invert());
      for (const s of start.joints) if (s.rotation) this.rotateJoint(s.joint, s.rotation, delta);
      return;
    }
    this.translateJoints(start.joints, this.posePivot.position.clone().sub(start.pivot));
  }

  private commitPoseGizmo(): void {
    const start = this.poseDragStart;
    this.poseDragStart = null;
    if (start) this.callbacks.onPoseEdited?.(start.joints.map((s) => s.joint));
    this.attachGizmo();
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // MEDIR
  // ═══════════════════════════════════════════════════════════════════════════

  /** Clic con Medir: un punto de la superficie (Ctrl: el vértice más cercano) */
  private onMeasureDown(e: PointerEvent): void {
    this.raycaster.setFromCamera(this.getMousePosition(e), this.camera);
    const targets = this.meshGroup.children.filter(
      (o): o is THREE.Mesh =>
        o instanceof THREE.Mesh && o.visible && o !== this.currentWireframe && o !== this.rig?.wireframe
    );
    for (const m of targets) if (m === this.currentMesh || m === this.weightsMesh) ensureBvh(m);
    // Se mide sobre la malla completa, no sobre el LOD de la animación
    const hit = this.withFullMesh(() => this.raycaster.intersectObjects(targets, false)[0]);
    if (!hit) return;
    let point = hit.point.clone();
    if ((e.ctrlKey || e.metaKey) && hit.face) {
      const mesh = hit.object as THREE.Mesh;
      const v = new THREE.Vector3();
      let best = Infinity;
      for (const index of [hit.face.a, hit.face.b, hit.face.c]) {
        mesh.getVertexPosition(index, v).applyMatrix4(mesh.matrixWorld);
        const d = v.distanceToSquared(hit.point);
        if (d < best) {
          best = d;
          point = v.clone();
        }
      }
    }
    if (this.measurePoints.length >= 2) this.measurePoints = [];
    this.measurePoints.push(point);
    this.drawMeasure();
  }

  private clearMeasureGraphics(): void {
    for (const child of [...this.measureGroup.children]) {
      this.measureGroup.remove(child);
      const object = child as THREE.Mesh | THREE.Line;
      object.geometry.dispose();
      (object.material as THREE.Material).dispose();
    }
  }

  private clearMeasure(): void {
    const had = this.measurePoints.length > 0;
    this.measurePoints = [];
    this.clearMeasureGraphics();
    if (had) this.callbacks.onMeasure?.(null);
  }

  /** Puntos y línea por delante de la malla, y el texto con la distancia */
  private drawMeasure(): void {
    this.clearMeasureGraphics();
    const points = this.measurePoints;
    if (points.length === 0) return;
    const color = themeHex("yellow");
    const radius = this.jointRadius() * 0.6;
    for (const p of points) {
      const dot = new THREE.Mesh(
        new THREE.SphereGeometry(radius, 12, 12),
        new THREE.MeshBasicMaterial({ color, depthTest: false })
      );
      dot.position.copy(p);
      dot.renderOrder = 3;
      this.measureGroup.add(dot);
    }
    if (points.length < 2) {
      this.callbacks.onMeasure?.(tr("Medir: clic en el segundo punto"));
      return;
    }
    const line = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints(points),
      new THREE.LineBasicMaterial({ color, depthTest: false })
    );
    line.renderOrder = 3;
    this.measureGroup.add(line);

    const { metersPerUnit, unitMeters, unitLabel } = this.gridUnits;
    const toUnit = metersPerUnit / unitMeters;
    const format = (v: number) => `${Number((v * toUnit).toPrecision(4)).toLocaleString()} ${unitLabel}`;
    // Ejes como se muestran: Z es la altura (Y del visor)
    const d = points[1].clone().sub(points[0]);
    this.callbacks.onMeasure?.(
      tr("Distancia {d} · X {x} · Y {y} · Z {z}", { d: format(d.length()), x: format(Math.abs(d.x)), y: format(Math.abs(d.z)), z: format(Math.abs(d.y)) })
    );
  }

  /** Pivote del esqueleto entero, en el espacio de las articulaciones */
  private skeletonCenter(): THREE.Vector3 {
    const pivot = this.skeletonData?.pivot;
    if (pivot) return new THREE.Vector3(...pivot);
    return new THREE.Box3().setFromPoints(this.boneSpheres.map((s) => s.position)).getCenter(new THREE.Vector3());
  }

  /** Mientras se arrastra el gizmo del esqueleto: las articulaciones lo siguen */
  private previewSkeletonGizmo(): void {
    const start = this.pivotDragStart;
    if (!start) return;
    const pivot = this.skeletonPivot;
    const s = pivot.scale;
    // Un eje del gizmo escala solo ese eje: el esqueleto se escala parejo
    const factor = [s.x, s.y, s.z].reduce((a, b) => (Math.abs(b - 1) > Math.abs(a - 1) ? b : a), 1);
    const scale = Math.max(factor, 0.01);
    const offset = new THREE.Vector3();
    this.boneSpheres.forEach((sphere, i) => {
      offset.copy(start[i]).sub(pivot.position);
      if (this.transformControls?.getMode() === "scale") offset.multiplyScalar(scale);
      else offset.applyQuaternion(pivot.quaternion);
      sphere.position.copy(pivot.position).add(offset);
    });
    this.updateBoneLines();
  }

  private commitSkeletonGizmo(): void {
    this.pivotDragStart = null;
    const pivot = this.skeletonPivot;
    if (this.transformControls?.getMode() === "scale") {
      const s = pivot.scale;
      const factor = [s.x, s.y, s.z].reduce((a, b) => (Math.abs(b - 1) > Math.abs(a - 1) ? b : a), 1);
      if (Math.abs(factor - 1) > 1e-4) this.callbacks.onSkeletonTransformed?.({ scale: Math.max(factor, 0.01) });
    } else {
      const q = pivot.quaternion;
      if (Math.abs(q.w) < 1 - 1e-8) this.callbacks.onSkeletonTransformed?.({ rotation: [q.x, q.y, q.z, q.w] });
    }
    // Hasta que responda el backend quedan las posiciones de la vista previa
    pivot.quaternion.identity();
    pivot.scale.setScalar(1);
  }

  setGridVisible(visible: boolean): void {
    this.gridWanted = visible;
    this.applyGridVisible();
  }

  /** La grilla general se esconde mientras se ve la cama de la impresora o el gcode */
  private applyGridVisible(): void {
    this.grid.visible = this.gridWanted && !this.gcodeData && !this.resinData && !this.printBed;
  }

  /** Cama de la impresora (mm: ancho, fondo, alto) bajo el modelo; `null` la quita */
  setPrintBed(size: [number, number, number] | null): void {
    const same = size && this.printBed && size.every((v, i) => v === this.printBed!.size[i]);
    if (!same) {
      if (this.printBed) {
        this.scene.remove(this.printBed.group);
        disposePrintBed(this.printBed.group);
        this.printBed = null;
      }
      if (size && size[0] > 0 && size[1] > 0) {
        const group = buildPrintBed(size[0], size[1], size[2], 0.6);
        this.scene.add(group);
        this.printBed = { size: [...size], group };
      }
    }
    this.placePrintBed();
  }

  /** Centra la cama bajo el modelo, apoyada donde él se apoya, en las unidades de la escena */
  private placePrintBed(): void {
    this.applyGridVisible();
    if (!this.printBed) return;
    const { group, size } = this.printBed;
    group.visible = !this.gcodeData && !this.resinData;
    // mm → unidades de la escena
    const s = 1 / (this.gridUnits.metersPerUnit * 1000);
    group.scale.setScalar(s);
    let cx = 0;
    let cz = 0;
    let floor = 0;
    if (this.currentMesh) {
      const box = new THREE.Box3().setFromObject(this.currentMesh);
      if (!box.isEmpty()) {
        const c = box.getCenter(new THREE.Vector3());
        cx = c.x;
        cz = c.z;
        floor = box.min.y;
      }
    }
    group.position.set(cx - (size[0] * s) / 2, floor, cz + (size[1] * s) / 2);
  }

  /** Unidades de la grilla: en qué está el modelo y en qué se muestra */
  /** Relee los colores del tema (cambió claro/oscuro) */
  applyTheme(): void {
    (this.scene.background as THREE.Color).setHex(themeHex("viewport"));
    this.rebuildGrid();
    this.cameraRig.viewCube.applyTheme();
    this.drawMeasure();
  }

  setGridUnits(units: GridUnits): void {
    this.gridUnits = units;
    this.cloudGroup.scale.setScalar(this.cloudScale());
    this.rebuildGrid();
    this.drawMeasure();
  }

  /**
   * Rehace la grilla a la medida del modelo: celdas de una potencia de 10 de
   * la unidad elegida (10 a 100 celdas a lo ancho del modelo), líneas mayores
   * cada 10 celdas y ejes X (rojo) y Z (celeste) por el origen.
   */
  private rebuildGrid(): void {
    const { metersPerUnit, unitMeters, unitLabel } = this.gridUnits;
    // Escena → unidad elegida
    const toUnit = metersPerUnit / unitMeters;
    let extent = 5 / toUnit;
    const cloudBox = this.cloudBox();
    if (cloudBox) {
      const size = cloudBox.getSize(new THREE.Vector3());
      extent = Math.max(size.x, size.y, size.z) || extent;
    } else if (this.currentMesh) {
      const size = new THREE.Box3().setFromObject(this.currentMesh).getSize(new THREE.Vector3());
      extent = Math.max(size.x, size.y, size.z) || extent;
    }
    const { step, major } = buildGridLines(this.grid, extent, toUnit);
    // Celda en unidades de la escena, para el ajuste a la grilla del gizmo
    this.gridStepScene = step / toUnit;
    this.applyTranslationSnap();
    this.placePrintBed();

    const format = (v: number) => `${Number(v.toPrecision(6)).toLocaleString()} ${unitLabel}`;
    this.callbacks.onGridChanged?.(tr("Grilla: {step} · líneas mayores {major}", { step: format(step), major: format(major) }));
  }

  setActiveTool(tool: string): void {
    if (tool !== "rotate") this.resetPose();
    if (tool !== "measure") this.clearMeasure();
    this.activeTool = tool;
    const cursors: Record<string, string> = { move: "move", rotate: "crosshair", scale: "ns-resize", measure: "crosshair" };
    this.canvas.style.cursor = cursors[tool] ?? "default";
    this.transformControls?.setMode(this.gizmoMode());
    this.attachGizmo();
  }

  /** Vistas con nombre (atajos 1, 3, 7 y Ctrl): el mismo giro que el cubo */
  /** Dónde está la cámara (en metros), para pasarla a Diseñar */
  getCameraPose(): CameraPose {
    return this.cameraRig.pose(this.gridUnits.metersPerUnit);
  }

  /**
   * La cámara de Diseñar al volver: se aplica ya y también a la malla que
   * llegue enseguida (la pieza recién convertida), en vez de reencuadrar.
   */
  setCameraPose(pose: CameraPose): void {
    this.cameraRig.setPose(pose, this.gridUnits.metersPerUnit);
    this.pendingPose = { pose, until: performance.now() + 4000 };
    this.placeLights();
  }

  /** Lo que usa la colaboración para ver y copiar la cámara (ver `lib/collabViews.ts`) */
  collabView(): CollabViewer {
    const k = () => this.gridUnits.metersPerUnit;
    return {
      pose: () => this.getCameraPose(),
      setPose: (p) => this.cameraRig.setPose(p, k()),
      rayPoint: (ndc) => this.cameraRig.rayPoint(ndc, k()),
      toNdc: (pt) => this.cameraRig.toNdc(pt, k()),
      surface: (ndc) => {
        this.raycaster.setFromCamera(new THREE.Vector2(ndc[0], ndc[1]), this.camera);
        const targets = this.meshGroup.children.filter(
          (o): o is THREE.Mesh => o instanceof THREE.Mesh && o.visible && o !== this.currentWireframe && o !== this.rig?.wireframe,
        );
        for (const m of targets) if (m === this.currentMesh || m === this.weightsMesh) ensureBvh(m);
        const hit = this.withFullMesh(() => this.raycaster.intersectObjects(targets, false)[0]);
        return hit ? (hit.point.clone().multiplyScalar(k()).toArray() as [number, number, number]) : undefined;
      },
    };
  }

  setView(name: string): void {
    const directions: Record<string, Vec3> = {
      front: [0, 0, 1],
      back: [0, 0, -1],
      right: [1, 0, 0],
      left: [-1, 0, 0],
      top: [0, 1, 0],
      bottom: [0, -1, 0],
    };
    if (directions[name]) this.lookFrom(directions[name]);
  }

  focusSelection(): void {
    if (this.selectedBoneIndex >= 0 && this.selectedBoneIndex < this.boneSpheres.length) {
      const sphere = this.boneSpheres[this.selectedBoneIndex];
      const center = sphere.getWorldPosition(new THREE.Vector3());
      // La cámara se traslada con el centro: mantiene dirección y distancia
      this.camera.position.add(center.clone().sub(this.controls.target));
      this.controls.target.copy(center);
      this.controls.update();
    } else {
      this.fitCamera();
    }
  }

  dispose(): void {
    this.disposePosePreview();
    this.stillEnvironment?.dispose();
    this.stillRenderer?.dispose();
    this.restoreQuality();
    this.quad?.dispose();
    this.listeners.abort();
    this.resizeObserver?.disconnect();
    this.glowHalo?.dispose();
    this.disposeGlowMaterials();
    this.controls.dispose();
    if (this.moveFrame !== null) cancelAnimationFrame(this.moveFrame);
    if (this.dragFrame !== null) cancelAnimationFrame(this.dragFrame);
    if (this.influenceTimer !== null) clearTimeout(this.influenceTimer);
    if (this.animationId !== null) {
      cancelAnimationFrame(this.animationId);
    }
    if (this.fpsTimer !== null) {
      clearInterval(this.fpsTimer);
    }
    if (this.transformControls) {
      this.scene.remove(this.transformControls.getHelper());
      this.transformControls.dispose();
    }
    this.clearMesh();
    this.clearSkeleton();
    this.setCloudClip(null);
    this.setCloudPairMode(false);
    this.clearCloud();
    this.cloudOverlay?.remove();
    this.selectionBox?.remove();
    this.renderFrame?.remove();
    this.cameraRig.viewCube.dispose();
    this.renderer.dispose();
  }


  // ═══════════════════════════════════════════════════════════════════════════
  // NUBE DE PUNTOS (Orizon3D)
  // Se ve sola (sin modelo ni esqueleto) y se selecciona con rectángulo, lazo
  // o pincel: sin modificador reemplaza (el pincel suma), Shift suma y Ctrl
  // resta. La selección atraviesa la nube, como en el software de escáner.
  // ═══════════════════════════════════════════════════════════════════════════

  /** Muestra la nube (o la quita con `null`); `fit` encuadra la cámara */
  setPointCloud(data: PointCloudData | null, fit = false): void {
    const previous = this.cloud;
    this.clearCloud();
    if (data && data.count > 0) {
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("position", new THREE.BufferAttribute(data.positions.subarray(0, data.count * 3), 3));
      const base = new Uint8Array(data.count * 3);
      if (data.colors) {
        base.set(data.colors.subarray(0, data.count * 3));
      } else {
        // Sin color: gris según la altura, para leer la forma
        let min = Infinity;
        let max = -Infinity;
        for (let i = 0; i < data.count; i++) {
          const y = data.positions[i * 3 + 1];
          if (y < min) min = y;
          if (y > max) max = y;
        }
        const span = max - min || 1;
        for (let i = 0; i < data.count; i++) {
          const g = Math.round(110 + 120 * ((data.positions[i * 3 + 1] - min) / span));
          base[i * 3] = g;
          base[i * 3 + 1] = g;
          base[i * 3 + 2] = Math.min(255, g + 15);
        }
      }
      geometry.setAttribute("color", new THREE.Uint8BufferAttribute(new Uint8Array(base), 3, true));
      geometry.computeBoundingBox();
      geometry.computeBoundingSphere();
      const material = new THREE.PointsMaterial({ size: this.cloudPointSize, sizeAttenuation: false, vertexColors: true });
      const points = new THREE.Points(geometry, material);
      // La misma versión (se volvió a pedir la nube) conserva la selección
      const selected =
        previous && previous.version === data.version && previous.count === data.count
          ? previous.selected
          : new Uint8Array(data.count);
      this.cloud = { points, count: data.count, version: data.version, base, selected };
      this.cloudGroup.add(points);
      if (data.ghost && data.ghost.length >= 3) {
        const ghostGeometry = new THREE.BufferGeometry();
        ghostGeometry.setAttribute("position", new THREE.BufferAttribute(data.ghost, 3));
        ghostGeometry.computeBoundingBox();
        ghostGeometry.computeBoundingSphere();
        const ghostMaterial = new THREE.PointsMaterial({
          size: Math.max(1, this.cloudPointSize * 0.75),
          sizeAttenuation: false,
          color: 0x5fa8d3,
          transparent: true,
          opacity: 0.35,
          depthWrite: false,
        });
        this.cloudGhost = new THREE.Points(ghostGeometry, ghostMaterial);
        this.cloudGroup.add(this.cloudGhost);
      }
      this.cloudGroup.scale.setScalar(this.cloudScale());
      this.recolorCloud();
    }
    this.applyCloudFocus();
    this.rebuildGrid();
    if (fit && this.cloud) this.fitCamera();
    if (this.cloudClip) this.selectCloudClip();
    this.drawCloudPairMarkers();
    this.notifyCloudSelection();
  }

  /** Muestra la nube (y oculta modelo y esqueleto) o vuelve a mostrar el modelo */
  setCloudFocus(on: boolean): void {
    if (on === this.cloudFocus) return;
    this.cloudFocus = on;
    this.applyCloudFocus();
    this.rebuildGrid();
    // La nube y el modelo no ocupan el mismo lugar: se encuadra lo que se ve
    if (this.cloud) this.fitCamera();
  }

  setCloudPointSize(px: number): void {
    this.cloudPointSize = px;
    if (this.cloud) (this.cloud.points.material as THREE.PointsMaterial).size = px;
    if (this.cloudGhost) (this.cloudGhost.material as THREE.PointsMaterial).size = Math.max(1, px * 0.75);
  }

  /** Herramienta de selección de la nube (`null`: el clic vuelve a lo de siempre) */
  setCloudTool(tool: CloudSelectTool | null): void {
    const had = this.cloudTool !== null;
    this.cloudTool = tool;
    this.cloudDrag = null;
    this.cloudPolygon = null;
    this.drawCloudOverlay(null);
    if (tool) this.canvas.style.cursor = "crosshair";
    else if (had) this.canvas.style.cursor = "default";
  }

  setCloudBrushSize(px: number): void {
    this.cloudBrushPx = Math.max(2, px);
  }

  setCloudListener(listener: ((count: number) => void) | null): void {
    this.cloudListener = listener;
  }

  /** Índices de los puntos elegidos */
  getCloudSelection(): Uint32Array {
    const cloud = this.cloud;
    if (!cloud) return new Uint32Array();
    let n = 0;
    for (let i = 0; i < cloud.count; i++) n += cloud.selected[i];
    const out = new Uint32Array(n);
    for (let i = 0, k = 0; i < cloud.count; i++) if (cloud.selected[i]) out[k++] = i;
    return out;
  }

  /** Reemplaza la selección: todo, nada, invertir o una lista de índices */
  setCloudSelection(selection: "all" | "none" | "invert" | Uint32Array | number[]): void {
    const cloud = this.cloud;
    if (!cloud) return;
    if (selection === "all") cloud.selected.fill(1);
    else if (selection === "none") cloud.selected.fill(0);
    else if (selection === "invert") for (let i = 0; i < cloud.count; i++) cloud.selected[i] ^= 1;
    else {
      cloud.selected.fill(0);
      for (const i of selection) if (i < cloud.count) cloud.selected[i] = 1;
    }
    this.recolorCloud();
    this.notifyCloudSelection();
  }

  // ── Recorte por caja o plano ──

  /**
   * Caja (se mueve y se escala) o plano (se mueve y se gira) con gizmo sobre la
   * nube; lo que cae dentro de la caja, o del lado al que apunta el plano, queda
   * seleccionado para borrarlo o conservarlo con el historial de siempre. `null`
   * lo quita
   */
  setCloudClip(shape: "box" | "plane" | null): void {
    if (this.cloudClip) {
      const { object, controls } = this.cloudClip;
      controls.detach();
      this.scene.remove(controls.getHelper());
      controls.dispose();
      this.cloudGroup.remove(object);
      object.traverse((o) => {
        const m = o as THREE.Mesh;
        m.geometry?.dispose();
        (m.material as THREE.Material | undefined)?.dispose();
      });
      this.cloudClip = null;
    }
    const cloud = this.cloud;
    if (!shape || !cloud) {
      this.requestRender();
      return;
    }
    const bb = cloud.points.geometry.boundingBox ?? new THREE.Box3();
    const size = bb.getSize(new THREE.Vector3());
    const center = bb.getCenter(new THREE.Vector3());
    const group = new THREE.Group();
    const tint = 0x5fa8d3;
    if (shape === "box") {
      // De -1 a 1: la escala del grupo es la mitad de cada medida
      const geometry = new THREE.BoxGeometry(2, 2, 2);
      group.add(new THREE.Mesh(geometry, new THREE.MeshBasicMaterial({ color: tint, transparent: true, opacity: 0.1, depthWrite: false })));
      group.add(new THREE.LineSegments(new THREE.EdgesGeometry(geometry), new THREE.LineBasicMaterial({ color: tint })));
      group.position.copy(center);
      group.scale.copy(size).multiplyScalar(0.5).max(new THREE.Vector3(1, 1, 1));
    } else {
      const side = Math.max(size.x, size.y, size.z, 1) * 1.3;
      const plane = new THREE.Mesh(
        new THREE.PlaneGeometry(side, side),
        new THREE.MeshBasicMaterial({ color: tint, transparent: true, opacity: 0.18, side: THREE.DoubleSide, depthWrite: false }),
      );
      // Flecha hacia el lado que se selecciona (+Z local)
      const arrow = new THREE.LineSegments(
        new THREE.BufferGeometry().setFromPoints([new THREE.Vector3(0, 0, 0), new THREE.Vector3(0, 0, side * 0.2)]),
        new THREE.LineBasicMaterial({ color: 0xff5555 }),
      );
      group.add(plane, arrow);
      group.position.copy(center);
    }
    this.cloudGroup.add(group);
    const controls = new TransformControls(this.camera, this.canvas);
    controls.setSize(0.7);
    controls.attach(group);
    controls.setMode("translate");
    this.scene.add(controls.getHelper());
    controls.addEventListener("change", () => this.requestRender());
    controls.addEventListener("dragging-changed", (event) => {
      this.controls.enabled = !event.value;
    });
    controls.addEventListener("objectChange", () => this.selectCloudClip());
    this.cloudClip = { shape, object: group, controls, invert: false };
    this.selectCloudClip();
    this.requestRender();
  }

  /** Qué hace el gizmo del recorte: mover, escalar (caja) o girar (plano) */
  setCloudClipMode(mode: "translate" | "scale" | "rotate"): void {
    const clip = this.cloudClip;
    if (!clip) return;
    clip.controls.setMode(mode === "scale" && clip.shape === "plane" ? "translate" : mode === "rotate" && clip.shape === "box" ? "translate" : mode);
    this.requestRender();
  }

  /** Cambia de lado: lo de afuera de la caja, o el otro lado del plano */
  flipCloudClip(): void {
    if (!this.cloudClip) return;
    this.cloudClip.invert = !this.cloudClip.invert;
    this.selectCloudClip();
  }

  /** Marca como seleccionados los puntos del lado que toma el recorte */
  private selectCloudClip(): void {
    const clip = this.cloudClip;
    const cloud = this.cloud;
    if (!clip || !cloud) return;
    clip.object.updateMatrix();
    const inv = clip.object.matrix.clone().invert().elements;
    const pos = cloud.points.geometry.getAttribute("position").array as Float32Array;
    const box = clip.shape === "box";
    for (let i = 0; i < cloud.count; i++) {
      const x = pos[i * 3];
      const y = pos[i * 3 + 1];
      const z = pos[i * 3 + 2];
      const lx = inv[0] * x + inv[4] * y + inv[8] * z + inv[12];
      const ly = inv[1] * x + inv[5] * y + inv[9] * z + inv[13];
      const lz = inv[2] * x + inv[6] * y + inv[10] * z + inv[14];
      const inside = box ? Math.abs(lx) <= 1 && Math.abs(ly) <= 1 && Math.abs(lz) <= 1 : lz > 0;
      cloud.selected[i] = inside !== clip.invert ? 1 : 0;
    }
    this.recolorCloud();
    this.notifyCloudSelection();
    this.requestRender();
  }

  // ── Alineación a mano: parejas de puntos ──

  /** Con `true`, cada clic marca un punto: uno de la toma activa y luego su pareja en las demás tomas a la vista */
  setCloudPairMode(on: boolean): void {
    this.cloudPairs.on = on;
    if (on) this.canvas.style.cursor = "crosshair";
    else if (this.cloudTool === null) this.canvas.style.cursor = "default";
    if (!on) this.clearCloudPairs();
  }

  setCloudPairListener(listener: ((from: number, to: number) => void) | null): void {
    this.cloudPairListener = listener;
  }

  getCloudPairs(): { from: [number, number, number][]; to: [number, number, number][] } {
    return { from: [...this.cloudPairs.from], to: [...this.cloudPairs.to] };
  }

  clearCloudPairs(): void {
    this.cloudPairs.from = [];
    this.cloudPairs.to = [];
    this.drawCloudPairMarkers();
    this.cloudPairListener?.(0, 0);
  }

  /** Quita el último punto marcado */
  undoCloudPair(): void {
    const pairs = this.cloudPairs;
    if (pairs.to.length < pairs.from.length) pairs.from.pop();
    else pairs.to.pop();
    this.drawCloudPairMarkers();
    this.cloudPairListener?.(pairs.from.length, pairs.to.length);
  }

  private onCloudPairDown(e: PointerEvent): void {
    const pairs = this.cloudPairs;
    const expectFrom = pairs.from.length === pairs.to.length;
    const source = expectFrom ? this.cloud?.points.geometry : this.cloudGhost?.geometry;
    const array = source?.getAttribute("position")?.array as Float32Array | undefined;
    if (!array) return;
    const hit = this.pickCloudPoint(this.canvasPoint(e), array);
    if (!hit) return;
    (expectFrom ? pairs.from : pairs.to).push(hit);
    this.drawCloudPairMarkers();
    this.cloudPairListener?.(pairs.from.length, pairs.to.length);
  }

  /** El punto de `positions` (mm) que se ve más cerca de la cámara dentro de 14 px del cursor */
  private pickCloudPoint(at: [number, number], positions: Float32Array): [number, number, number] | null {
    const rect = this.canvas.getBoundingClientRect();
    this.camera.updateMatrixWorld();
    this.cloudGroup.updateMatrixWorld();
    const m = new THREE.Matrix4()
      .multiplyMatrices(this.camera.projectionMatrix, this.camera.matrixWorldInverse)
      .multiply(this.cloudGroup.matrixWorld).elements;
    const hw = rect.width / 2;
    const hh = rect.height / 2;
    let best = -1;
    let bestDepth = Infinity;
    for (let i = 0; i < positions.length / 3; i++) {
      const x = positions[i * 3];
      const y = positions[i * 3 + 1];
      const z = positions[i * 3 + 2];
      const w = m[3] * x + m[7] * y + m[11] * z + m[15];
      if (w <= 1e-6 || w >= bestDepth) continue;
      const px = ((m[0] * x + m[4] * y + m[8] * z + m[12]) / w + 1) * hw;
      const py = (1 - (m[1] * x + m[5] * y + m[9] * z + m[13]) / w) * hh;
      if ((px - at[0]) ** 2 + (py - at[1]) ** 2 > 14 * 14) continue;
      best = i;
      bestDepth = w;
    }
    return best < 0 ? null : [positions[best * 3], positions[best * 3 + 1], positions[best * 3 + 2]];
  }

  private drawCloudPairMarkers(): void {
    for (const m of this.cloudPairs.markers) {
      this.cloudGroup.remove(m);
      m.geometry.dispose();
      (m.material as THREE.Material).dispose();
    }
    this.cloudPairs.markers = [];
    for (const [list, color] of [[this.cloudPairs.from, 0xffb020], [this.cloudPairs.to, 0x40e070]] as const) {
      if (list.length === 0) continue;
      const geometry = new THREE.BufferGeometry().setAttribute("position", new THREE.Float32BufferAttribute(list.flat(), 3));
      const material = new THREE.PointsMaterial({ color, size: 11, sizeAttenuation: false, depthTest: false });
      const points = new THREE.Points(geometry, material);
      points.renderOrder = 10;
      this.cloudGroup.add(points);
      this.cloudPairs.markers.push(points);
    }
    this.requestRender();
  }

  /** mm de la nube → unidades de la escena */
  private cloudScale(): number {
    return 0.001 / (this.gridUnits.metersPerUnit || 1);
  }

  private cloudBox(): THREE.Box3 | null {
    const own = this.cloudFocus ? this.cloud?.points.geometry.boundingBox : null;
    if (!own) return null;
    // Con las demás tomas a la vista se encuadran todas
    const box = own.clone();
    const ghost = this.cloudGhost?.geometry.boundingBox;
    if (ghost) box.union(ghost);
    const scale = this.cloudScale();
    return new THREE.Box3(box.min.clone().multiplyScalar(scale), box.max.clone().multiplyScalar(scale));
  }

  private applyCloudFocus(): void {
    const focus = this.cloudFocus && !!this.cloud;
    this.cloudGroup.visible = focus;
    this.meshGroup.visible = !focus;
    this.skeletonGroup.visible = this.settings.showSkeleton && !focus;
  }

  private clearCloud(): void {
    if (this.cloudGhost) {
      this.cloudGroup.remove(this.cloudGhost);
      this.cloudGhost.geometry.dispose();
      (this.cloudGhost.material as THREE.Material).dispose();
      this.cloudGhost = null;
    }
    if (!this.cloud) return;
    this.cloudGroup.remove(this.cloud.points);
    this.cloud.points.geometry.dispose();
    (this.cloud.points.material as THREE.Material).dispose();
    this.cloud = null;
  }

  private recolorCloud(): void {
    const cloud = this.cloud;
    if (!cloud) return;
    const attr = cloud.points.geometry.getAttribute("color") as THREE.BufferAttribute;
    const colors = attr.array as Uint8Array;
    for (let i = 0; i < cloud.count; i++) {
      const j = i * 3;
      if (cloud.selected[i]) {
        colors[j] = 255;
        colors[j + 1] = 85;
        colors[j + 2] = 85;
      } else {
        colors[j] = cloud.base[j];
        colors[j + 1] = cloud.base[j + 1];
        colors[j + 2] = cloud.base[j + 2];
      }
    }
    // Todo el arreglo (quedaba un tramo parcial de una pincelada sin subir)
    attr.clearUpdateRanges();
    attr.needsUpdate = true;
  }

  private notifyCloudSelection(): void {
    const cloud = this.cloud;
    let n = 0;
    if (cloud) for (let i = 0; i < cloud.count; i++) n += cloud.selected[i];
    this.cloudListener?.(n);
  }

  /** Posición en pantalla (px del lienzo) de cada punto; NaN si queda detrás de la cámara */
  private projectCloud(): Float32Array {
    const cloud = this.cloud!;
    const rect = this.canvas.getBoundingClientRect();
    this.camera.updateMatrixWorld();
    this.cloudGroup.updateMatrixWorld();
    const m = new THREE.Matrix4()
      .multiplyMatrices(this.camera.projectionMatrix, this.camera.matrixWorldInverse)
      .multiply(this.cloudGroup.matrixWorld).elements;
    const pos = cloud.points.geometry.getAttribute("position").array as Float32Array;
    const out = new Float32Array(cloud.count * 2);
    const hw = rect.width / 2;
    const hh = rect.height / 2;
    const depth = new Float32Array(cloud.count);
    for (let i = 0; i < cloud.count; i++) {
      const x = pos[i * 3];
      const y = pos[i * 3 + 1];
      const z = pos[i * 3 + 2];
      const w = m[3] * x + m[7] * y + m[11] * z + m[15];
      if (w <= 1e-6) {
        out[i * 2] = NaN;
        out[i * 2 + 1] = NaN;
        depth[i] = Infinity;
        continue;
      }
      out[i * 2] = ((m[0] * x + m[4] * y + m[8] * z + m[12]) / w + 1) * hw;
      out[i * 2 + 1] = (1 - (m[1] * x + m[5] * y + m[9] * z + m[13]) / w) * hh;
      depth[i] = w;
    }
    if (this.cloudVisibleOnly) this.hideOccludedCloud(out, depth, rect.width, rect.height);
    return out;
  }

  /** Solo lo visible: un mapa de profundidad grueso (celdas de 4 px) deja fuera los puntos de atrás */
  private hideOccludedCloud(screen: Float32Array, depth: Float32Array, width: number, height: number): void {
    const cell = 4;
    const cols = Math.max(1, Math.ceil(width / cell));
    const rows = Math.max(1, Math.ceil(height / cell));
    const nearest = new Float32Array(cols * rows).fill(Infinity);
    const index = (i: number): number => {
      const cx = Math.floor(screen[i * 2] / cell);
      const cy = Math.floor(screen[i * 2 + 1] / cell);
      return cx < 0 || cy < 0 || cx >= cols || cy >= rows ? -1 : cy * cols + cx;
    };
    let near = Infinity;
    let far = 0;
    for (let i = 0; i < depth.length; i++) {
      if (!Number.isFinite(depth[i])) continue;
      near = Math.min(near, depth[i]);
      far = Math.max(far, depth[i]);
    }
    for (let i = 0; i < depth.length; i++) {
      const c = Number.isFinite(depth[i]) ? index(i) : -1;
      if (c >= 0 && depth[i] < nearest[c]) nearest[c] = depth[i];
    }
    // Margen: lo que sigue a la vista en la superficie (grosor del escaneo), no lo de atrás
    const slack = Math.max((far - near) * 0.03, 1e-6);
    for (let i = 0; i < depth.length; i++) {
      const c = Number.isFinite(depth[i]) ? index(i) : -1;
      if (c >= 0 && depth[i] > nearest[c] + slack) {
        screen[i * 2] = NaN;
        screen[i * 2 + 1] = NaN;
      }
    }
  }

  /** Con `true` (de fábrica) la selección ignora lo que otra parte de la nube tapa */
  setCloudVisibleOnly(on: boolean): void {
    this.cloudVisibleOnly = on;
  }

  private canvasPoint(e: PointerEvent): [number, number] {
    const rect = this.canvas.getBoundingClientRect();
    return [e.clientX - rect.left, e.clientY - rect.top];
  }

  private onCloudDown(e: PointerEvent): void {
    const mode = e.ctrlKey || e.metaKey ? "remove" : e.shiftKey ? "add" : this.cloudTool === "brush" ? "add" : "set";
    if (this.cloudTool === "polygon") {
      this.onPolygonClick(this.canvasPoint(e), mode);
      return;
    }
    this.cloudDrag = { mode, path: [this.canvasPoint(e)], screen: this.projectCloud() };
    if (this.cloudTool === "brush") this.brushCloud(this.cloudDrag.path[0], this.cloudDrag.path[0]);
    this.drawCloudOverlay(this.cloudDrag.path);
  }

  private onCloudMove(e: PointerEvent): void {
    if (!this.cloudTool || !this.cloud) return;
    const p = this.canvasPoint(e);
    if (this.cloudPolygon) {
      this.cloudPolygon.cursor = e.target === this.canvas ? p : null;
      this.drawPolygonOverlay();
      return;
    }
    const drag = this.cloudDrag;
    if (!drag) {
      // Cursor del pincel
      if (this.cloudTool === "brush") this.drawCloudOverlay(e.target === this.canvas ? [p] : null);
      return;
    }
    const last = drag.path[drag.path.length - 1];
    if (Math.hypot(p[0] - last[0], p[1] - last[1]) < 2) return;
    if (this.cloudTool === "brush") this.brushCloud(last, p);
    if (this.cloudTool === "rect") drag.path = [drag.path[0], p];
    else drag.path.push(p);
    this.drawCloudOverlay(drag.path);
    this.requestRender();
  }

  private onCloudUp(): void {
    const drag = this.cloudDrag;
    if (!drag) return;
    this.cloudDrag = null;
    if (this.cloudTool !== "brush") {
      this.applyCloudRegion(drag.mode, this.cloudTool === "rect" ? this.rectTest(drag.path) : this.lassoTest(drag.path), drag.screen);
    }
    this.drawCloudOverlay(null);
    this.notifyCloudSelection();
    this.requestRender();
  }

  /** Aplica a la selección los puntos que caen dentro de una región de la pantalla */
  private applyCloudRegion(mode: "set" | "add" | "remove", inside: (x: number, y: number) => boolean, screen: Float32Array): void {
    const cloud = this.cloud;
    if (!cloud) return;
    for (let i = 0; i < cloud.count; i++) {
      const hit = inside(screen[i * 2], screen[i * 2 + 1]);
      if (mode === "set") cloud.selected[i] = hit ? 1 : 0;
      else if (hit) cloud.selected[i] = mode === "add" ? 1 : 0;
    }
    this.recolorCloud();
  }

  /**
   * Cuerda: cada clic agrega un vértice unido al anterior por un tramo recto.
   * Se cierra con clic sobre el primer punto, doble clic o Enter. El modo
   * (reemplazar, sumar con Shift, restar con Ctrl) lo fija el primer clic
   */
  private onPolygonClick(p: [number, number], mode: "set" | "add" | "remove"): void {
    const now = performance.now();
    const poly = this.cloudPolygon;
    if (!poly) {
      this.cloudPolygon = { mode, points: [p], cursor: p, lastClick: now };
      this.drawPolygonOverlay();
      return;
    }
    const first = poly.points[0];
    const last = poly.points[poly.points.length - 1];
    const closeToFirst = poly.points.length >= 3 && Math.hypot(p[0] - first[0], p[1] - first[1]) <= 8;
    const doubleClick = now - poly.lastClick < 350 && Math.hypot(p[0] - last[0], p[1] - last[1]) <= 6;
    if (closeToFirst || doubleClick) {
      this.finishPolygon();
      return;
    }
    poly.points.push(p);
    poly.lastClick = now;
    this.drawPolygonOverlay();
  }

  /** Cierra la cuerda y selecciona lo que queda adentro */
  private finishPolygon(): void {
    const poly = this.cloudPolygon;
    this.cloudPolygon = null;
    this.drawCloudOverlay(null);
    if (!poly || poly.points.length < 3 || !this.cloud) return;
    // Se proyecta al cerrar: la vista pudo girar mientras se marcaban los puntos
    this.applyCloudRegion(poly.mode, this.lassoTest(poly.points), this.projectCloud());
    this.notifyCloudSelection();
  }

  private onPolygonKey(e: KeyboardEvent): void {
    const poly = this.cloudPolygon;
    if (!poly) return;
    if (e.key === "Enter") this.finishPolygon();
    else if (e.key === "Escape") {
      this.cloudPolygon = null;
      this.drawCloudOverlay(null);
    } else if (e.key === "Backspace") {
      poly.points.pop();
      if (poly.points.length === 0) this.cloudPolygon = null;
      this.drawPolygonOverlay();
    } else return;
    e.preventDefault();
    e.stopImmediatePropagation();
    this.requestRender();
  }

  /** Dibuja la cuerda: tramos fijos, tramo hacia el cursor y los vértices */
  private drawPolygonOverlay(): void {
    const poly = this.cloudPolygon;
    if (!poly) {
      this.drawCloudOverlay(null);
      return;
    }
    const pts = poly.cursor ? [...poly.points, poly.cursor] : poly.points;
    this.drawCloudOverlay(pts);
    if (!this.cloudOverlay) return;
    const first = poly.points[0];
    const near = poly.cursor && poly.points.length >= 3 && Math.hypot(poly.cursor[0] - first[0], poly.cursor[1] - first[1]) <= 8;
    const dots = poly.points
      .map(([x, y], i) => `<circle cx="${x}" cy="${y}" r="${i === 0 && near ? 6 : 3}" fill="${i === 0 ? "#ff5555" : "#fff"}" stroke="#ff5555" stroke-width="1.5" />`)
      .join("");
    this.cloudOverlay.innerHTML += dots;
  }

  private rectTest(path: [number, number][]): (x: number, y: number) => boolean {
    const [a, b] = [path[0], path[path.length - 1]];
    const [x0, x1] = [Math.min(a[0], b[0]), Math.max(a[0], b[0])];
    const [y0, y1] = [Math.min(a[1], b[1]), Math.max(a[1], b[1])];
    return (x, y) => x >= x0 && x <= x1 && y >= y0 && y <= y1;
  }

  /** Dentro del lazo (regla del cruce), con la caja del lazo como filtro rápido */
  private lassoTest(path: [number, number][]): (x: number, y: number) => boolean {
    if (path.length < 3) return () => false;
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (const [x, y] of path) {
      x0 = Math.min(x0, x);
      y0 = Math.min(y0, y);
      x1 = Math.max(x1, x);
      y1 = Math.max(y1, y);
    }
    return (x, y) => {
      if (!(x >= x0 && x <= x1 && y >= y0 && y <= y1)) return false;
      let inside = false;
      for (let i = 0, j = path.length - 1; i < path.length; j = i++) {
        const [xi, yi] = path[i];
        const [xj, yj] = path[j];
        if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) inside = !inside;
      }
      return inside;
    };
  }

  /** Pinta la selección a lo largo del segmento a → b */
  private brushCloud(a: [number, number], b: [number, number]): void {
    const drag = this.cloudDrag;
    const cloud = this.cloud;
    if (!drag || !cloud) return;
    const r = this.cloudBrushPx;
    const r2 = r * r;
    const dx = b[0] - a[0];
    const dy = b[1] - a[1];
    const len2 = dx * dx + dy * dy;
    const value = drag.mode === "remove" ? 0 : 1;
    const [x0, x1] = [Math.min(a[0], b[0]) - r, Math.max(a[0], b[0]) + r];
    const [y0, y1] = [Math.min(a[1], b[1]) - r, Math.max(a[1], b[1]) + r];
    const s = drag.screen;
    if (!drag.grid) {
      const rect = this.canvas.getBoundingClientRect();
      drag.grid = new ScreenGrid(s, rect.width, rect.height);
    }
    // Solo los puntos cerca del tramo, y se recolorean solo los que cambian
    const changed: number[] = [];
    drag.grid.forEachNear(x0, x1, y0, y1, (i) => {
      const x = s[i * 2];
      const y = s[i * 2 + 1];
      if (!(x >= x0 && x <= x1 && y >= y0 && y <= y1)) return;
      // Distancia al segmento
      const t = len2 > 0 ? Math.max(0, Math.min(1, ((x - a[0]) * dx + (y - a[1]) * dy) / len2)) : 0;
      const ex = x - (a[0] + t * dx);
      const ey = y - (a[1] + t * dy);
      if (ex * ex + ey * ey <= r2 && cloud.selected[i] !== value) {
        cloud.selected[i] = value;
        changed.push(i);
      }
    });
    this.recolorCloudPoints(changed);
  }

  /** Recolorea solo estos puntos y sube a la GPU solo el tramo que los cubre */
  private recolorCloudPoints(indices: number[]): void {
    const cloud = this.cloud;
    if (!cloud || indices.length === 0) return;
    const attr = cloud.points.geometry.getAttribute("color") as THREE.BufferAttribute;
    const colors = attr.array as Uint8Array;
    let lo = Infinity;
    let hi = -1;
    for (const i of indices) {
      const j = i * 3;
      if (cloud.selected[i]) {
        colors[j] = 255;
        colors[j + 1] = 85;
        colors[j + 2] = 85;
      } else {
        colors[j] = cloud.base[j];
        colors[j + 1] = cloud.base[j + 1];
        colors[j + 2] = cloud.base[j + 2];
      }
      if (i < lo) lo = i;
      if (i > hi) hi = i;
    }
    attr.addUpdateRange(lo * 3, (hi - lo + 1) * 3);
    attr.needsUpdate = true;
  }

  /** Dibuja el rectángulo, el lazo o el pincel sobre el lienzo */
  private drawCloudOverlay(path: [number, number][] | null): void {
    if (!path) {
      if (this.cloudOverlay) this.cloudOverlay.innerHTML = "";
      return;
    }
    if (!this.cloudOverlay) {
      const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
      svg.setAttribute("style", "position:absolute;inset:0;width:100%;height:100%;pointer-events:none;z-index:5");
      this.canvas.parentElement?.appendChild(svg);
      this.cloudOverlay = svg;
    }
    const style = 'fill="rgba(255,85,85,0.08)" stroke="#ff5555" stroke-width="1.5" stroke-dasharray="5 3"';
    const tool = this.cloudTool;
    let shape = "";
    if (tool === "brush") {
      const [x, y] = path[path.length - 1];
      shape = `<circle cx="${x}" cy="${y}" r="${this.cloudBrushPx}" ${style} />`;
    } else if (tool === "rect") {
      const [a, b] = [path[0], path[path.length - 1]];
      shape = `<rect x="${Math.min(a[0], b[0])}" y="${Math.min(a[1], b[1])}" width="${Math.abs(b[0] - a[0])}" height="${Math.abs(b[1] - a[1])}" ${style} />`;
    } else if (tool === "lasso" || tool === "polygon") {
      shape = `<polygon points="${path.map(([x, y]) => `${x},${y}`).join(" ")}" ${style} />`;
    }
    this.cloudOverlay.innerHTML = shape;
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // PRIVATE METHODS
  // ═══════════════════════════════════════════════════════════════════════════

  private applySettings(): void {
    // Wireframe (triangle or quad)
    if (this.currentWireframe) {
      this.currentWireframe.visible = this.settings.showWireframe;
    }
    if (this.quadWireframe) {
      this.quadWireframe.visible = this.settings.showWireframe;
    }

    // Skeleton
    this.skeletonGroup.visible = this.settings.showSkeleton && !this.cloudFocus;
    this.controlsGroup.visible = this.settings.showSkeleton;
    this.updateAxesHelper();


    // Pesos (calculados, o la influencia estimada si solo hay esqueleto)
    const weights = this.settings.showWeights ? this.displayWeights() : null;
    if (weights) this.updateWeightsVisualization(weights);
    if (this.weightsMesh) this.weightsMesh.visible = weights !== null;
    if (this.currentMesh) this.currentMesh.visible = this.settings.showMesh && weights === null && !this.articGroup;

    this.applyXray();
    this.applyBoneDisplay();
    this.syncRigVisibility();
  }

  /** Pesos de la malla actual, o la influencia estimada del esqueleto */
  private displayWeights(): Influence | null {
    const mesh = this.meshData;
    if (!mesh) return null;
    const weights = this.weightsData;
    if (weights && weights.numVertices * 3 === mesh.positions.length) return weights;
    const skeleton = this.skeletonData;
    if (!skeleton) return null;
    if (this.influenceStale) this.requestInfluence(mesh, skeleton);
    // Mientras se calcula sigue la anterior, si es del mismo modelo
    const estimate = this.estimatedInfluence;
    return estimate && estimate.numVertices * 3 === mesh.positions.length && estimate.numBones === skeleton.bones.length ? estimate : null;
  }

  /** Calcula la estimación aparte y la muestra al llegar */
  private requestInfluence(mesh: MeshData, skeleton: SkeletonData): void {
    if (this.influenceRunning) return;
    this.influenceRunning = true;
    this.influenceStale = false;
    const job = ++this.influenceJob;
    const started = performance.now();
    const done = (result: Influence | null) => {
      perfMark("visor: influencia estimada", performance.now() - started);
      if (job !== this.influenceJob) return;
      this.influenceRunning = false;
      if (result) this.estimatedInfluence = result;
      // Si el esqueleto se movió mientras tanto, esto pide la siguiente
      if (this.settings.showWeights) this.applySettings();
    };
    estimateInfluenceAsync(mesh.positions, skeleton.bones).then(done, () => done(null));
  }

  /** Otro modelo u otro esqueleto: la estimación anterior ya no sirve */
  private clearInfluence(): void {
    this.estimatedInfluence = null;
    this.influenceStale = true;
    this.influenceRunning = false;
    this.influenceJob++;
  }

  /**
   * Se movieron articulaciones: la estimación se rehace cuando el esqueleto
   * se queda quieto (con mallas grandes tarda); mientras, sigue la anterior
   */
  private refreshEstimatedWeights(): void {
    if (this.estimatedInfluence === null && !this.influenceRunning) return;
    if (this.influenceTimer !== null) clearTimeout(this.influenceTimer);
    this.influenceTimer = window.setTimeout(() => {
      this.influenceTimer = null;
      this.influenceStale = true;
      if (this.settings.showWeights) this.applySettings();
    }, 250);
  }

  private updateWeightsVisualization(weights: Influence): void {
    if (!this.meshData) return;

    // Remove existing weights mesh
    if (this.weightsMesh) {
      this.meshGroup.remove(this.weightsMesh);
      disposeBvh(this.weightsMesh);
      this.weightsMesh.geometry.dispose();
      (this.weightsMesh.material as THREE.Material).dispose();
      this.weightsMesh = null;
    }

    // Create geometry
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.BufferAttribute(this.meshData.positions, 3));
    geometry.setAttribute("normal", new THREE.BufferAttribute(this.meshData.normals, 3));
    setCreases(geometry, this.meshData);
    geometry.setIndex(new THREE.BufferAttribute(this.visibleIndex(), 1));

    // Colores por vértice: un hueso (mapa de calor) o todos (color de cada hueso)
    const colors = new Float32Array(weights.numVertices * 3);
    const color = new THREE.Color();
    for (let v = 0; v < weights.numVertices; v++) {
      weightColor(weights, v, this.settings.selectedBone, color);
      colors[v * 3] = color.r;
      colors[v * 3 + 1] = color.g;
      colors[v * 3 + 2] = color.b;
    }

    geometry.setAttribute("color", new THREE.Float32BufferAttribute(colors, 3));

    // Con luz, para que se lea la forma bajo los colores
    const material = new THREE.MeshLambertMaterial({
      vertexColors: true,
      side: THREE.DoubleSide,
    });

    this.weightsMesh = new THREE.Mesh(geometry, material);
    this.weightsMesh.visible = this.settings.showWeights;
    this.meshGroup.add(this.weightsMesh);
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // MODO ANIMACIÓN
  // ═══════════════════════════════════════════════════════════════════════════

  /** Entra o sale del modo animación; devuelve si quedó activo (hacen falta pesos) */
  setAnimationMode(enabled: boolean): boolean {
    if (enabled === this.animationMode) return this.rig !== null;
    this.animationMode = enabled;
    this.resetPose();
    this.buildRig();
    this.attachGizmo();
    return this.rig !== null;
  }

  /** Hay un esqueleto listo para animar */
  isAnimating(): boolean {
    return this.rig !== null;
  }

  /**
   * Arma (o rehace, si cambió la malla, los pesos o el esqueleto) el rig con
   * skin. Sin modelo se anima el esqueleto solo; con modelo hacen falta sus pesos.
   */
  private buildRig(): void {
    this.disposeRig();
    const mesh = this.currentMesh;
    const data = this.meshData;
    const weights = this.weightsData;
    const skeleton = this.skeletonData;
    if (!this.animationMode || !skeleton || skeleton.bones.length === 0) return;
    const numBones = skeleton.bones.length;
    const skin = mesh && data && weights ? { mesh, data, weights } : null;
    if (mesh && !skin) return;
    if (skin && (skin.weights.numVertices !== skin.data.positions.length / 3 || skin.weights.numBones !== numBones)) return;

    const parents = skeleton.bones.map((b) => b.parent);
    const children = parents.map((_, j) => parents.flatMap((p, b) => (p === j ? [b] : [])));
    const position = (b: number) => new THREE.Vector3(...skeleton.bones[b].position);
    const head = (b: number) => position(parents[b] ?? b);
    const rest = parents.map((p, b) => (p === null ? head(b) : head(b).sub(head(p))));
    const tip = parents.map((_, b) => position(b).sub(head(b)));

    const root = new THREE.Group();
    root.name = "rig";
    const bones = rest.map((r, b) => {
      const bone = new THREE.Bone();
      bone.name = skeleton.bones[b].name;
      bone.position.copy(r);
      return bone;
    });
    bones.forEach((bone, b) => (parents[b] === null ? root : bones[parents[b]!]).add(bone));
    this.meshGroup.add(root);
    root.updateMatrixWorld(true);
    const threeSkeleton = new THREE.Skeleton(bones);

    const skinned = skin ? this.skinRig(skin, threeSkeleton) : null;
    this.rig = {
      root,
      bones,
      parents,
      children,
      rest,
      tip,
      skeleton: threeSkeleton,
      mesh: skinned?.mesh ?? null,
      wireframe: skinned?.wireframe ?? null,
    };
    this.syncRigVisibility();
    this.applyLod();
    if (this.lastPose) this.setPose(this.lastPose);
    else this.updatePosedSpheres();
  }

  /** Mallas con skin (sólida y alambre) que comparten los atributos de la malla de reposo */
  private skinRig(
    skin: { mesh: THREE.Mesh; data: MeshData; weights: WeightsData },
    threeSkeleton: THREE.Skeleton
  ): { mesh: THREE.SkinnedMesh; wireframe: THREE.SkinnedMesh } {
    const { mesh, data, weights } = skin;
    const numBones = threeSkeleton.bones.length;
    const numVertices = data.positions.length / 3;
    // Hasta 4 influencias por vértice (como el GLB exportado), renormalizadas
    const { skinIndex, skinWeight } = skinAttributes(weights, numVertices, numBones, this.skinTargets(numBones));

    // Comparte los atributos de la malla de reposo; solo el skin es nuevo
    const geometry = new THREE.BufferGeometry();
    for (const name of ["position", "normal", "uv", "crease"]) {
      const attribute = mesh.geometry.getAttribute(name);
      if (attribute) geometry.setAttribute(name, attribute);
    }
    geometry.setIndex(mesh.geometry.index);
    for (const group of mesh.geometry.groups) geometry.addGroup(group.start, group.count, group.materialIndex);
    geometry.setAttribute("skinIndex", new THREE.Uint16BufferAttribute(skinIndex, 4));
    geometry.setAttribute("skinWeight", new THREE.Float32BufferAttribute(skinWeight, 4));

    const skinned = (material: THREE.Material | THREE.Material[]) => {
      const m = new THREE.SkinnedMesh(geometry, material);
      // El volumen de reposo no sirve para descartar la malla movida
      m.frustumCulled = false;
      m.bind(threeSkeleton);
      this.meshGroup.add(m);
      return m;
    };
    const result = { mesh: skinned(mesh.material), wireframe: skinned(wireframeMaterial()) };
    for (const m of [result.mesh, result.wireframe]) {
      (Array.isArray(m.material) ? m.material : [m.material]).forEach((x) => setDqSkinning(x, this.dualQuaternion));
    }
    return result;
  }

  /** Hueso que recibe el peso de cada uno: los que no deforman pasan el suyo al primer ancestro que sí */
  private skinTargets(numBones: number): number[] {
    const deform = this.rigDisplay?.deform;
    const parents = this.skeletonData?.bones.map((b) => b.parent) ?? [];
    return Array.from({ length: numBones }, (_, b) => {
      let t: number | null = b;
      while (t !== null && deform && deform[t] === false) t = parents[t] ?? null;
      return t ?? b;
    });
  }

  // ─── LOD al animar ───────────────────────────────────────────────────────
  // Con una malla pesada, mientras se anima se dibuja una versión decimada con
  // los mismos pesos (ver `lib/lod.ts`). Es solo visual: el rig sigue siendo el
  // de la malla completa y las capturas/renders vuelven a ella.

  /** Cambia con cada malla, pesos o estructura de esqueleto nuevos: un LOD pedido antes ya no sirve */
  private lodVersion = 0;
  private lodData: AnimationLodData | null = null;
  /** Geometría del LOD con el skin del rig actual (se rehace con el rig) */
  private lodGeometry: THREE.BufferGeometry | null = null;
  /** Geometría completa con skin del rig, mientras el LOD la reemplaza */
  private fullSkinGeometry: THREE.BufferGeometry | null = null;
  /** La animación se está reproduciendo: conviene dibujar el LOD */
  private lodWanted = false;
  private lodStopTimer: ReturnType<typeof setTimeout> | null = null;
  /** Capturas/renders en curso que necesitan la malla completa */
  private lodHold = 0;

  /** Versión actual de malla+pesos+esqueleto; se pasa a `setAnimationLod` al volver del backend */
  getLodVersion(): number {
    return this.lodVersion;
  }

  /** Hay un LOD listo para esta malla y pesos */
  hasAnimationLod(): boolean {
    return this.lodData !== null;
  }

  /** Se usa el LOD ahora mismo (se dibuja la versión decimada) */
  isLodActive(): boolean {
    return this.fullSkinGeometry !== null;
  }

  /**
   * Guarda el LOD calculado para la versión `version` (si ya cambió algo, se
   * descarta) o lo quita con `null`. Hasta que llega, el visor muestra la malla
   * completa; al llegar, se cambia de geometría sin vaciar nada.
   */
  setAnimationLod(data: AnimationLodData | null, version = this.lodVersion): boolean {
    if (version !== this.lodVersion) return false;
    if (data && (!this.meshData || data.sourceVertices !== this.meshData.positions.length / 3)) return false;
    this.releaseLod();
    this.lodData = data;
    this.applyLod();
    this.requestRender();
    return data !== null;
  }

  /** Malla, pesos o esqueleto distintos: el LOD guardado ya no corresponde */
  private invalidateLod(): void {
    this.lodVersion++;
    this.releaseLod();
    this.lodData = null;
  }

  /** Vuelve a la geometría completa y libera la del LOD */
  private releaseLod(): void {
    this.useFullGeometry();
    this.lodGeometry?.dispose();
    this.lodGeometry = null;
  }

  private useFullGeometry(): void {
    const rig = this.rig;
    const full = this.fullSkinGeometry;
    if (!full) return;
    this.fullSkinGeometry = null;
    if (rig?.mesh) rig.mesh.geometry = full;
    if (rig?.wireframe) rig.wireframe.geometry = full;
  }

  /** Los grupos del LOD siguen el material de los de la malla completa (nodos ocultos, texturas) */
  private syncLodGroups(): void {
    const lod = this.lodData;
    const geometry = this.lodGeometry;
    const rest = this.currentMesh?.geometry;
    if (!geometry || !rest) return;
    geometry.clearGroups();
    // Sin grupos en la malla completa (una sola pasada de material), el LOD se dibuja entero
    if (!lod?.mesh.groups || rest.groups.length !== lod.mesh.groups.length / 3) return;
    rest.groups.forEach((g, i) => geometry.addGroup(lod.mesh.groups![i * 3], lod.mesh.groups![i * 3 + 1], g.materialIndex));
  }

  /** Dibuja el LOD en vez de la malla completa, si hay rig con malla y LOD válido */
  private applyLod(): void {
    const rig = this.rig;
    const lod = this.lodData;
    if (!rig?.mesh || !rig.wireframe || !lod || this.fullSkinGeometry) return;
    // Solo mientras se reproduce y sin capturas/renders en curso
    if (!this.lodWanted || this.lodHold > 0) return;
    const full = rig.mesh.geometry;
    const rest = this.currentMesh?.geometry;
    // Mismos grupos (materiales) que la malla completa; si esta no tiene grupos, el LOD tampoco
    if (!rest || lod.weights.numBones !== rig.bones.length) return;
    if (rest.groups.length > 0 && rest.groups.length !== (lod.mesh.groups?.length ?? 0) / 3) return;
    if (!this.lodGeometry) {
      const { mesh, weights } = lod;
      const numVertices = mesh.positions.length / 3;
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("position", new THREE.BufferAttribute(mesh.positions, 3));
      geometry.setAttribute("normal", new THREE.BufferAttribute(mesh.normals, 3));
      if (mesh.uvs) geometry.setAttribute("uv", new THREE.BufferAttribute(mesh.uvs, 2));
      setCreases(geometry, mesh);
      geometry.setIndex(new THREE.BufferAttribute(mesh.indices, 1));
      // Los materiales de cada grupo salen de la malla completa (ocultar nodos incluido)
      if (rest.groups.length > 0) rest.groups.forEach((g, i) => geometry.addGroup(mesh.groups![i * 3], mesh.groups![i * 3 + 1], g.materialIndex));
      const skin = skinAttributes(weights, numVertices, rig.bones.length, this.skinTargets(rig.bones.length));
      geometry.setAttribute("skinIndex", new THREE.Uint16BufferAttribute(skin.skinIndex, 4));
      geometry.setAttribute("skinWeight", new THREE.Float32BufferAttribute(skin.skinWeight, 4));
      this.lodGeometry = geometry;
    }
    this.fullSkinGeometry = full;
    rig.mesh.geometry = this.lodGeometry;
    rig.wireframe.geometry = this.lodGeometry;
  }

  /** Pone la malla completa en lugar del LOD; devuelve cómo volver a él (nada, si no estaba activo) */
  private holdFullMesh(): () => void {
    this.lodHold++;
    this.useFullGeometry();
    let released = false;
    return () => {
      if (released) return;
      released = true;
      if (--this.lodHold === 0) this.applyLod();
    };
  }

  /**
   * Usar el LOD ahora (reproduciendo) o la malla completa (en pausa, editando
   * la pose). Al parar espera un poco para no parpadear entre una y otra.
   */
  setLodActive(active: boolean): void {
    if (this.lodStopTimer !== null) {
      clearTimeout(this.lodStopTimer);
      this.lodStopTimer = null;
    }
    if (active) {
      this.lodWanted = true;
      this.applyLod();
      this.requestRender();
    } else if (this.lodWanted) {
      this.lodStopTimer = setTimeout(() => {
        this.lodStopTimer = null;
        this.lodWanted = false;
        this.useFullGeometry();
        this.requestRender();
      }, LOD_STOP_DELAY_MS);
    }
  }

  /**
   * Corre `fn` con la malla completa (capturas y renders) y vuelve al LOD
   * después. Si `fn` es asíncrona, devuelve una promesa.
   */
  private withFullMesh<T>(fn: () => T): T {
    const back = this.holdFullMesh();
    try {
      const result = fn();
      if (result instanceof Promise) return result.finally(back) as T;
      back();
      return result;
    } catch (e) {
      back();
      throw e;
    }
  }

  private disposeRig(): void {
    const rig = this.rig;
    if (!rig) return;
    // Antes de soltar los atributos de skin: el rig vuelve a su geometría
    this.useFullGeometry();
    this.lodGeometry?.dispose();
    this.lodGeometry = null;
    this.clearOnionSkin();
    this.rig = null;

    this.meshGroup.remove(rig.root);
    if (rig.mesh && rig.wireframe) {
      this.meshGroup.remove(rig.mesh, rig.wireframe);
      // Solo los atributos de skin son propios; los compartidos se vuelven a subir si hace falta
      rig.mesh.geometry.deleteAttribute("skinIndex");
      rig.mesh.geometry.deleteAttribute("skinWeight");
      (rig.wireframe.material as THREE.Material).dispose();
    }
    rig.skeleton.dispose();
    // Esferas en reposo y mallas de reposo visibles otra vez
    this.skeletonData?.bones.forEach((bone, i) => this.boneSpheres[i]?.position.set(...bone.position));
    this.updateBoneLines();
    this.applySettings();
  }

  private syncRigVisibility(): void {
    const rig = this.rig;
    if (!rig?.mesh || !rig.wireframe) return;
    for (const o of [this.currentMesh, this.currentWireframe, this.quadWireframe, this.weightsMesh]) {
      if (o) o.visible = false;
    }
    rig.mesh.visible = this.settings.showMesh;
    rig.wireframe.visible = this.settings.showWireframe;
  }

  /** Índices de los huesos que gira la articulación: los de sus hijos (la raíz, el suyo) */
  private jointBoneIndices(joint: number): number[] {
    const rig = this.rig;
    if (!rig || !rig.bones[joint]) return [];
    return rig.parents[joint] === null ? [joint] : rig.children[joint];
  }

  /** Huesos que gira la articulación: los de sus hijos (la raíz, el suyo) */
  private jointBones(joint: number): THREE.Bone[] {
    const rig = this.rig;
    return rig ? this.jointBoneIndices(joint).map((b) => rig.bones[b]) : [];
  }

  /** Objeto en cuyo marco viven el giro y el desplazamiento locales de la articulación */
  private frameObject(joint: number): THREE.Object3D {
    const rig = this.rig!;
    return rig.parents[joint] === null ? rig.root : rig.bones[joint];
  }

  /** Articulaciones animables (la raíz y las que tienen algo que girar), en orden */
  animatableJoints(): number[] {
    const rig = this.rig;
    if (!rig) return [];
    return rig.parents.flatMap((p, j) => (p === null || rig.children[j].length > 0 ? [j] : []));
  }

  /** Profundidad en el árbol (la raíz, 0) */
  private jointDepth(joint: number): number {
    let depth = 0;
    for (let p = this.skeletonData?.bones[joint]?.parent ?? null; p !== null; p = this.skeletonData!.bones[p].parent) depth++;
    return depth;
  }

  /** Selección que se puede transformar, de la raíz hacia las puntas */
  private posableSelection(): number[] {
    const joints = new Set(this.selectedSet);
    if (this.selectedBoneIndex >= 0) joints.add(this.selectedBoneIndex);
    return [...joints]
      .filter((j) => this.boneSpheres[j] && this.isSelectable(j))
      .sort((a, b) => this.jointDepth(a) - this.jointDepth(b));
  }

  private canTranslate(joint: number): boolean {
    return this.jointBones(joint).length > 0 && this.rigDisplay?.lockTranslation[joint] !== true;
  }

  private jointStart(joint: number): JointStart {
    const bones = this.jointBones(joint);
    return { joint, rotation: bones[0]?.quaternion.clone(), positions: bones.map((b) => b.position.clone()) };
  }

  private restoreJoint(start: JointStart): void {
    this.jointBones(start.joint).forEach((bone, i) => {
      if (start.rotation) bone.quaternion.copy(start.rotation);
      if (start.positions[i]) bone.position.copy(start.positions[i]);
    });
  }

  /**
   * Ejes de la articulación en mundo: su marco (el hueso padre ya posado),
   * con su propio giro (`own`) si se da, y la orientación de `lib/rig.ts`
   */
  private jointAxesWorld(joint: number, own: THREE.Quaternion | null): THREE.Quaternion {
    const base = this.rig
      ? this.frameObject(joint).getWorldQuaternion(new THREE.Quaternion())
      : this.skeletonGroup.getWorldQuaternion(new THREE.Quaternion());
    if (own) base.multiply(own);
    const frame = this.rigDisplay?.frames[joint];
    if (frame) base.multiply(new THREE.Quaternion(...frame.q));
    return base;
  }

  /**
   * Desplaza las articulaciones `delta` (en mundo) desde donde estaban al
   * empezar. Las que cuelgan de otra que también se mueve ya la siguen.
   */
  private translateJoints(starts: JointStart[], delta: THREE.Vector3): void {
    const moving = new Set(starts.filter((s) => this.canTranslate(s.joint)).map((s) => s.joint));
    const bones = this.skeletonData?.bones ?? [];
    const hasMovingAncestor = (j: number) => {
      for (let p = bones[j]?.parent ?? null; p !== null; p = bones[p].parent) if (moving.has(p)) return true;
      return false;
    };
    for (const s of starts) this.restoreJoint(s);
    this.rig!.root.updateMatrixWorld(true);
    for (const s of starts) {
      if (!moving.has(s.joint) || hasMovingAncestor(s.joint)) continue;
      const frame = this.frameObject(s.joint);
      frame.updateWorldMatrix(true, false);
      this.jointBones(s.joint).forEach((bone, i) => {
        const world = frame.localToWorld(s.positions[i].clone()).add(delta);
        bone.position.copy(frame.worldToLocal(world));
      });
    }
    this.updatePosedSpheres();
  }

  /**
   * Gira la articulación `delta` (en mundo) a partir del giro local `start`:
   * el giro local vive en el marco del hueso de la articulación (el padre de
   * los que gira), o del rig en la raíz. Los ejes bloqueados no giran.
   */
  private rotateJoint(joint: number, start: THREE.Quaternion, delta: THREE.Quaternion): void {
    const rig = this.rig!;
    const frameObject = this.frameObject(joint);
    frameObject.updateWorldMatrix(true, false);
    const frame = frameObject.getWorldQuaternion(new THREE.Quaternion());
    let local = frame.clone().invert().multiply(delta).multiply(frame).multiply(start).normalize();
    const constrain = this.rigDisplay?.constrain;
    if (constrain) local = new THREE.Quaternion(...constrain(joint, [local.x, local.y, local.z, local.w]));
    for (const bone of this.jointBones(joint)) bone.quaternion.copy(local);
    rig.root.updateMatrixWorld(true);
    this.updatePosedSpheres();
  }

  /** Pone el esqueleto en `pose`; las articulaciones que no figuran quedan en reposo */
  setPose(pose: Pose): void {
    const rig = this.rig;
    this.lastPose = pose;
    this.markMotion();
    // Durante un giro o desplazamiento manda el mouse
    if (!rig || this.modal || this.poseDragStart || this.controlDragStart) return;
    rig.bones.forEach((bone, b) => {
      bone.quaternion.identity();
      bone.position.copy(rig.rest[b]);
    });
    this.controlPoses.clear();
    this.writePose(pose);
  }

  /** Aplica solo lo que trae `pose` (articulaciones y controles); lo demás queda como está */
  applyPartialPose(pose: Pose): void {
    if (!this.rig || this.modal) return;
    this.writePose(pose);
    this.lastPose = this.getPose();
  }

  private writePose(pose: Pose): void {
    const rig = this.rig!;
    for (const [joint, q] of pose.rotations) {
      for (const bone of this.jointBones(joint)) bone.quaternion.set(...q);
    }
    for (const [joint, t] of pose.translations) {
      for (const b of this.jointBoneIndices(joint)) {
        rig.bones[b].position.copy(rig.rest[b]).add(new THREE.Vector3(...t));
      }
    }
    for (const [id, c] of pose.controls ?? []) {
      this.controlPoses.set(id, { rotation: new THREE.Quaternion(...c.rotation), translation: new THREE.Vector3(...c.translation) });
    }
    this.updatePosedSpheres();
  }

  /** Giro local de la articulación y su desplazamiento desde el reposo */
  getJointPose(joint: number): { rotation: Quat; translation: Vec3 } | null {
    const rig = this.rig;
    const indices = this.jointBoneIndices(joint);
    if (!rig || indices.length === 0) return null;
    const bone = rig.bones[indices[0]];
    const q = bone.quaternion;
    const t = bone.position.clone().sub(rig.rest[indices[0]]);
    return { rotation: [q.x, q.y, q.z, q.w], translation: [t.x, t.y, t.z] };
  }

  /** Pose que muestra el visor: giros y desplazamientos que no son de reposo, y los controles */
  getPose(): Pose {
    const pose: Pose = { rotations: new Map(), translations: new Map(), controls: new Map() };
    for (const j of this.animatableJoints()) {
      const p = this.getJointPose(j);
      if (!p) continue;
      if (Math.abs(p.rotation[3]) < 1 - 1e-9) pose.rotations.set(j, p.rotation);
      if (Math.hypot(...p.translation) > 1e-9) pose.translations.set(j, p.translation);
    }
    for (const [id, c] of this.controlPoses) {
      pose.controls.set(id, { rotation: [c.rotation.x, c.rotation.y, c.rotation.z, c.rotation.w], translation: [c.translation.x, c.translation.y, c.translation.z] });
    }
    return pose;
  }

  /** Posición de cada articulación con la pose actual, en el espacio del modelo */
  getPosedJointPositions(): Vec3[] {
    return this.boneSpheres.map((s) => [s.position.x, s.position.y, s.position.z] as Vec3);
  }

  /** Las articulaciones y los controles siguen a sus huesos */
  private updatePosedSpheres(): void {
    const rig = this.rig;
    if (!rig) return;
    rig.root.updateMatrixWorld(true);
    const p = new THREE.Vector3();
    rig.bones.forEach((bone, b) => {
      const sphere = this.boneSpheres[b];
      if (!sphere?.parent) return;
      // La articulación está en la cabeza de sus hijos (así se ve si se desplaza); la punta, al final de su hueso
      const kids = rig.children[b];
      if (kids.length > 0 && rig.parents[b] !== null) p.setFromMatrixPosition(rig.bones[kids[0]].matrixWorld);
      else p.copy(rig.tip[b]).applyMatrix4(bone.matrixWorld);
      sphere.position.copy(sphere.parent.worldToLocal(p));
    });
    this.updateBoneLines();
    this.updateControls();
    this.updateAxesHelper();
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // RIG: SELECCIÓN, ESPACIO, CONTROLES Y DIBUJO
  // ═══════════════════════════════════════════════════════════════════════════

  /** Selección de articulaciones (`active` es la activa, con el gizmo) */
  setSelection(joints: number[], active: number): void {
    this.selectedSet = new Set(joints.filter((j) => j >= 0 && j < this.boneSpheres.length));
    if (active >= 0) this.selectedSet.add(active);
    if (active >= 0 && this.selectedControl) this.selectControl(null);
    this.selectBone(active, false);
  }

  getSelection(): number[] {
    return [...this.selectedSet];
  }

  /** Espacio de los ejes del gizmo y de la primera pulsación de X/Y/Z */
  setTransformSpace(space: TransformSpace): void {
    this.transformSpace = space;
    this.attachGizmo();
  }

  /** Colores, formas, bloqueos, ejes y controles del rig (ver `lib/rig.ts`) */
  setRigDisplay(display: RigDisplay | null): void {
    const deformChanged =
      (this.rigDisplay?.deform ?? []).join() !== (display?.deform ?? []).join();
    this.rigDisplay = display;
    if (deformChanged && this.rig) this.buildRig();
    this.rebuildControls();
    this.applyBoneDisplay();
    this.refreshSelectionColors();
    this.updateAxesHelper();
    this.attachGizmo();
  }

  /** Elige un control (o ninguno): las articulaciones quedan sin selección */
  selectControl(id: string | null): void {
    this.selectedControl = id && this.controlObjects.some((c) => c.control.id === id) ? id : null;
    if (this.selectedControl) {
      this.selectedSet.clear();
      this.selectedBoneIndex = -1;
      this.refreshSelectionColors();
    }
    this.recolorControls();
    this.attachGizmo();
  }

  private controlPose(id: string): { rotation: THREE.Quaternion; translation: THREE.Vector3 } {
    let pose = this.controlPoses.get(id);
    if (!pose) {
      pose = { rotation: new THREE.Quaternion(), translation: new THREE.Vector3() };
      this.controlPoses.set(id, pose);
    }
    return pose;
  }

  /** Giro y desplazamiento del control respecto de su reposo */
  getControlPose(id: string): { rotation: Quat; translation: Vec3 } {
    const { rotation: r, translation: t } = this.controlPose(id);
    return { rotation: [r.x, r.y, r.z, r.w], translation: [t.x, t.y, t.z] };
  }

  private setControlPose(id: string, rotation: THREE.Quaternion, translation: THREE.Vector3): void {
    const pose = this.controlPose(id);
    pose.rotation.copy(rotation);
    pose.translation.copy(translation);
    this.updateControls();
  }

  /**
   * Lo que el control sigue, en el espacio del modelo: cuánto se movió el
   * hueso de su articulación desde el reposo (identidad si no tiene padre o
   * no hay rig)
   */
  private controlFollow(control: RigControl): THREE.Matrix4 {
    const rig = this.rig;
    const bones = this.skeletonData?.bones;
    if (!rig || !bones || control.parent === null) return new THREE.Matrix4();
    const joint = bones.findIndex((b) => b.name === control.parent);
    if (joint < 0) return new THREE.Matrix4();
    const index = this.jointBoneIndices(joint)[0] ?? joint;
    const bone = rig.bones[index];
    if (!bone) return new THREE.Matrix4();
    rig.root.updateMatrixWorld(true);
    const head = new THREE.Vector3(...bones[bones[index].parent ?? index].position);
    const posed = this.meshGroup.matrixWorld.clone().invert().multiply(bone.matrixWorld);
    return posed.multiply(new THREE.Matrix4().makeTranslation(head.negate()));
  }

  /** Giro en mundo del marco que sigue el control */
  private controlFollowQuaternion(id: string): THREE.Quaternion {
    const entry = this.controlObjects.find((c) => c.control.id === id);
    const world = this.meshGroup.getWorldQuaternion(new THREE.Quaternion());
    if (!entry) return world;
    const q = new THREE.Quaternion();
    this.controlFollow(entry.control).decompose(new THREE.Vector3(), q, new THREE.Vector3());
    return world.multiply(q);
  }

  /** Mueve el control `delta` (en mundo) desde el desplazamiento `start` */
  // ─── Papel cebolla ──────────────────────────────────────────────────────

  private onion: { objects: THREE.Object3D[]; skeletons: THREE.Skeleton[] } = { objects: [], skeletons: [] };

  private clearOnionSkin(): void {
    for (const o of this.onion.objects) {
      this.meshGroup.remove(o);
      o.traverse((x) => {
        if (x instanceof THREE.LineSegments) x.geometry.dispose();
        if (x instanceof THREE.LineSegments || x instanceof THREE.SkinnedMesh) (x.material as THREE.Material).dispose();
      });
    }
    this.onion.skeletons.forEach((s) => s.dispose());
    this.onion = { objects: [], skeletons: [] };
  }

  /**
   * Papel cebolla: la pose de cuadros vecinos como fantasmas (huesos y, con
   * `mesh`, la malla) del color y la opacidad de cada uno
   */
  setOnionSkin(ghosts: { pose: Pose; color: string; opacity: number }[], mesh: boolean): void {
    this.clearOnionSkin();
    const rig = this.rig;
    const skeleton = this.skeletonData;
    if (!rig || !skeleton) return;
    for (const ghost of ghosts) {
      // Huesos propios del fantasma, con la misma cinemática que el rig
      const root = new THREE.Group();
      const bones = rig.rest.map((r, b) => {
        const bone = new THREE.Bone();
        bone.position.copy(r);
        void b;
        return bone;
      });
      bones.forEach((bone, b) => (rig.parents[b] === null ? root : bones[rig.parents[b]!]).add(bone));
      const indices = (j: number) => (rig.parents[j] === null ? [j] : rig.children[j]);
      for (const [j, q] of ghost.pose.rotations) for (const b of indices(j)) bones[b]?.quaternion.set(...q);
      for (const [j, t] of ghost.pose.translations) for (const b of indices(j)) bones[b]?.position.copy(rig.rest[b]).add(new THREE.Vector3(...t));
      this.meshGroup.add(root);
      root.updateMatrixWorld(true);
      const joint = (b: number) => {
        const kids = rig.children[b];
        const p = new THREE.Vector3();
        if (kids.length > 0 && rig.parents[b] !== null) p.setFromMatrixPosition(bones[kids[0]].matrixWorld);
        else p.copy(rig.tip[b]).applyMatrix4(bones[b].matrixWorld);
        return root.parent!.worldToLocal(p);
      };
      const positions = skeleton.bones.map((_, b) => joint(b));
      const points = skeleton.edges.flatMap(([a, b]) => [positions[a], positions[b]]);
      const lines = new THREE.LineSegments(
        new THREE.BufferGeometry().setFromPoints(points),
        new THREE.LineBasicMaterial({ color: ghost.color, transparent: true, opacity: ghost.opacity, depthTest: false })
      );
      lines.renderOrder = 2;
      this.meshGroup.add(lines);
      this.onion.objects.push(root, lines);
      if (mesh && rig.mesh) {
        const s = new THREE.Skeleton(bones);
        const skinned = new THREE.SkinnedMesh(
          // Siempre la completa: el LOD se libera con el rig o al invalidarse
          this.fullSkinGeometry ?? rig.mesh.geometry,
          new THREE.MeshBasicMaterial({ color: ghost.color, transparent: true, opacity: ghost.opacity * 0.5, depthWrite: false })
        );
        skinned.frustumCulled = false;
        setDqSkinning(skinned.material as THREE.Material, this.dualQuaternion);
        skinned.bind(s, rig.mesh.bindMatrix);
        this.meshGroup.add(skinned);
        this.onion.objects.push(skinned);
        this.onion.skeletons.push(s);
      }
    }
  }

  // ─── Trayectorias ───────────────────────────────────────────────────────

  private paths: { id: string; frames: number[]; keys: Set<number>; points: THREE.Vector3[]; object: THREE.Group }[] = [];

  /**
   * Trayectorias (espacio del modelo): la línea cuadro a cuadro, un punto
   * por cuadro y uno grande por key; las keys se arrastran
   */
  setMotionPaths(paths: { id: string; points: Vec3[]; frames: number[]; keys: number[]; color: string }[]): void {
    for (const p of this.paths) {
      this.meshGroup.remove(p.object);
      p.object.traverse((x) => {
        if (x instanceof THREE.Line || x instanceof THREE.Points) {
          x.geometry.dispose();
          (x.material as THREE.Material).dispose();
        }
      });
    }
    this.paths = paths.map((p) => {
      const points = p.points.map((v) => new THREE.Vector3(...v));
      const group = new THREE.Group();
      const line = new THREE.Line(
        new THREE.BufferGeometry().setFromPoints(points),
        new THREE.LineBasicMaterial({ color: p.color, transparent: true, opacity: 0.8, depthTest: false })
      );
      line.renderOrder = 9;
      const dots = new THREE.Points(
        new THREE.BufferGeometry().setFromPoints(points),
        new THREE.PointsMaterial({ color: p.color, size: 3, sizeAttenuation: false, depthTest: false })
      );
      dots.renderOrder = 9;
      const keys = new Set(p.keys);
      const keyPoints = points.filter((_, i) => keys.has(p.frames[i]));
      const keyDots = new THREE.Points(
        new THREE.BufferGeometry().setFromPoints(keyPoints),
        new THREE.PointsMaterial({ color: 0xf8f8f2, size: 8, sizeAttenuation: false, depthTest: false })
      );
      keyDots.renderOrder = 10;
      group.add(line, dots, keyDots);
      this.meshGroup.add(group);
      return { id: p.id, frames: p.frames, keys, points, object: group };
    });
  }

  /** Key de una trayectoria bajo el cursor (a menos de 8 px) */
  private pickPathKey(e: PointerEvent): { id: string; frame: number } | null {
    if (this.paths.length === 0) return null;
    const rect = this.canvas.getBoundingClientRect();
    const mx = e.clientX - rect.left;
    const my = e.clientY - rect.top;
    let best: { id: string; frame: number } | null = null;
    let bestD = 8;
    const v = new THREE.Vector3();
    for (const p of this.paths) {
      p.points.forEach((pt, i) => {
        if (!p.keys.has(p.frames[i])) return;
        v.copy(pt).applyMatrix4(this.meshGroup.matrixWorld).project(this.camera);
        if (v.z > 1) return;
        const d = Math.hypot(((v.x + 1) / 2) * rect.width - mx, ((1 - v.y) / 2) * rect.height - my);
        if (d < bestD) {
          bestD = d;
          best = { id: p.id, frame: p.frames[i] };
        }
      });
    }
    return best;
  }

  /**
   * Empieza a arrastrar desde una trayectoria: la articulación con IK
   * automático (su cadena la sigue) o el control; se confirma al soltar
   */
  startPathDrag(target: { joint: number } | { control: string }): void {
    if (this.modal) return;
    if ("control" in target) {
      this.selectControl(target.control);
      if (this.startModal("grab") && this.modal) (this.modal as { release?: boolean }).release = true;
      return;
    }
    this.selectBone(target.joint);
    const auto = this.autoIk;
    this.autoIk = { ...auto, enabled: true };
    const started = this.startModal("grab");
    this.autoIk = auto;
    if (started && this.modal) (this.modal as { release?: boolean }).release = true;
  }

  /** Avisa que un control se mueve, como mucho una vez por cuadro */
  private scheduleControlsDragged(): void {
    if (this.dragFrame !== null) return;
    this.dragFrame = requestAnimationFrame(() => {
      this.dragFrame = null;
      this.callbacks.onControlsDragged?.();
    });
  }

  /**
   * Pone las articulaciones en `pose` sin tocar los controles, aunque haya
   * una operación en curso (el IK en vivo mientras se arrastra un control)
   */
  setJointsPose(pose: Pose): void {
    const rig = this.rig;
    if (!rig) return;
    this.markMotion();
    rig.bones.forEach((bone, b) => {
      bone.quaternion.identity();
      bone.position.copy(rig.rest[b]);
    });
    this.writePose({ rotations: pose.rotations, translations: pose.translations, controls: new Map() });
  }

  /** IK automático al arrastrar con G (sin controles): hasta la raíz o hasta la primera ramificación */
  setAutoIk(settings: { enabled: boolean; toRoot: boolean }): void {
    this.autoIk = settings;
  }

  /** Piel del rig con cuaterniones duales (no se estrangula al girar sobre el eje) */
  private dualQuaternion = false;
  setDualQuaternion(on: boolean): void {
    this.dualQuaternion = on;
    this.applyDualQuaternion();
  }

  private applyDualQuaternion(): void {
    const rig = this.rig;
    if (!rig) return;
    const meshes = [rig.mesh, rig.wireframe, ...this.onion.objects.filter((o): o is THREE.SkinnedMesh => o instanceof THREE.SkinnedMesh)];
    for (const mesh of meshes) {
      if (!mesh) continue;
      const materials = Array.isArray(mesh.material) ? mesh.material : [mesh.material];
      materials.forEach((m) => setDqSkinning(m, this.dualQuaternion));
    }
  }

  /**
   * Cadena del IK automático: sube desde `effector` sin pasar por una
   * articulación bloqueada, por una que se ramifica ni por la raíz (salvo
   * "hasta la raíz")
   */
  private autoIkChain(effector: number): number[] {
    const rig = this.rig!;
    const chain = [effector];
    let p = rig.parents[effector];
    while (p !== null && this.rigDisplay?.locked[p] !== true) {
      if (!this.autoIk.toRoot && (rig.children[p].length > 1 || rig.parents[p] === null)) break;
      chain.unshift(p);
      p = rig.parents[p];
    }
    return chain;
  }

  /** CCD sobre el rig: la punta de `chain` hacia `target` (en mundo), desde la pose de partida */
  private solveAutoIk(chain: number[], starts: JointStart[], target: THREE.Vector3): void {
    for (const s of starts) this.restoreJoint(s);
    this.updatePosedSpheres();
    const effector = this.boneSpheres[chain[chain.length - 1]];
    const P = new THREE.Vector3();
    const E = new THREE.Vector3();
    for (let it = 0; it < 12; it++) {
      for (let k = chain.length - 2; k >= 0; k--) {
        const joint = chain[k];
        const bone = this.jointBones(joint)[0];
        if (!bone) continue;
        this.boneSpheres[joint].getWorldPosition(P);
        effector.getWorldPosition(E);
        const from = E.clone().sub(P);
        const to = target.clone().sub(P);
        if (from.lengthSq() < 1e-16 || to.lengthSq() < 1e-16) continue;
        const delta = new THREE.Quaternion().setFromUnitVectors(from.normalize(), to.normalize());
        this.rotateJoint(joint, bone.quaternion.clone(), delta);
      }
      if (effector.getWorldPosition(E).distanceTo(target) < 1e-5 * this.jointRadius()) break;
    }
  }

  private moveControlTo(id: string, start: THREE.Vector3, delta: THREE.Vector3): void {
    const entry = this.controlObjects.find((c) => c.control.id === id);
    if (!entry) return;
    // Del mundo al marco que sigue: sin traslación, solo giro
    const toLocal = this.controlFollowQuaternion(id).invert();
    const local = delta.clone().applyQuaternion(toLocal);
    this.controlPose(id).translation.copy(start).add(local);
    this.updateControls();
    this.scheduleControlsDragged();
  }

  private rotateControl(id: string, start: THREE.Quaternion, delta: THREE.Quaternion): void {
    const frame = this.controlFollowQuaternion(id);
    const local = frame.clone().invert().multiply(delta).multiply(frame).multiply(start).normalize();
    this.controlPose(id).rotation.copy(local);
    this.updateControls();
    this.scheduleControlsDragged();
  }

  /** Rehace los dibujos de los controles */
  private rebuildControls(): void {
    for (const { object } of this.controlObjects) {
      this.controlsGroup.remove(object);
      object.traverse((o) => {
        if (o instanceof THREE.LineSegments) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
    }
    const controls = this.rigDisplay?.controls ?? [];
    this.controlObjects = controls.map((control) => {
      const object = new THREE.Group();
      object.name = `control:${control.id}`;
      const lines = new THREE.LineSegments(
        controlShapeGeometry(control.shape),
        new THREE.LineBasicMaterial({ depthTest: false, transparent: true })
      );
      lines.renderOrder = 7;
      object.add(lines);
      this.controlsGroup.add(object);
      return { control, object };
    });
    if (this.selectedControl && !controls.some((c) => c.id === this.selectedControl)) this.selectedControl = null;
    for (const id of [...this.controlPoses.keys()]) if (!controls.some((c) => c.id === id)) this.controlPoses.delete(id);
    this.recolorControls();
    this.updateControls();
  }

  private recolorControls(): void {
    for (const { control, object } of this.controlObjects) {
      const lines = object.children[0] as THREE.LineSegments;
      const selected = control.id === this.selectedControl;
      const material = lines.material as THREE.LineBasicMaterial;
      material.color.set(selected ? 0xf8f8f2 : (control.color ?? "#8be9fd"));
      material.opacity = selected ? 1 : 0.85;
    }
  }

  /** Ubica cada control: lo que sigue × reposo × su pose */
  private updateControls(): void {
    this.controlsGroup.visible = this.settings.showSkeleton;
    for (const { control, object } of this.controlObjects) {
      const pose = this.controlPoses.get(control.id);
      const local = new THREE.Matrix4().compose(
        new THREE.Vector3(...control.position).add(pose?.translation ?? new THREE.Vector3()),
        pose?.rotation ?? new THREE.Quaternion(),
        new THREE.Vector3(1, 1, 1)
      );
      const m = this.controlFollow(control).multiply(local);
      m.decompose(object.position, object.quaternion, object.scale);
      object.scale.setScalar(Math.max(control.size, 1e-6));
    }
  }

  /** Arrastre del gizmo sobre un control: su pose sale de dónde quedó el dibujo */
  private controlFromObject(id: string): void {
    const entry = this.controlObjects.find((c) => c.control.id === id);
    if (!entry) return;
    const { control, object } = entry;
    const world = new THREE.Matrix4().compose(object.position, object.quaternion, new THREE.Vector3(1, 1, 1));
    const local = this.controlFollow(control).invert().multiply(world);
    const position = new THREE.Vector3();
    const rotation = new THREE.Quaternion();
    local.decompose(position, rotation, new THREE.Vector3());
    const pose = this.controlPose(id);
    pose.translation.copy(position.sub(new THREE.Vector3(...control.position)));
    pose.rotation.copy(rotation);
    object.scale.setScalar(Math.max(control.size, 1e-6));
    this.scheduleControlsDragged();
  }

  /**
   * Dibuja el rango de giro de `joint`: el cono por el que puede apuntar su
   * hueso (rótula) o el abanico de la bisagra, con huesos fantasma en los
   * extremos. `length` es el largo del hueso; `null` lo quita.
   */
  setLimitGizmo(gizmo: { joint: number; limits: JointLimits; length: number } | null): void {
    if (this.limitGizmo) {
      this.scene.remove(this.limitGizmo.group);
      this.limitGizmo.group.traverse((o) => {
        if (o instanceof THREE.Mesh || o instanceof THREE.Line) {
          o.geometry.dispose();
          (o.material as THREE.Material).dispose();
        }
      });
      this.limitGizmo = null;
    }
    if (!gizmo) return;
    const { limits } = gizmo;
    // Direcciones del borde, en ejes de la articulación (el hueso en reposo es +Y)
    let rim: THREE.Vector3[];
    let ghosts: THREE.Vector3[];
    if (limits.kind === "hinge") {
      const lo = limits.min ?? -90;
      const hi = limits.max ?? 90;
      const steps = Math.max(2, Math.ceil((hi - lo) / 5));
      rim = Array.from({ length: steps + 1 }, (_, i) => {
        const a = THREE.MathUtils.degToRad(lo + ((hi - lo) * i) / steps);
        return new THREE.Vector3(0, Math.cos(a), Math.sin(a));
      });
      ghosts = [rim[0], rim[rim.length - 1]];
    } else {
      const border = limits.swing ? boundaryPoints(limits.swing, 48) : [];
      rim = border.map((p) => new THREE.Vector3(...diskDirection(p)));
      if (rim.length > 0) rim.push(rim[0]);
      ghosts = rim.filter((_, i) => i % Math.max(1, Math.floor(rim.length / 6)) === 0);
    }
    const group = new THREE.Group();
    if (rim.length >= 2) {
      const fan: number[] = [];
      for (let i = 0; i < rim.length - 1; i++) fan.push(0, 0, 0, ...rim[i].toArray(), ...rim[i + 1].toArray());
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("position", new THREE.Float32BufferAttribute(fan, 3));
      const fill = new THREE.Mesh(
        geometry,
        new THREE.MeshBasicMaterial({ color: 0xbd93f9, transparent: true, opacity: 0.16, side: THREE.DoubleSide, depthTest: false, depthWrite: false })
      );
      fill.renderOrder = 3;
      const border = new THREE.Line(new THREE.BufferGeometry().setFromPoints(rim), new THREE.LineBasicMaterial({ color: 0xbd93f9, depthTest: false }));
      border.renderOrder = 4;
      group.add(fill, border);
    }
    const ghostPoints = ghosts.flatMap((d) => [new THREE.Vector3(), d]);
    const ghostLines = new THREE.LineSegments(
      new THREE.BufferGeometry().setFromPoints(ghostPoints),
      new THREE.LineBasicMaterial({ color: 0xf8f8f2, transparent: true, opacity: 0.55, depthTest: false })
    );
    ghostLines.renderOrder = 4;
    group.add(ghostLines);
    group.scale.setScalar(gizmo.length);
    this.scene.add(group);
    this.limitGizmo = { joint: gizmo.joint, group };
    this.updateLimitGizmo();
  }

  /** El dibujo del rango sigue a la articulación (en el marco de su padre: el rango no gira con ella) */
  private updateLimitGizmo(): void {
    const g = this.limitGizmo;
    if (!g) return;
    const sphere = this.boneSpheres[g.joint];
    g.group.visible = !!sphere && this.settings.showSkeleton && !this.isJointHidden(g.joint);
    if (!sphere) return;
    sphere.getWorldPosition(g.group.position);
    g.group.quaternion.copy(this.jointAxesWorld(g.joint, null));
  }

  /** Ejes X/Y/Z (rojo, verde, azul) de la articulación activa */
  private updateAxesHelper(): void {
    this.updateLimitGizmo();

    const joint = this.selectedBoneIndex;
    const sphere = this.boneSpheres[joint];
    if (!this.rigDisplay || !sphere || this.isJointHidden(joint)) {
      if (this.axesHelper) this.axesHelper.visible = false;
      return;
    }
    if (!this.axesHelper) {
      const geometry = new THREE.BufferGeometry();
      geometry.setAttribute("position", new THREE.Float32BufferAttribute([0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1], 3));
      const colors = [0xff5555, 0xff5555, 0x50fa7b, 0x50fa7b, 0x8be9fd, 0x8be9fd].flatMap((c) => new THREE.Color(c).toArray());
      geometry.setAttribute("color", new THREE.Float32BufferAttribute(colors, 3));
      this.axesHelper = new THREE.LineSegments(geometry, new THREE.LineBasicMaterial({ vertexColors: true, depthTest: false }));
      this.axesHelper.renderOrder = 8;
      this.scene.add(this.axesHelper);
    }
    const own = this.rig ? this.jointBones(joint)[0]?.quaternion ?? null : null;
    this.axesHelper.visible = this.settings.showSkeleton;
    sphere.getWorldPosition(this.axesHelper.position);
    this.axesHelper.quaternion.copy(this.jointAxesWorld(joint, own));
    this.axesHelper.scale.setScalar(this.jointRadius() * 5);
  }

  /** Esferas: violeta la activa, rosa las demás elegidas; si no, el color del hueso */
  private refreshSelectionColors(): void {
    this.boneSpheres.forEach((sphere, i) => {
      const material = sphere.material as THREE.MeshBasicMaterial;
      const own = this.rigDisplay?.colors[i];
      if (i === this.selectedBoneIndex) material.color.setHex(0xbd93f9);
      else if (this.selectedSet.has(i)) material.color.setHex(0xff79c6);
      else if (own) material.color.set(own);
      else material.color.setHex(sphere.userData.isLeaf ? 0x50fa7b : 0xffb86c);
    });
    this.recolorBoneShapes();
  }

  /** Dirección hacia la cámara desde el centro de la vista (espacio del modelo) */
  cameraDirection(): Vec3 {
    const d = this.camera.position.clone().sub(this.controls.target);
    d.applyQuaternion(this.meshGroup.getWorldQuaternion(new THREE.Quaternion()).invert()).normalize();
    return [d.x, d.y, d.z];
  }

  /** Normal del vértice de la malla más cercano a `point` (espacio del modelo) */
  nearestNormal(point: Vec3): Vec3 | null {
    const mesh = this.meshData;
    if (!mesh) return null;
    const { normals } = mesh;
    // La rejilla del pincel (se arma una vez por malla) en vez de recorrer todos los vértices
    const best = this.brushGrid().nearest(point[0], point[1], point[2]);
    return best < 0 ? null : [normals[3 * best], normals[3 * best + 1], normals[3 * best + 2]];
  }

  // ═══════════════════════════════════════════════════════════════════════════
  // RENDER DE UNA IMAGEN
  // ═══════════════════════════════════════════════════════════════════════════

  /** Marco de render en pantalla: relación de aspecto que saldrá, o null si no se muestra */
  private renderFrameAspect: number | null = null;
  private renderFrame: HTMLDivElement | null = null;
  /** Mientras se renderiza, el visor no dibuja ni se redimensiona: la cámara está prestada */
  private stillBusy = false;

  /** Tamaño de la vista en píxeles reales (lo que sale con el tamaño "Pantalla" del render) */
  getViewSize(): { width: number; height: number } {
    const ratio = this.fullRatio;
    return { width: Math.round(this.canvas.clientWidth * ratio), height: Math.round(this.canvas.clientHeight * ratio) };
  }

  /** Muestra (o quita con `null`) el marco con el área exacta de la imagen a renderizar */
  setRenderFrame(aspect: number | null): void {
    this.renderFrameAspect = aspect;
    this.updateRenderFrame();
  }

  /** El marco del render para esa relación de aspecto: en píxeles CSS dentro del visor y en píxeles reales */
  getRenderFrameRect(
    aspect: number,
    /** Elemento donde se dibujará algo sobre el marco (la vista previa): las coordenadas salen respecto a él */
    host?: HTMLElement | null,
  ): { css: { x: number; y: number; w: number; h: number }; pixels: { width: number; height: number } } {
    const w = this.canvas.clientWidth;
    const h = this.canvas.clientHeight;
    const rect = renderFrameRect(w, h, aspect);
    const ratio = this.fullRatio;
    // Sin `host`, respecto al padre del lienzo (como el marco). Con `host`, corrige lo que haya entre
    // ambos (la cabecera del visor): si no, la imagen queda corrida hacia arriba
    let ox = this.canvas.offsetLeft;
    let oy = this.canvas.offsetTop;
    if (host) {
      const c = this.canvas.getBoundingClientRect();
      const o = host.getBoundingClientRect();
      ox = c.left - o.left - host.clientLeft;
      oy = c.top - o.top - host.clientTop;
    }
    return {
      css: { x: ox + rect.x, y: oy + rect.y, w: rect.w, h: rect.h },
      pixels: { width: Math.max(16, Math.round(rect.w * ratio)), height: Math.max(16, Math.round(rect.h * ratio)) },
    };
  }

  private updateRenderFrame(): void {
    const aspect = this.renderFrameAspect;
    if (aspect === null) {
      if (this.renderFrame) this.renderFrame.style.display = "none";
      return;
    }
    if (!this.renderFrame) {
      const box = document.createElement("div");
      // La sombra gigante oscurece lo que queda fuera del marco
      box.style.cssText =
        "position:absolute;pointer-events:none;z-index:4;box-sizing:border-box;border:1px solid var(--accent, #bd93f9);box-shadow:0 0 0 9999px rgba(0,0,0,0.4)";
      this.canvas.parentElement?.appendChild(box);
      this.renderFrame = box;
    }
    const w = this.canvas.clientWidth;
    const h = this.canvas.clientHeight;
    if (!w || !h) return;
    const rect = renderFrameRect(w, h, aspect);
    const style = this.renderFrame.style;
    style.display = "block";
    style.left = `${this.canvas.offsetLeft + rect.x}px`;
    style.top = `${this.canvas.offsetTop + rect.y}px`;
    style.width = `${rect.w}px`;
    style.height = `${rect.h}px`;
  }

  private studioMesh: THREE.Mesh | null = null;

  /**
   * Muestra el fondo de estudio en el visor (como saldrá en el render) o lo quita con `null`.
   * El muro queda detrás del modelo según hacia dónde mira la cámara ahora; al cambiar de
   * cámara se vuelve a llamar.
   */
  setStudio(opts: StudioOptions | null): void {
    if (this.studioMesh) {
      this.scene.remove(this.studioMesh);
      disposeStudioSet(this.studioMesh);
      this.studioMesh = null;
    }
    const mesh = this.rig?.mesh ?? this.currentMesh;
    if (!opts || !mesh) return;
    const box = new THREE.Box3().setFromObject(mesh);
    if (box.isEmpty()) return;
    this.studioMesh = makeStudioSet(box, this.camera.getWorldDirection(new THREE.Vector3()), opts);
    this.scene.add(this.studioMesh);
    this.requestRender();
  }

  /** La cámara tal como se ve y las luces del visor, para renderizar con GeppettoRay */
  getRayView(): RayView {
    const cam = this.camera;
    const position = cam.getWorldPosition(new THREE.Vector3());
    const forward = cam.getWorldDirection(new THREE.Vector3());
    const up = new THREE.Vector3(0, 1, 0).applyQuaternion(cam.getWorldQuaternion(new THREE.Quaternion()));
    const tuple = (v: THREE.Vector3): [number, number, number] => [v.x, v.y, v.z];
    return {
      position: tuple(position),
      target: tuple(position.clone().add(forward)),
      up: tuple(up),
      fov: cam.fov,
      viewAspect: this.canvas.clientWidth / Math.max(1, this.canvas.clientHeight),
      lights: this.lightRig.get(),
    };
  }

  /**
   * Renderiza lo que se ve al tamaño pedido y devuelve la imagen codificada.
   * Sale de la misma cámara, recortada alrededor del centro si la relación de aspecto es otra.
   */
  async renderStill(opts: RenderStillOptions, onProgress?: (fraction: number) => void, signal?: AbortSignal): Promise<StillImage> {
    if (this.stillBusy) throw new Error(tr("Ya hay un render en curso"));
    this.restoreQuality();
    const hidden: THREE.Object3D[] = [];
    if (opts.hideGrid) hidden.push(this.grid);
    if (opts.hideSkeleton) hidden.push(this.skeletonGroup, this.controlsGroup);
    if (opts.hideSkeleton && this.limitGizmo) hidden.push(this.limitGizmo.group);
    if (opts.hideGizmos) {
      const gizmo = this.transformControls?.getHelper();
      for (const o of [gizmo, this.sunMarker, this.brushCursor, this.axesHelper, this.placementGroup, this.measureGroup, this.ghostGroup]) {
        if (o) hidden.push(o);
      }
    }
    if (opts.hideSelection) {
      for (const o of [this.nodeHighlight, this.nodeHover, this.previewOverlay]) if (o) hidden.push(o);
    }
    const visible = hidden.map((o) => o.visible);
    const mesh = this.rig?.mesh ?? this.currentMesh;
    const glowMaterials = this.glowMaterials;
    const strength = this.glowStrength;
    const camera = this.camera;
    this.stillBusy = true;
    hidden.forEach((o) => (o.visible = false));
    // Luces del render y suelo con sombra: solo durante la imagen
    const savedLights = this.lightRig.get();
    if (opts.lights) {
      this.lightRig.set(opts.lights);
      this.placeLights();
    }
    // Fondo de estudio: orientado según la cámara de esta imagen (el del visor, si lo hay, se oculta)
    let studio: THREE.Mesh | null = null;
    const liveStudioVisible = this.studioMesh?.visible ?? false;
    if (this.studioMesh) this.studioMesh.visible = false;
    if (opts.studio && mesh) {
      const box = new THREE.Box3().setFromObject(mesh);
      if (!box.isEmpty()) {
        studio = makeStudioSet(box, camera.getWorldDirection(new THREE.Vector3()), opts.studio);
        this.scene.add(studio);
      }
    }
    let ground: THREE.Mesh | null = null;
    const groundBox = !studio && opts.groundShadow && opts.shadows && mesh ? new THREE.Box3().setFromObject(mesh) : null;
    if (groundBox && !groundBox.isEmpty()) {
      ground = makeShadowGround(groundBox);
      this.scene.add(ground);
    }
    // Los renders siempre salen con la malla completa, no con el LOD de la animación
    let backToLod = () => {};
    try {
      backToLod = this.holdFullMesh();
      // Con el dibujador nuevo, la imagen sale igual con WebGL (render por partes,
      // sombras, posproceso), con sus propios reflejos
      const stillRenderer = usingGpuRenderer() ? this.webglStillRenderer() : this.renderer;
      if (stillRenderer !== this.renderer && this.scene.environment && this.scene.environment === this.lightRig.environment) {
        const liveEnvironment = this.scene.environment;
        this.scene.environment = this.stillEnvironment!;
        const restore = backToLod;
        backToLod = () => {
          this.scene.environment = liveEnvironment;
          restore();
        };
      }
      return await renderStillImage(
        {
          renderer: stillRenderer,
          scene: this.scene,
          camera,
          viewAspect: this.canvas.clientWidth / Math.max(1, this.canvas.clientHeight),
          key: {
            light: this.lightRig.key,
            center: this.lightRig.key.target.position.clone(),
            radius: this.currentMesh ? Math.max(new THREE.Box3().setFromObject(this.currentMesh).getSize(new THREE.Vector3()).length(), 1e-3) : 5,
          },
          glow:
            glowMaterials && mesh?.visible
              ? (halo, target) => halo.render(this.scene, camera, mesh, glowMaterials, strength, target)
              : null,
        },
        opts,
        onProgress,
        signal,
      );
    } finally {
      if (studio) {
        this.scene.remove(studio);
        disposeStudioSet(studio);
      }
      if (this.studioMesh) this.studioMesh.visible = liveStudioVisible;
      if (ground) {
        this.scene.remove(ground);
        ground.geometry.dispose();
        (ground.material as THREE.Material).dispose();
      }
      if (opts.lights) {
        this.lightRig.set(savedLights);
        this.placeLights();
      }
      hidden.forEach((o, i) => (o.visible = visible[i]));
      this.stillBusy = false;
      backToLod();
      this.onResize();
    }
  }

  // ─── Diagnóstico para el conector (herramienta `viewer`) ───────────────────

  /** Cómo está el visor: dibujador, FPS, tamaño y lo cargado */
  diagnostics(): Record<string, unknown> {
    const size = this.renderer.getSize(new THREE.Vector2());
    const mesh = this.meshData;
    return {
      renderer: usingGpuRenderer() ? `three ${THREE.REVISION} WebGPURenderer (${gpuStatus().backend ?? "arrancando"})` : `three ${THREE.REVISION} WebGLRenderer`,
      fps: this.lastFps,
      canvas: [Math.round(size.x), Math.round(size.y)],
      pixelRatio: this.renderer.getPixelRatio(),
      vertices: mesh ? mesh.positions.length / 3 : 0,
      triangles: mesh ? mesh.indices.length / 3 : 0,
      weights: !!this.weightsData,
      bones: this.skeletonData?.bones.length ?? 0,
      posed: this.pose !== null,
      cloudPoints: this.cloud?.count ?? 0,
      animating: this.animationMode,
    };
  }

  /** La vista tal como se ve (PNG, el lado mayor en `maxSide` px como mucho) */
  captureView(maxSide = 1024): string {
    this.restoreQuality();
    this.withFullMesh(() => {
      this.quad?.render();
      this.renderer.render(this.scene, this.camera);
      this.cameraRig.renderCube(this.renderer);
    });
    const source = this.renderer.domElement;
    const k = Math.min(1, maxSide / Math.max(source.width, source.height, 1));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(source.width * k));
    canvas.height = Math.max(1, Math.round(source.height * k));
    canvas.getContext("2d")?.drawImage(source, 0, 0, canvas.width, canvas.height);
    return canvas.toDataURL("image/png");
  }

  /**
   * Mediciones en la app real: `frame` (dibujar la vista), `brush` (rejilla,
   * vecinos y búsquedas del pincel), `influence` (vista previa de huesos en
   * Rust y en TS) y `pose` (girar una articulación con pesos: vista previa en
   * GPU y cálculo final). No cambian el trabajo: la pose vuelve a como estaba
   */
  async benchmark(kind: string): Promise<Record<string, unknown>> {
    const ms = (t0: number) => Math.round((performance.now() - t0) * 100) / 100;
    const mesh = this.meshData;
    if (kind === "frame") {
      const times: number[] = [];
      for (let i = 0; i < 30; i++) {
        const t0 = performance.now();
        this.renderer.render(this.scene, this.camera);
        times.push(ms(t0));
        await new Promise((r) => requestAnimationFrame(r));
      }
      return { frames: 30, avgMs: Math.round((times.reduce((a, b) => a + b, 0) / times.length) * 100) / 100, maxMs: Math.max(...times), note: "tiempo de CPU por cuadro (con WebGPU la GPU sigue después)" };
    }
    if (!mesh) return { error: "no hay un modelo cargado en el visor" };
    if (kind === "brush") {
      let t0 = performance.now();
      const grid = new VertexGrid(mesh.positions);
      const gridMs = ms(t0);
      t0 = performance.now();
      meshNeighbors(mesh.positions, mesh.indices);
      const neighborsMs = ms(t0);
      const box = boundsAfter(mesh.positions);
      const radius = 0.03 * box.getSize(new THREE.Vector3()).length();
      const n = mesh.positions.length / 3;
      let hits = 0;
      t0 = performance.now();
      for (let i = 0; i < 50; i++) {
        const v = Math.floor(Math.random() * n);
        hits += grid.within(mesh.positions[3 * v], mesh.positions[3 * v + 1], mesh.positions[3 * v + 2], radius).vertices.length;
      }
      return { vertices: n, gridMs, neighborsMs, dabQueryAvgMs: Math.round((ms(t0) / 50) * 1000) / 1000, avgVerticesPerDab: Math.round(hits / 50) };
    }
    const skeleton = this.skeletonData;
    if (kind === "influence") {
      if (!skeleton) return { error: "no hay esqueleto" };
      let t0 = performance.now();
      await estimateInfluenceAsync(mesh.positions, skeleton.bones);
      const backendMs = ms(t0);
      const n = mesh.positions.length / 3;
      let tsMs: number | null = null;
      if (n <= 300_000) {
        t0 = performance.now();
        estimateInfluence(mesh.positions, skeleton.bones);
        tsMs = ms(t0);
      }
      return { vertices: n, bones: skeleton.bones.length, backendMs, tsMs, note: tsMs === null ? "TS solo hasta 300 000 vértices" : "backendMs incluye el viaje (sin backend cae a TS)" };
    }
    if (kind === "pose") {
      const weights = this.weightsData;
      if (!skeleton || !weights || weights.numVertices * 3 !== mesh.positions.length) return { error: "hace falta un modelo con pesos calculados" };
      const joint = skeleton.bones.findIndex((b, i) => b.parent !== null && skeleton.bones.some((c) => c.parent === i));
      if (joint < 0) return { error: "el esqueleto no tiene una articulación con hijos" };
      const saved = this.pose ? new Map(this.pose.rotations) : null;
      const start = this.boneSpheres[joint].quaternion.clone();
      const axis = new THREE.Vector3(0, 0, 1);
      const updates: number[] = [];
      let gpu = false;
      for (let i = 1; i <= 20; i++) {
        const t0 = performance.now();
        this.applyPose(joint, new THREE.Quaternion().setFromAxisAngle(axis, (i * Math.PI) / 80).multiply(start));
        updates.push(ms(t0));
        gpu ||= !!this.posePreview?.hidden;
        await new Promise((r) => requestAnimationFrame(r));
      }
      const t0 = performance.now();
      this.settlePose();
      const settleMs = ms(t0);
      // Vuelve a como estaba
      if (saved && this.pose) {
        this.pose.rotations = saved;
        this.updatePose(true);
      } else {
        this.resetPose();
      }
      this.requestRender();
      return {
        vertices: weights.numVertices,
        joint: skeleton.bones[joint].name,
        gpuPreview: gpu,
        perMoveAvgMs: Math.round((updates.reduce((a, b) => a + b, 0) / updates.length) * 100) / 100,
        perMoveMaxMs: Math.max(...updates),
        settleMs,
      };
    }
    return { error: `medición desconocida: ${kind}` };
  }

  /**
   * Imagen chica de la vista (miniatura de la biblioteca de poses): el

   * cuadrado del centro, en JPEG
   */
  snapshot(size = 128): string {
    this.restoreQuality();
    const gizmo = this.transformControls?.getHelper();
    const gizmoVisible = gizmo?.visible ?? false;
    if (gizmo) gizmo.visible = false;
    this.withFullMesh(() => this.renderer.render(this.scene, this.camera));
    if (gizmo) gizmo.visible = gizmoVisible;
    const source = this.renderer.domElement;
    // Cuadrado alrededor de lo que se ve del modelo (articulaciones y malla), con margen
    const points = this.boneSpheres.map((s) => s.getWorldPosition(new THREE.Vector3()));
    const mesh = this.rig?.mesh ?? this.currentMesh;
    if (mesh) {
      const box = new THREE.Box3().setFromObject(mesh);
      if (!box.isEmpty()) {
        for (let i = 0; i < 8; i++) {
          points.push(new THREE.Vector3(i & 1 ? box.max.x : box.min.x, i & 2 ? box.max.y : box.min.y, i & 4 ? box.max.z : box.min.z));
        }
      }
    }
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (const p of points) {
      const q = p.project(this.camera);
      if (q.z > 1) continue;
      const x = ((q.x + 1) / 2) * source.width;
      const y = ((1 - q.y) / 2) * source.height;
      [x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x), Math.max(y1, y)];
    }
    let side = Math.min(source.width, source.height);
    let [cx, cy] = [source.width / 2, source.height / 2];
    if (Number.isFinite(x0)) {
      side = Math.min(side, Math.max(x1 - x0, y1 - y0, 16) * 1.15);
      cx = THREE.MathUtils.clamp((x0 + x1) / 2, side / 2, source.width - side / 2);
      cy = THREE.MathUtils.clamp((y0 + y1) / 2, side / 2, source.height - side / 2);
    }
    const canvas = document.createElement("canvas");
    canvas.width = size;
    canvas.height = size;
    canvas.getContext("2d")?.drawImage(source, cx - side / 2, cy - side / 2, side, side, 0, 0, size, size);
    return canvas.toDataURL("image/jpeg", 0.8);
  }

  /** Quita el modelo (proyecto de solo esqueleto): el esqueleto se anima solo */
  unloadMesh(): void {
    this.disposeRig();
    this.meshData = null;
    this.clearInfluence();
    this.clearMesh();
    this.buildRig();
  }

  private clearMesh(): void {
    this.disposePosePreview();
    const meshGeometry = this.currentMesh?.geometry;
    for (const key of ["nodeHighlight", "nodeHover", "faceOverlay", "maskOverlay"] as const) {
      const overlay = this[key];
      if (!overlay) continue;
      this.meshGroup.remove(overlay);
      overlay.geometry.dispose();
      (overlay.material as THREE.Material).dispose();
      this[key] = null;
    }
    if (this.currentMesh) {
      this.meshGroup.remove(this.currentMesh);
      disposeBvh(this.currentMesh);
      this.currentMesh.geometry.dispose();
      this.disposeMaterial(this.currentMesh.material);
      this.currentMesh = null;
    }

    if (this.currentWireframe) {
      // La geometría es la de currentMesh (se libera con ella), salvo con nodos ocultos
      if (this.currentWireframe.geometry !== meshGeometry) this.currentWireframe.geometry.dispose();
      this.meshGroup.remove(this.currentWireframe);
      (this.currentWireframe.material as THREE.Material).dispose();
      this.currentWireframe = null;
    }

    if (this.quadWireframe) {
      this.meshGroup.remove(this.quadWireframe);
      this.quadWireframe.geometry.dispose();
      (this.quadWireframe.material as THREE.Material).dispose();
      this.quadWireframe = null;
    }

    if (this.weightsMesh) {
      this.meshGroup.remove(this.weightsMesh);
      disposeBvh(this.weightsMesh);
      this.weightsMesh.geometry.dispose();
      (this.weightsMesh.material as THREE.Material).dispose();
      this.weightsMesh = null;
    }
  }

  private clearSkeleton(): void {
    while (this.skeletonGroup.children.length > 0) {
      const child = this.skeletonGroup.children[0];
      this.skeletonGroup.remove(child);
      child.traverse((o) => {
        if (o instanceof THREE.Mesh || o instanceof THREE.LineSegments) {
          o.geometry.dispose();
          if (Array.isArray(o.material)) {
            o.material.forEach((m) => m.dispose());
          } else {
            o.material.dispose();
          }
        }
      });
    }
    this.boneShapes = [];
  }

  /** Mueve la cámara en el plano de la vista `pixels` píxeles de pantalla (`dx`, `dy`: -1, 0 o 1; derecha y arriba, positivos) */
  panCamera(dx: number, dy: number, pixels: number): void {
    const k = pixels / Math.max(1, this.canvas.clientHeight);
    this.cameraRig.pan(dx * k, dy * k);
    this.placeLights();
  }

  /** Acerca (factor < 1) o aleja (> 1) la cámara */
  zoomCamera(factor: number): void {
    this.cameraRig.dolly(factor);
    this.placeLights();
  }

  /** Cámara de render: de golpe, mirando desde `direction` al modelo entero en una imagen de relación `aspect` */
  setRenderCamera(direction: Vec3, aspect: number, zoom = 1): void {
    const box = this.cloudBox() ?? (this.currentMesh ? new THREE.Box3().setFromObject(this.currentMesh) : this.skeletonBox());
    if (!box) return;
    this.cameraRig.frameFrom(new THREE.Vector3(...direction), box.getBoundingSphere(new THREE.Sphere()), aspect, zoom);
    this.placeLights();
  }

  /** Devuelve la cámara guardada con `getCameraPose` (tras renderizar desde otras) */
  restoreCameraPose(pose: CameraPose): void {
    this.cameraRig.setPose(pose, this.gridUnits.metersPerUnit);
    this.placeLights();
  }

  /** La vista de al abrir un archivo: tres cuartos (2, 1,5, 2), el modelo entero */
  private homeView(): void {
    const box = this.cloudBox() ?? (this.currentMesh ? new THREE.Box3().setFromObject(this.currentMesh) : this.skeletonBox());
    if (!box) return;
    this.cameraRig.frameFrom(new THREE.Vector3(2, 1.5, 2), box.getBoundingSphere(new THREE.Sphere()), this.camera.aspect);
    this.placeLights();
  }

  private fitCamera(): void {
    const box = this.cloudBox() ?? (this.currentMesh ? new THREE.Box3().setFromObject(this.currentMesh) : this.skeletonBox());
    if (!box) return;
    // Como en Diseñar: entera en pantalla, mirando desde donde se miraba
    this.cameraRig.frame(box.getBoundingSphere(new THREE.Sphere()));
    // Las luces se ubican alrededor del modelo
    this.placeLights();
  }

  // ORIENTACIÓN (piso, frente, origen)
  // ═══════════════════════════════════════════════════════════════════════════

  private getMousePosition(event: MouseEvent): THREE.Vector2 {
    const rect = this.canvas.getBoundingClientRect();
    return new THREE.Vector2(
      ((event.clientX - rect.left) / rect.width) * 2 - 1,
      -((event.clientY - rect.top) / rect.height) * 2 + 1
    );
  }

  private brickPicking = false;

  /** Con la vista previa de ladrillos: el clic izquierdo (sin arrastrar) elige una pieza */
  setBrickPicking(on: boolean): void {
    this.brickPicking = on;
  }

  /** Clic al orientar: un plano candidato, o la superficie (Shift en modo piso) */
  private onCanvasClick(event: MouseEvent): void {
    if (this.brickPicking && !this.placementMode && event.button === 0 && !event.altKey) {
      const down = this.resinDown;
      if (Math.hypot(event.clientX - down.x, event.clientY - down.y) > 4) return;
      this.raycaster.setFromCamera(this.getMousePosition(event), this.camera);
      const visible = this.meshGroup.children.filter((o): o is THREE.Mesh => o instanceof THREE.Mesh && o.visible);
      const hit = this.raycaster.intersectObjects(visible)[0];
      if (!hit?.face) {
        this.callbacks.onBrickPick?.(null);
        return;
      }
      // En las coordenadas de la malla (la vista previa no lleva el movimiento del objeto)
      const at = hit.object.worldToLocal(hit.point.clone());
      const normal = hit.face.normal;
      this.callbacks.onBrickPick?.({ point: [at.x, at.y, at.z], normal: [normal.x, normal.y, normal.z] });
      return;
    }
    if (!this.placementMode || event.button !== 0 || event.altKey) return;
    this.mouse = this.getMousePosition(event);
    this.raycaster.setFromCamera(this.mouse, this.camera);

    if (this.placementMode === "floor" && !event.shiftKey) {
      const hit = this.raycaster.intersectObjects(this.placementPlanes)[0];
      if (hit) this.callbacks.onPlacementPick?.({ kind: "candidate", index: this.placementPlanes.indexOf(hit.object as THREE.Mesh) });
      return;
    }
    const visible = this.meshGroup.children.filter((o): o is THREE.Mesh => o instanceof THREE.Mesh && o.visible);
    const hit = this.raycaster.intersectObjects(visible)[0];
    if (!hit?.face) return;
    const normal = hit.face.normal.clone().transformDirection(hit.object.matrixWorld);
    this.callbacks.onPlacementPick?.({
      kind: "surface",
      point: [hit.point.x, hit.point.y, hit.point.z],
      normal: [normal.x, normal.y, normal.z],
    });
  }


  // ─── Elegir triángulos sueltos (material por caras) ──────────────────────

  private facePicking = false;
  private faceOverlay: THREE.Mesh | null = null;
  private pickedFaces: Uint32Array = new Uint32Array(0);

  /** Activa elegir triángulos con el clic izquierdo (y con recuadro al arrastrar) */
  setFacePicking(on: boolean): void {
    if (this.facePicking === on) return;
    this.facePicking = on;
    if (on) this.setHoveredNodes([]);
    else this.endNodeDrag();
  }

  /** Resalta estos triángulos (índices de `MeshData.indices` / 3) */
  setFaceSelection(faces: ArrayLike<number>): void {
    this.pickedFaces = Uint32Array.from(faces);
    this.updateFaceOverlay();
    this.requestRender();
  }

  private updateFaceOverlay(): void {
    if (this.faceOverlay) {
      this.meshGroup.remove(this.faceOverlay);
      this.faceOverlay.geometry.dispose();
      (this.faceOverlay.material as THREE.Material).dispose();
      this.faceOverlay = null;
    }
    const data = this.meshData;
    const mesh = this.currentMesh;
    if (!data || !mesh || this.pickedFaces.length === 0) return;
    const index = new Uint32Array(this.pickedFaces.length * 3);
    let at = 0;
    for (const face of this.pickedFaces) {
      if (face * 3 + 2 >= data.indices.length) continue;
      index.set(data.indices.subarray(face * 3, face * 3 + 3), at);
      at += 3;
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", mesh.geometry.getAttribute("position"));
    geometry.setIndex(new THREE.BufferAttribute(index.subarray(0, at), 1));
    const material = new THREE.MeshBasicMaterial({
      color: 0xff79c6,
      transparent: true,
      opacity: 0.55,
      depthWrite: false,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: -2,
      polygonOffsetUnits: -2,
    });
    this.faceOverlay = new THREE.Mesh(geometry, material);
    this.faceOverlay.renderOrder = 2;
    this.meshGroup.add(this.faceOverlay);
  }

  /** Triángulo de `MeshData` que corresponde al `faceIndex` de un rayo (los nodos ocultos no están en la geometría) */
  private dataFace(faceIndex: number): number | null {
    const data = this.meshData;
    if (!data) return null;
    if (this.hiddenNodes.size === 0 || !data.groups || !data.groupNodes) return faceIndex;
    let seen = 0;
    for (let g = 0; g * 3 + 2 < data.groups.length; g++) {
      const triangles = data.groups[g * 3 + 1] / 3;
      if (this.hiddenNodes.has(data.groupNodes[g])) continue;
      if (faceIndex < seen + triangles) return data.groups[g * 3] / 3 + (faceIndex - seen);
      seen += triangles;
    }
    return null;
  }

  /** Triángulo bajo el puntero */
  private faceUnder(e: PointerEvent): number | null {
    const mesh = this.currentMesh;
    if (!mesh?.visible) return null;
    this.raycaster.setFromCamera(this.getMousePosition(e), this.camera);
    const hit = pickMesh(this.raycaster, mesh);
    return hit?.faceIndex != null ? this.dataFace(hit.faceIndex) : null;
  }

  /** Triángulos de frente cuyo centro cae dentro del recuadro (coordenadas del lienzo) */
  private facesInRect(a: [number, number], b: [number, number]): number[] {
    const data = this.meshData;
    const mesh = this.currentMesh;
    if (!data || !mesh) return [];
    const rect = this.canvas.getBoundingClientRect();
    const [x0, x1] = [Math.min(a[0], b[0]), Math.max(a[0], b[0])];
    const [y0, y1] = [Math.min(a[1], b[1]), Math.max(a[1], b[1])];
    const { positions, indices } = data;
    const eye = this.camera.position;
    const p = [new THREE.Vector3(), new THREE.Vector3(), new THREE.Vector3()];
    const c = new THREE.Vector3();
    const n = new THREE.Vector3();
    const e1 = new THREE.Vector3();
    const e2 = new THREE.Vector3();
    const found: number[] = [];
    const scan = (from: number, to: number) => {
      for (let t = from; t < to; t++) {
        for (let k = 0; k < 3; k++) {
          const i = indices[t * 3 + k] * 3;
          p[k].set(positions[i], positions[i + 1], positions[i + 2]).applyMatrix4(mesh.matrixWorld);
        }
        c.copy(p[0]).add(p[1]).add(p[2]).divideScalar(3);
        n.crossVectors(e1.subVectors(p[1], p[0]), e2.subVectors(p[2], p[0]));
        if (n.dot(e1.subVectors(c, eye)) > 0) continue;
        c.project(this.camera);
        if (c.z < -1 || c.z > 1) continue;
        const x = ((c.x + 1) / 2) * rect.width;
        const y = ((1 - c.y) / 2) * rect.height;
        if (x >= x0 && x <= x1 && y >= y0 && y <= y1) found.push(t);
      }
    };
    if (data.groups && data.groupNodes && this.hiddenNodes.size > 0) {
      for (let g = 0; g * 3 + 2 < data.groups.length; g++) {
        if (this.hiddenNodes.has(data.groupNodes[g])) continue;
        scan(data.groups[g * 3] / 3, (data.groups[g * 3] + data.groups[g * 3 + 1]) / 3);
      }
    } else scan(0, indices.length / 3);
    return found;
  }

  // ─── Elegir partes del archivo con clic y recuadro ─────────────────────────

  private nodePicking = false;
  private nodeDrag: { start: [number, number]; current: [number, number]; moved: boolean } | null = null;
  private selectionBox: HTMLDivElement | null = null;

  /** Activa elegir partes del archivo con el clic izquierdo (y con recuadro al arrastrar) */
  setNodePicking(on: boolean): void {
    this.nodePicking = on;
    if (!on) {
      this.endNodeDrag();
      this.setHoveredNodes([]);
    }
  }

  private endNodeDrag(): void {
    this.nodeDrag = null;
    if (this.selectionBox) this.selectionBox.style.display = "none";
  }

  private onNodeMove(e: PointerEvent): void {
    const drag = this.nodeDrag;
    if (!drag) {
      this.hoverNodeUnder(e);
      return;
    }
    drag.current = this.canvasPoint(e);
    if (!drag.moved && Math.hypot(drag.current[0] - drag.start[0], drag.current[1] - drag.start[1]) > 4) drag.moved = true;
    if (!drag.moved) return;
    if (!this.selectionBox) {
      const box = document.createElement("div");
      box.style.cssText = "position:absolute;pointer-events:none;border:1px solid var(--accent, #bd93f9);background:rgba(189,147,249,0.15);z-index:5";
      this.canvas.parentElement?.appendChild(box);
      this.selectionBox = box;
    }
    const [x0, y0] = [Math.min(drag.start[0], drag.current[0]), Math.min(drag.start[1], drag.current[1])];
    const [x1, y1] = [Math.max(drag.start[0], drag.current[0]), Math.max(drag.start[1], drag.current[1])];
    const style = this.selectionBox.style;
    style.display = "block";
    style.left = `${this.canvas.offsetLeft + x0}px`;
    style.top = `${this.canvas.offsetTop + y0}px`;
    style.width = `${x1 - x0}px`;
    style.height = `${y1 - y0}px`;
  }

  /** Destaca la parte bajo el puntero (a lo más cada 70 ms: el rayo cuesta en mallas grandes) */
  private hoverNodeUnder(e: PointerEvent): void {
    if (!this.nodePicking || !this.callbacks.onNodesPicked || this.activeTool !== "select") return;
    if (e.target !== this.canvas || e.buttons !== 0) {
      if (e.target !== this.canvas) this.setHoveredNodes([]);
      return;
    }
    const now = performance.now();
    if (now - this.hoverTime < 70) return;
    this.hoverTime = now;
    const mesh = this.currentMesh;
    if (!mesh?.visible || !this.meshData?.groupNodes) return;
    this.raycaster.setFromCamera(this.getMousePosition(e), this.camera);
    const hit = pickMesh(this.raycaster, mesh);
    const node = hit?.faceIndex != null ? this.nodeOfFace(hit.faceIndex) : null;
    this.setHoveredNodes(node === null ? [] : [node]);
  }

  private onNodeUp(e: PointerEvent): void {
    const drag = this.nodeDrag;
    if (!drag) return;
    this.endNodeDrag();
    if (e.button !== 0) return;
    const mode = e.ctrlKey || e.metaKey ? "remove" : e.shiftKey ? "add" : "set";
    if (this.facePicking) {
      if (!drag.moved) {
        const face = this.faceUnder(e);
        this.callbacks.onFacesPicked?.(face === null ? [] : [face], face === null ? "set" : e.shiftKey ? "toggle" : mode);
      } else {
        this.callbacks.onFacesPicked?.(this.facesInRect(drag.start, drag.current), mode);
      }
      return;
    }
    if (!drag.moved) {
      // Clic: la parte bajo el puntero (nada = quitar la selección)
      const mesh = this.currentMesh;
      if (!mesh?.visible || !this.meshData?.groupNodes) return;
      this.raycaster.setFromCamera(this.getMousePosition(e), this.camera);
      const hit = pickMesh(this.raycaster, mesh);
      const node = hit?.faceIndex != null ? this.nodeOfFace(hit.faceIndex) : null;
      this.callbacks.onNodesPicked?.(node === null ? [] : [node], node === null ? "set" : e.shiftKey ? "toggle" : e.ctrlKey || e.metaKey ? "remove" : "set");
      return;
    }
    this.callbacks.onNodesPicked?.(this.nodesInRect(drag.start, drag.current), mode);
  }

  /** Partes con algún vértice dentro del recuadro (coordenadas del lienzo) */
  private nodesInRect(a: [number, number], b: [number, number]): number[] {
    const data = this.meshData;
    const mesh = this.currentMesh;
    if (!data?.groups || !data.groupNodes || !mesh) return [];
    const rect = this.canvas.getBoundingClientRect();
    const [x0, x1] = [Math.min(a[0], b[0]), Math.max(a[0], b[0])];
    const [y0, y1] = [Math.min(a[1], b[1]), Math.max(a[1], b[1])];
    const positions = data.positions;
    const v = new THREE.Vector3();
    const found = new Set<number>();
    for (let g = 0; g * 3 + 2 < data.groups.length; g++) {
      const node = data.groupNodes[g];
      if (node === 0xffffffff || found.has(node) || this.hiddenNodes.has(node)) continue;
      const end = data.groups[g * 3] + data.groups[g * 3 + 1];
      for (let i = data.groups[g * 3]; i < end; i++) {
        const k = data.indices[i] * 3;
        v.set(positions[k], positions[k + 1], positions[k + 2]).applyMatrix4(mesh.matrixWorld).project(this.camera);
        if (v.z < -1 || v.z > 1) continue;
        const x = ((v.x + 1) / 2) * rect.width;
        const y = ((1 - v.y) / 2) * rect.height;
        if (x >= x0 && x <= x1 && y >= y0 && y <= y1) {
          found.add(node);
          break;
        }
      }
    }
    return [...found];
  }

  /** Doble clic sobre la malla (no sobre una articulación): elige el nodo del archivo */
  private onCanvasDoubleClick(event: MouseEvent): void {
    if (event.button !== 0 || this.modal || this.placementMode) return;
    // Doble clic en el vacío: la vista vuelve a la de al abrir un archivo
    this.mouse = this.getMousePosition(event);
    this.raycaster.setFromCamera(this.mouse, this.camera);
    const solids = [...this.scene.children].filter((o) => o.visible && (o as THREE.Mesh).isMesh);
    for (const m of [this.currentMesh, this.weightsMesh]) if (m?.visible) ensureBvh(m);
    if (!this.raycaster.intersectObjects(solids, true)[0]) {
      this.homeView();
      return;
    }
    const mesh = this.currentMesh;
    if (!this.callbacks.onNodePicked || !mesh?.visible || !this.meshData?.groupNodes || this.placementMode) return;
    this.mouse = this.getMousePosition(event);
    this.raycaster.setFromCamera(this.mouse, this.camera);
    if (this.boneSpheres.some((s) => s.visible) && this.raycaster.intersectObjects(this.boneSpheres.filter((s) => s.visible))[0]) return;
    const hit = pickMesh(this.raycaster, mesh);
    if (hit?.faceIndex === undefined || hit.faceIndex === null) return;
    const node = this.nodeOfFace(hit.faceIndex);
    if (node !== null) this.callbacks.onNodePicked(node);
  }

  /** Nodo del archivo del triángulo `face` de la malla (o `null`) */
  private nodeOfFace(face: number): number | null {
    const groups = this.meshData?.groups;
    const nodes = this.meshData?.groupNodes;
    if (!groups || !nodes) return null;
    const index = face * 3;
    for (let g = 0; g * 3 + 2 < groups.length; g++) {
      if (index >= groups[g * 3] && index < groups[g * 3] + groups[g * 3 + 1]) return nodes[g] === 0xffffffff ? null : nodes[g];
    }
    return null;
  }

  // ─── Nodos del archivo (Outliner) ─────────────────────────────────────────

  /** Nodos ocultos: sus triángulos no se dibujan */
  private hiddenNodes = new Set<number>();
  /** Nodos resaltados (el elegido en el Outliner y lo que cuelga de él) */
  private highlightedNodes = new Set<number>();
  private nodeHighlight: THREE.Mesh | null = null;
  private nodeHover: THREE.Mesh | null = null;
  private hoveredNodes = new Set<number>();
  private hoverTime = 0;

  setHiddenNodes(nodes: number[]): void {
    const next = new Set(nodes);
    if (next.size === this.hiddenNodes.size && [...next].every((n) => this.hiddenNodes.has(n))) return;
    this.hiddenNodes = next;
    this.refreshMeshMaterial();
    this.applyHiddenToOverlays();
  }

  /** Índices de la malla sin los triángulos de los nodos ocultos */
  private visibleIndex(): Uint32Array {
    const data = this.meshData!;
    if (this.hiddenNodes.size === 0 || !data.groups || !data.groupNodes) return data.indices;
    const keep: Uint32Array[] = [];
    let total = 0;
    for (let g = 0; g * 3 + 2 < data.groups.length; g++) {
      if (this.hiddenNodes.has(data.groupNodes[g])) continue;
      const part = data.indices.subarray(data.groups[g * 3], data.groups[g * 3] + data.groups[g * 3 + 1]);
      keep.push(part);
      total += part.length;
    }
    const out = new Uint32Array(total);
    let at = 0;
    for (const part of keep) {
      out.set(part, at);
      at += part.length;
    }
    return out;
  }

  /** El alambre y la vista de pesos tampoco dibujan los nodos ocultos */
  private applyHiddenToOverlays(): void {
    const mesh = this.currentMesh;
    if (!mesh || !this.meshData) return;
    const wire = this.currentWireframe;
    if (wire) {
      if (wire.geometry !== mesh.geometry) wire.geometry.dispose();
      if (this.hiddenNodes.size === 0) wire.geometry = mesh.geometry;
      else {
        const geometry = new THREE.BufferGeometry();
        geometry.setAttribute("position", mesh.geometry.getAttribute("position"));
        geometry.setAttribute("normal", mesh.geometry.getAttribute("normal"));
        geometry.setIndex(new THREE.BufferAttribute(this.visibleIndex(), 1));
        wire.geometry = geometry;
      }
    }
    this.weightsMesh?.geometry.setIndex(new THREE.BufferAttribute(this.visibleIndex(), 1));
    disposeBvh(this.weightsMesh); // el índice cambió: se reconstruye al próximo picking
  }

  setHighlightedNodes(nodes: number[]): void {
    this.highlightedNodes = new Set(nodes);
    this.updateNodeHighlight();
  }

  /** Capas translúcidas sobre los triángulos de los nodos elegidos y del que está bajo el puntero */
  private updateNodeHighlight(): void {
    for (const key of ["nodeHighlight", "nodeHover"] as const) {
      const old = this[key];
      if (!old) continue;
      this.meshGroup.remove(old);
      old.geometry.dispose();
      (old.material as THREE.Material).dispose();
      this[key] = null;
    }
    this.nodeHighlight = this.nodeOverlay(this.highlightedNodes, 0.35);
    // Lo que ya está elegido no se vuelve a pintar al pasar el puntero
    this.nodeHover = this.nodeOverlay(new Set([...this.hoveredNodes].filter((n) => !this.highlightedNodes.has(n))), 0.2);
  }

  private nodeOverlay(nodes: Set<number>, opacity: number): THREE.Mesh | null {
    const data = this.meshData;
    const mesh = this.currentMesh;
    if (!data?.groups || !data.groupNodes || !mesh || nodes.size === 0) return null;
    const ranges: [number, number][] = [];
    let total = 0;
    for (let g = 0; g * 3 + 2 < data.groups.length; g++) {
      if (!nodes.has(data.groupNodes[g]) || this.hiddenNodes.has(data.groupNodes[g])) continue;
      ranges.push([data.groups[g * 3], data.groups[g * 3 + 1]]);
      total += data.groups[g * 3 + 1];
    }
    if (total === 0) return null;
    const index = new Uint32Array(total);
    let at = 0;
    for (const [start, count] of ranges) {
      index.set(data.indices.subarray(start, start + count), at);
      at += count;
    }
    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", mesh.geometry.getAttribute("position"));
    geometry.setIndex(new THREE.BufferAttribute(index, 1));
    const material = new THREE.MeshBasicMaterial({
      color: themeHex("accent"),
      transparent: true,
      opacity,
      depthWrite: false,
      side: THREE.DoubleSide,
      polygonOffset: true,
      polygonOffsetFactor: -1,
      polygonOffsetUnits: -1,
    });
    const overlay = new THREE.Mesh(geometry, material);
    overlay.renderOrder = 1;
    this.meshGroup.add(overlay);
    return overlay;
  }

  /** Partes bajo el puntero (en el Outliner o en el visor): se destacan antes de elegirlas */
  setHoveredNodes(nodes: number[]): void {
    if (nodes.length === this.hoveredNodes.size && nodes.every((n) => this.hoveredNodes.has(n))) return;
    this.hoveredNodes = new Set(nodes);
    this.updateNodeHighlight();
    this.requestRender();
  }

  /** Resalta el plano candidato bajo el cursor */
  private onCanvasMouseMove(event: MouseEvent): void {
    if (this.placementMode !== "floor" || this.placementPlanes.length === 0) return;
    this.mouse = this.getMousePosition(event);
    this.raycaster.setFromCamera(this.mouse, this.camera);
    const hit = event.shiftKey ? undefined : this.raycaster.intersectObjects(this.placementPlanes)[0];
    const index = hit ? this.placementPlanes.indexOf(hit.object as THREE.Mesh) : -1;
    if (index === this.hoveredPlane) return;
    this.placementPlanes.forEach((plane, i) => {
      (plane.material as THREE.MeshBasicMaterial).opacity = this.planeOpacity(plane.userData.stable, i === index);
    });
    this.hoveredPlane = index;
  }

  /**
   * Creates a wireframe geometry for quad meshes.
   * Unlike the standard WireframeGeometry (which shows triangle edges),
   * this draws only the 4 edges of each quad.
   */
  private createQuadWireframeGeometry(positions: Float32Array, quadIndices: Uint32Array): THREE.BufferGeometry {
    // Each quad has 4 vertices (v0, v1, v2, v3) and we draw 4 edges:
    // v0-v1, v1-v2, v2-v3, v3-v0
    // Each edge needs 2 vertices * 3 components = 6 floats
    // Each quad needs 4 edges = 24 floats
    const numQuads = quadIndices.length / 4;
    const linePositions = new Float32Array(numQuads * 4 * 2 * 3);

    let lineIdx = 0;
    for (let q = 0; q < numQuads; q++) {
      const baseIdx = q * 4;
      const v0 = quadIndices[baseIdx];
      const v1 = quadIndices[baseIdx + 1];
      const v2 = quadIndices[baseIdx + 2];
      const v3 = quadIndices[baseIdx + 3];

      // Get vertex positions
      const p0x = positions[v0 * 3], p0y = positions[v0 * 3 + 1], p0z = positions[v0 * 3 + 2];
      const p1x = positions[v1 * 3], p1y = positions[v1 * 3 + 1], p1z = positions[v1 * 3 + 2];
      const p2x = positions[v2 * 3], p2y = positions[v2 * 3 + 1], p2z = positions[v2 * 3 + 2];
      const p3x = positions[v3 * 3], p3y = positions[v3 * 3 + 1], p3z = positions[v3 * 3 + 2];

      // Edge v0 -> v1
      linePositions[lineIdx++] = p0x; linePositions[lineIdx++] = p0y; linePositions[lineIdx++] = p0z;
      linePositions[lineIdx++] = p1x; linePositions[lineIdx++] = p1y; linePositions[lineIdx++] = p1z;

      // Edge v1 -> v2
      linePositions[lineIdx++] = p1x; linePositions[lineIdx++] = p1y; linePositions[lineIdx++] = p1z;
      linePositions[lineIdx++] = p2x; linePositions[lineIdx++] = p2y; linePositions[lineIdx++] = p2z;

      // Edge v2 -> v3
      linePositions[lineIdx++] = p2x; linePositions[lineIdx++] = p2y; linePositions[lineIdx++] = p2z;
      linePositions[lineIdx++] = p3x; linePositions[lineIdx++] = p3y; linePositions[lineIdx++] = p3z;

      // Edge v3 -> v0
      linePositions[lineIdx++] = p3x; linePositions[lineIdx++] = p3y; linePositions[lineIdx++] = p3z;
      linePositions[lineIdx++] = p0x; linePositions[lineIdx++] = p0y; linePositions[lineIdx++] = p0z;
    }

    const geometry = new THREE.BufferGeometry();
    geometry.setAttribute("position", new THREE.BufferAttribute(linePositions, 3));
    return geometry;
  }
}
