import { t, tn, tx, locale } from "./lib/i18n";
import { animationLod, defaultExportFormat, forgetRecent, gpuAcceleration, meshBuild, peekBeforeImport, previewFirst, recentFiles, rememberRecent, setGpuAcceleration, showFps } from "./lib/settings";
import { followUiScale } from "./lib/uiScale";
import { tBackend } from "./lib/i18nBackend";
import { Component, batch, createEffect, createMemo, createSignal, on, onMount, onCleanup, Show, untrack, type JSX, createResource } from "solid-js";
import { invoke as tauriInvoke, Channel, type InvokeArgs, type InvokeOptions } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { startMcpLive } from "./lib/mcpLive";
import { IS_ANDROID } from "./lib/platform";
import { LiveAiBadge } from "./components/layout/LiveAiBadge";
import { registerCollabView } from "./lib/collabViews";
import { setPresenceLabel } from "./lib/collabPresence";
import { commentsForProject, loadComments } from "./lib/collabComments";
import { CollabBadge } from "./components/layout/CollabBadge";
import { CollabPanel } from "./components/layout/CollabPanel";
import { approvalWanted, collabPanelOpen, onCollabNotice, onCollabRoom, peers, setBeforeJoin, setCollabPanelOpen, status } from "./lib/collab";
import { canEdit, installCollabRoles } from "./lib/collabRoles";
import { installCollabLocks, lockedByOther, setActiveDesignTab, setEditing } from "./lib/collabLocks";
import { setMyWhere } from "./lib/collabWhere";
import { installCollabSync } from "./lib/collabSync";
import { installCollabDesign } from "./lib/collabDesign";
import { installCollabHandoff } from "./lib/collabHandoff";
import { adoptFromRegistry, afterSharedOpen, captureIfInRoom, collabProjectUi, installCollabMerge, loadCollabProject, registerPath, rememberMine } from "./lib/collabMerge";
import { CollabOverlay } from "./components/layout/CollabOverlay";
import { AiChatPanel, chatForProject, chatRevision, restoreChat } from "./components/layout/AiChatPanel";
import { finishSurvey, planForProject, planRevision, restorePlan, survey } from "./lib/aiAssistant";
import { TuneWizard, type ChatPicture } from "./components/layout/TuneWizard";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open, save, releaseButtonFocus, setFileNotifier, setExportChooser, onAndroidExport, saveCopyToPhone, shareFromApp, appProjectPath, takeOpenedFiles } from "./lib/files";
import { AppProjectsDialog } from "./components/layout/AppProjectsDialog";
import { Header, StatusBar, Viewport, ViewportHeader, Toolbar, ProgressOverlay, Timeline, type TimelineRow } from "./components/layout";
import type { OnionSettings, TimelineMode, TimelineTool } from "./components/layout/Timeline";
import type { CurveChannelRow } from "./components/layout/CurveEditor";
import { parseCurveKeyId } from "./components/layout/CurveEditor";
import {
  GROUP_CHANNELS,
  allRefs,
  closeCycle,
  deleteKeyRefs,
  dopeToRefs,
  eulerFilter,
  keyRefId,
  noiseKeys,
  parseKeyRef,
  reduceSelectedKeys,
  retime,
  scaleKeys,
  setEase,
  setHandleMode,
  setInterpolation,
  smoothKeys,
  withMarker,
  withoutMarker,
  type ChannelGroup,
} from "./lib/curves";
import { bakeMixer, emptyMixer, loadMixer, mixKeys, mixerRange, type AnimationLayer, type Mixer } from "./lib/layers";
import { WelcomeScreen } from "./components/layout/WelcomeScreen";
import { ContextPanel } from "./components/layout/ContextPanel";
import * as Icons from "./components/icons";
import { CameraPad } from "./components/layout/CameraPad";
import {
  type SkeletonPreset,
  type AutorigConfig,
  type ViewSettings,
  type RetopologyConfig,
  type QuadQuality,
  type RetopologyObject,
} from "./components/panels";
import {
  Viewer3D,
  MeshData,
  MeshTextures,
  PaintSettings,
  PaintStroke,
  type MaskPaintSettings,
  type MaskStroke,
  SceneMaterial,
  LightSettings,
  defaultLights,
  SkeletonData,
  WeightsData,
  type GridUnits,
  type PlacementMode,
  type PlacementPick,
  type TransformSpace,
} from "./lib/Viewer3D";
import * as THREE from "three";
import { gpuStatus, usingGpuRenderer } from "./lib/gpuRenderer";
import { perfReport } from "./lib/perfLog";
import {
  dropMatrix,
  floorMatrix,
  frontMatrix,
  mirrorMatrix,
  originMatrix,
  rotationMatrix,
  scaleMatrix,
  translationMatrix,
  zoneNormal,
  boundsAfter,
  type FloorCandidate,
  type OriginMode,
  type PivotChoice,
  pivotPosition,
  type PlacementInfo,
} from "./lib/placement";
import type { SceneStructure, MaterialInfo } from "./components/steps/StructureStep";
import type { MaterialActions, MaterialPatch, NodePrimitive } from "./components/panels/MaterialPanel";
import { WORKSPACES, createPipelineStore, legacyStep, workspaceOf, type PipelineStepId, type WorkspaceId } from "./lib/pipeline";
import { MaterialEditorPanel, type MaterialEditorTab } from "./components/layout/MaterialEditorPanel";

/** Alt+número de cada espacio (fijo: agregar uno nuevo no cambia los demás) */
const WORKSPACE_KEYS: Record<WorkspaceId, string> = { prepare: "1", rig: "2", print: "3", scan: "4", design: "5", materials: "6", render: "7" };
import { VIEW_AXES, fromView, toView, viewSize, type Axis } from "./lib/axes";
import { buildSceneTree, type QuadObjectRow, type CadOutline, type CadOutlineItem, type ObjectRow, type SceneNode } from "./lib/scene-tree";
import { addDrawing, drawingSheets, drawingTree, parseElementNode, removeDrawing, removeElement, toggleElement, updateDrawing } from "./lib/drawingDoc";
import { dropOrphanTabObjects, isCadObject, isGeometryStep, isPartObject, materialized, nextObjectId, partKey, savedTrail, studioOf, syncCadObjects, type CadObject, type SceneObject } from "./lib/objects";
import { TOOLSETS, toolContext, type ToolId } from "./lib/tools";
import { createHistoryStore, type SavedHistory } from "./lib/history";
import { bindingOf, createShortcutManager, formatBinding, type ShortcutDef } from "./lib/shortcuts";
import { decodeMesh, decodeWeights } from "./lib/buffers";
import { LOD_FROM_FACES, fetchAnimationLod } from "./lib/lod";
import { createPersisted, startDrag } from "./lib/ui-state";
import { createChunked } from "./lib/chunked";
import { packHistory } from "./lib/historyPack";
import { PlaybackBar, type PlaybackSegment } from "./components/layout/PlaybackBar";
import { TextureEditor, TEXTURE_SLOTS, type TextureExportKind, type TextureSelection, type TextureSlot } from "./components/layout/TextureEditor";
import { applyTheme, followSystemTheme, type ThemeSetting } from "./lib/theme";
import { toggleFullscreen, windowFullscreen, windowMaximized } from "./lib/windowState";
import type { MenuEntry } from "./components/ui/ContextMenu";
import {
  SettingsDialog,
  UNIT_METERS,
  type AutosaveSettings,
  type GridSettings,
  type LengthUnit,
} from "./components/layout/SettingsDialog";
import { RetargetDialog, type RetargetRequest } from "./components/layout/RetargetDialog";
import { CaptureDialog } from "./components/layout/CaptureDialog";
import { LivePuppet } from "./components/layout/LivePuppet";
import type { CaptureMotion } from "./lib/capture";
import { ragdollClip } from "./lib/ragdoll";
import type { NodeTransform } from "./components/panels/ObjectTab";

/** Edición de un nodo del archivo desde el Outliner (el backend guarda lo anterior para deshacer) */
type SceneEdit =
  | { op: "remove"; node: number; name: string }
  | { op: "transform"; node: number; name: string; before: NodeTransform; after: NodeTransform };
import { bvhMotion, parseBvh } from "./lib/bvh";
import { autoMap, retargetClip, type RetargetMap, type SourceMotion } from "./lib/retarget";
import { ConfirmDialog, type ConfirmChoice, type ConfirmRequest } from "./components/layout/ConfirmDialog";
import { UpdateDialog } from "./components/layout/UpdateDialog";
import { checkForUpdate, setBeforeRestart, updateSettings, updateState } from "./lib/updater";
import { cameraFileSuffix, renderCameraById } from "./lib/renderCameras";
import { renderLightById } from "./lib/renderLights";
import { composeSheet, type RenderStillOptions, type SheetCell, type StillImage } from "./lib/renderStill";
import { formatEta, renderRay, renderRayAnimation, type RayProgress } from "./lib/rayRender";
import { cameraZoom, defaultRenderSettings, renderLayout, renderPixels, type RenderSettings } from "./components/steps/RenderStep";
import { RenderEditor } from "./components/layout/RenderEditor";
import { FabricarEditor } from "./components/layout/FabricarEditor";
import { AssemblyEditor } from "./components/layout/AssemblyEditor";
import type { FabTab } from "./components/panels/Print3DPanel";
import type { Print3DStepProps } from "./components/steps";
import { isResinId, loadSlicerInfo, syncedPrep } from "./lib/machines";
import { activeCalTarget, resolveSlicerTarget } from "./lib/slicerTarget";
import { defaultResinPrep } from "./lib/resinPreview";
import { defaultSlicer } from "./components/panels/SlicerSection";

interface ProjectSaved {
  written: boolean;
  bytes: number;
}

/** Lo que `peek_model` lee de un archivo sin importarlo */
interface ModelPeek {
  name: string;
  format: string;
  bytes: number;
  vertices: number | null;
  faces: number | null;
  meshes: number | null;
  materials: number | null;
  textures: number | null;
  animations: number | null;
  rigged: boolean | null;
  note: string | null;
}

interface ProjectOpened {
  ui: string;
  source_name: string | null;
  saved_at: number;
}

interface RecoveryInfo {
  path: string;
  saved_at: number;
  source_name: string | null;
}
import {
  clipsForExport,
  keyFrames,
  createClip,
  deleteKeys,
  duplicateClip,
  clonePose,
  emptyPose,
  insertKeys,
  insertScalarKey,
  samplePose,
  sampleScalar,
  setTracksMuted,
  type ScalarChannel,
  keyId,
  moveKeys,
  parseKeyId,
  setKeysInterpolation,
  type AnimationClip,
  type KeyInterpolation,
  type Pose,
  type Quat,
  type TrackRef,
} from "./lib/animation";
import {
  applyRotationLocks,
  constrainer,
  bodyAxes,
  controlWorld,
  runPoseStack,
  chainBlend,
  tidyClips,
  type IkChain,
  type IkSolver,
  boneColor as rigBoneColor,
  boneProps,
  createRigContext,
  emptyRigSettings,
  eulerDegrees,
  fromJointSpace,
  toJointSpace,
  axisAngle,
  evaluatePose,
  fromEulerDegrees,
  isBoneHidden,
  loadRigSettings,
  newRigId,
  reflectVector,
  rollToward,
  vec,
  withAutoGroups,
  withBoneProps,
  type BoneProps,
  type RigControl,
  type RigSettings,
} from "./lib/rig";
import { RigPanel, type RollMode } from "./components/panels/RigPanel";
import { PosePanel, type PoseSource, type SelectCommand } from "./components/panels/PosePanel";
import { LibraryPanel } from "./components/panels/LibraryPanel";
import { IkPanel } from "./components/panels/IkPanel";
import { ConstraintPanel } from "./components/panels/ConstraintPanel";
import { SkeletonEditPanel } from "./components/panels/SkeletonEditPanel";
import {
  addChildBone,
  copySide,
  moveJoints,
  removeBone,
  rotateLimb,
  sideOf,
  skeletonFromJson,
  skeletonToJson,
  stretchBone,
  type EditBone,
  type JointEditContext,
} from "./lib/skeletonEdit";
import { SPRING_PRESETS } from "./lib/secondary";
import {
  CONSTRAINT_PREFIX,
  CONSTRAINT_TYPES,
  constraintInfluence,
  driverValue,
  isConstraintId,
  type ConstraintType,
  type RigConstraint,
} from "./lib/constraints";
import { RigEditor, type RigEditorTab } from "./components/layout/RigEditor";
import { bakeClipsAsync, observedLimitsAsync } from "./lib/animWorkerClient";
import { JointPanel, type ChainView, type LimitsAuto, type RelationEdge, type RelationNode, type TrajectorySample } from "./components/panels/JointPanel";
import {
  anatomicalLimits,
  boundaryRadius,
  compose,
  decompose,
  defaultLimits,
  hingeAngle,
  hingeRotation,
  limitExcess,
  meshLimits,
  mirrorLimits,
  rangePath,
  scaleLimits,
  type DiskPoint,
  type JointLimits,
} from "./lib/jointLimits";
import { autoRig } from "./lib/autoRig";
import { Fk } from "./lib/ik";
import {
  animatableJoints,
  blendPose,
  breakdownPose,
  copyPose,
  loadPoseLibrary,
  mirrorEntries,
  mirrorPose,
  namesToPose,
  poseToNames,
  pushRelax,
  readPoseClipboard,
  resetPose,
  type StoredPose,
} from "./lib/poseTools";
import {
  analyzeBody,
  availableAnimations,
  availablePoses,
  generateAnimation,
  generatePose,
  type PresetAnimationId,
  type SkeletonBone,
} from "./lib/presetAnimations";
import type { SkeletonTransform } from "./components/panels/SkeletonTransformPanel";
import type { MeshDiagnostics, RepairResult, RepairAnalysisConfig, RepairOptions } from "./components/panels/RepairPanel";
import type {
  MeshAnalysis,
  SubdivideResult,
  ScaleParams,
  SubdivideConfig,
  PrintPresets,
  PrinterProfile,
  MaterialProfile,
  Readiness,
  OrientationOption,
  JointSettings,
  JointsReport,
  MaterialEstimate,
  PlateSettings,
  PlateResult,
  PlatePreview,
  PrepareReport,
  FabInfo,
  PrepSettings,
} from "./components/panels/Print3DPanel";
import { defaultPrep, jointShapeConfig } from "./components/panels/PrintPrepPanel";
import { prepPlateInput, prepPrinter } from "./components/panels/Print3DPanel";
import type { ArticulatePanelProps } from "./components/panels/ArticulatePanel";
import type { BricksPanelProps } from "./components/panels/BricksPanel";
import { bricksProject, bricksView, pickBrick, restoreBricks } from "./lib/bricks";
import { decodeRigMesh, gizmoPlacement, poseMatrices, turnFromGizmo, type RigView } from "./lib/articulatedPose";
import { hingeTurnDeg, poseTurns, proposeJoints } from "./lib/articulatedProposals";
import { applyJoints, bandOverlay, DEFAULT_MECHANISM, maxMechanismMm, measureBend, previewBand, straightenBand, suggestBand, type BandItem, type BandView, type V3 as BandV3 } from "./lib/articulated";
import { planeQuad, uiBounds } from "./lib/printCuts.ts";
import { defaultSkinImage, type SkinEstimate, type SkinImageSettings, type SkinPattern, type SkinZone } from "./components/panels/SkinPanel";
import { DESIGN_FORMATS, IMAGE_FORMATS, SKELETON_FORMATS, defaultExportOptions, formatBytes, type ExportOptions } from "./components/steps/ExportStep";
import { defaultUvConfig, type UvConfig, type UvInfo, type UvPreview } from "./components/steps/UvStep";
import type { SkeletonFitInfo } from "./components/steps/SkeletonStep";
import { REMESH_MODES, type RemeshMode, type RemeshStats } from "./components/steps/RemeshStep";
import { DEFAULT_SIMPLIFY, simplifyParams, type SimplifyConfig } from "./components/panels/SimplifyPanel";
import { DEFAULT_SMOOTH, smoothParams, type SmoothConfig } from "./components/panels/SmoothPanel";
import { DEFAULT_ISOTROPIC, formatMm, isotropicEdge, isotropicParams, type IsotropicConfig, type RemeshInfo } from "./components/panels/IsotropicPanel";
import { DEFAULT_QUADS, quadsParams, type QuadsConfig } from "./components/panels/QuadsPanel";
import { DEFAULT_VOXEL, isHeavyGrid, voxelParams, voxelSize, type VoxelConfig, type VoxelGridInfo } from "./components/panels/VoxelPanel";
import type { PreviewView } from "./components/layout/ViewportHeader";
import { ScanEditor, type ScanEditorTab, type ScanMeshSettings } from "./components/layout/ScanEditor";
import { CadView } from "./components/layout/CadView";
import { DesignTabs, changeDesignTabs } from "./components/layout/DesignTabs";
import { instanceStudio, neighborTab, splitTabFeature } from "./lib/designTabs";
import { DesignStep, FeatureTree } from "./components/steps/DesignStep";
import { createCadStore, insertScanPiece, INLINE_BASE, partColor, partHidden, PLANE_LABELS, type Fabrication, type PartId } from "./lib/cad";
import { createCadUi } from "./lib/cadUi";
import { createDesignActions } from "./lib/designActions";
import { LibraryPanel as MakerLibraryPanel } from "./components/design/LibraryPanel";
import { designOperations } from "./components/design/DesignToolbar";
import { designHints } from "./lib/designHints";
import { createScanCloud } from "./lib/scanCloud";
import type { BodyPlan, BodyShape } from "./lib/bodyPlan";
import { BodyBuilder } from "./components/layout/BodyBuilder";
import { recordTemplateUse } from "./lib/templateUsage";
import { TemplateGallery } from "./components/layout/TemplateGallery";
import type { TemplateShape } from "./lib/skeletonThumb";
import { toSceneMatrix, type Mat4 } from "./lib/scanAlign";
import { writeBytes } from "./lib/writeBytes";
import { SkeletonEditor, type SkeletonEditorTab } from "./components/layout/SkeletonEditor";
import { SkeletonFitTab, SkeletonWeightsTab, type SkeletonStepProps } from "./components/steps/SkeletonStep";
import { JointTunePanel, type TuneDirection, type TuneRotation } from "./components/panels/JointTunePanel";

// ═══════════════════════════════════════════════════════════════════════════
// TAURI TYPES
// ═══════════════════════════════════════════════════════════════════════════

interface MeshInfo {
  num_vertices: number;
  num_faces: number;
  num_meshes: number;
  has_normals: boolean;
  has_uvs: boolean;
  has_materials: boolean;
  bounding_box: { min: [number, number, number]; max: [number, number, number] };
  format: string;
  /** Esqueleto con pesos y animaciones que trae el archivo (glTF con skin) */
  rig: { num_bones: number; clips: Omit<AnimationClip, "id">[] } | null;
  /** Texturas sueltas puestas en los materiales (`normales: x.png → Casco`) */
  textures?: string[];
  /** Texturas elegidas que no se usaron y por qué */
  textures_skipped?: string[];
}

/** Archivos que acompañan a un modelo al importarlo: mapas de textura y el MTL de un OBJ */
const TEXTURE_FILE_EXTENSIONS = ["png", "jpg", "jpeg", "webp", "tga", "bmp", "mtl"];
/** Sólidos de CAD: no son mallas, entran a Diseñar como una operación de importar */
const CAD_FILE_EXTENSIONS = ["step", "stp", "igs", "iges"];

interface TauriSkeletonPreset {
  id: string;
  name: string;
  description: string;
  num_bones: number;
  category: string;
  shape: string | null;
}

interface TauriAutoFitResult {
  skeleton: TauriSkeletonData;
  quality: number;
  extremities: number;
  unused_extremities: [number, number, number][];
}

interface TauriSkeletonData {
  bones: Array<{
    name: string;
    position: [number, number, number];
    parent: number | null;
    is_leaf: boolean;
  }>;
  edges: Array<[number, number]>;
  /** Centro de escala y rotación, si el esqueleto está transformado */
  pivot?: [number, number, number];
}

interface Progress {
  stage: string;
  percent: number;
  message: string;
}

interface ExportResult {
  success: boolean;
  path: string;
  message: string;
  files_created: string[];
  total_bytes: number;
}

interface SupportedFormats {
  import: Array<{ id: string; name: string; extensions: string[]; description: string }>;
  export: Array<{ id: string; name: string; extensions: string[]; description: string }>;
}

// Repair types
interface TauriRepairResult extends RepairResult {
  new_mesh_info: MeshInfo;
  new_diagnostics: MeshDiagnostics;
  /** Había rig y pasó a la malla reparada */
  rig_kept: boolean;
  /** La malla cambió; si no, quedó tal cual y no hay paso que deshacer */
  changed: boolean;
}

// Print3D types
interface TauriPrint3dAnalysis {
  volume: number;
  surface_area: number;
  center_of_mass: [number, number, number];
  dimensions: [number, number, number];
  is_closed: boolean;
  vertex_count: number;
  triangle_count: number;
  estimated_weight: number | null;
}

interface TauriSubdivideResult {
  piece_count: number;
  pieces: Array<{
    index: number;
    label: string;
    vertex_count: number;
    face_count: number;
    dimensions: [number, number, number];
  }>;
}

// Retopology types
interface TauriQuadMeshInfo {
  num_vertices: number;
  num_quads: number;
  bounding_box: { min: [number, number, number]; max: [number, number, number] };
  quality: QuadQuality;
  /** Caras que cruzan una costura del mapa UV original; null si no había UV */
  uv_seam_faces: number | null;
  /** Había rig y pasó a la malla nueva (mismo esqueleto, pesos trasladados) */
  rig_kept: boolean;
  /** Un renglón por objeto si se retopologizó por objeto */
  objects: RetopologyObject[];
}

// ═══════════════════════════════════════════════════════════════════════════
// HELPERS
// ═══════════════════════════════════════════════════════════════════════════

function tauriSkeletonToViewer(data: TauriSkeletonData): SkeletonData {
  return {
    bones: data.bones.map((b) => ({
      name: b.name,
      position: b.position,
      parent: b.parent,
      isLeaf: b.is_leaf,
    })),
    edges: data.edges,
    pivot: data.pivot,
  };
}

// ═══════════════════════════════════════════════════════════════════════════
// APP COMPONENT
// ═══════════════════════════════════════════════════════════════════════════

/** Comando del backend que cambia la geometría, grabado para rehacerlo sobre una malla nueva */
interface RecordedCall {
  cmd: string;
  args?: unknown;
}

/**
 * Comandos que cambian la malla del objeto activo. Si la pieza del diseño de
 * la que sale cambia, se vuelven a correr en orden sobre la malla nueva (el
 * esqueleto se conserva y los pesos se recalculan aparte).
 */
const REPLAYABLE = new Set([
  "repair_mesh",
  "undo_repair",
  "run_retopology",
  "set_active_mesh",
  "run_uv_unwrap",
  "unwrap_original_mesh",
  "undo_unwrap_original",
  "restore_transferred_uvs",
  "scale_mesh_for_print",
  "undo_print_scale",
  "subdivide_mesh",
  "remesh_apply",
  // La piel lleva su zona guardada por lugar (`region`): al rehacerla se busca en la malla nueva
  "apply_print_skin",
  // Las articulaciones llevan sus franjas en la escena: se vuelven a armar sobre la malla nueva
  "articulated_apply",
]);

/** Pasos deshacibles en curso que graban sus comandos (el último es el que graba) */
const recorders: RecordedCall[][] = [];

/** Argumentos que se pueden guardar: los canales de avance se marcan y se rehacen al repetir */
const recordableArgs = (args?: InvokeArgs) =>
  args === undefined ? undefined : JSON.parse(JSON.stringify(args, (_, v) => (v instanceof Channel ? { __channel: true } : v)));

/** Se rehace: los de `REPLAYABLE` y borrar la retopología (borrar el esqueleto no: se conserva aparte) */
const replayable = (cmd: string, args?: InvokeArgs) =>
  REPLAYABLE.has(cmd) || (cmd === "remove_object" && (args as { kind?: string } | undefined)?.kind === "quadmesh");

/** `invoke` que además graba los comandos de geometría del paso deshacible en curso */
/** Los errores del backend (texto en español) llegan en el idioma activo */
const rawInvoke = <T,>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> =>
  tauriInvoke<T>(cmd, args, options).catch((e) => {
    throw typeof e === "string" ? tBackend(e) : e;
  });

const invoke = <T,>(cmd: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> => {
  const recorder = recorders[recorders.length - 1];
  if (recorder && replayable(cmd, args)) recorder.push({ cmd, args: recordableArgs(args) });
  return rawInvoke<T>(cmd, args, options);
};

export const App: Component = () => {
  // Pipeline
  const pipeline = createPipelineStore();

  // Diseño CAD: documento propio con su historial (copias del documento)
  const cad = createCadStore();
  const cadUi = createCadUi(cad);
  const designActions = createDesignActions(cad, cadUi);
  // Objetos de la escena (ver lib/objects.ts): el activo es el modelo de siempre
  const [objects, setObjects] = createSignal<SceneObject[]>([]);
  const [activeObjectId, setActiveObjectId] = createSignal<number>();
  const activeObject = () => objects().find((o) => o.id === activeObjectId());
  // Más objetos elegidos además del activo (Ctrl o Mayús + clic en el Outliner)
  const [extraObjects, setExtraObjects] = createSignal<number[]>([]);
  /** El activo y los demás elegidos, en orden (solo los que siguen existiendo) */
  const selectedObjects = () => {
    const list = objects();
    const ids = [activeObjectId(), ...extraObjects()].filter((id): id is number => id !== undefined);
    return ids.flatMap((id) => list.filter((o) => o.id === id));
  };
  /**
   * Los que van juntos a la placa (laminar, ver la cama, exportar las placas):
   * con dos o más elegidos, todos; si no, ninguno y va solo el activo. Una
   * pieza del diseño lleva con qué armar su malla si nunca se abrió aquí.
   */
  const plateObjects = () => {
    const list = selectedObjects();
    if (list.length < 2) return [];
    return list.map((o) => (isCadObject(o) ? { id: o.id, name: o.name, part: o.source.part, studio: studioOf(o) } : { id: o.id, name: o.name }));
  };
  if (import.meta.env.DEV)
    Object.assign(window, { __objects: objects, __activeObject: activeObjectId, __selectedObjects: () => selectedObjects().map((o) => o.id), __viewer: () => viewer() });
  const inDesign = () => pipeline.workspace()?.id === "design";
  onMount(() => void cad.init().catch(() => {}));
  // Modo en vivo del conector MCP: la IA maneja esta ventana por turnos
  onMount(() =>
    onCleanup(
      startMcpLive(cad, cadUi, (m) => setStatusMessage(m), {
        adopt: adoptAiModelChange,
        import: (path, textures) => importModel(path, textures),
        scan: importScanFile,
        usePart: showAiPart,
        confirm: (request) => confirmAction(request),
        viewer: (action, args) => liveViewerAction(action, args),
      })
    )
  );
  // Colaboración: el proyecto va y viene por la sala y el diseño se comparte en vivo
  onMount(() => {
    const stopSync = installCollabSync({
      snapshot: () => ({ ui: projectUi(), design: cadUi.documentWithSketch() ?? null }),
      openShared: async (path) => {
        await handleOpenProject(path, true, true);
        // La primera vez en la sala, lo que avancé solo en mi copia se suma
        await afterSharedOpen((m) => setStatusMessage(m));
      },
      notify: (m) => setStatusMessage(m),
    });
    const stopDesign = installCollabDesign(cad, (m) => setStatusMessage(m));
    const stopMerge = installCollabMerge(cad, () => projectPath());
    const stopHandoff = installCollabHandoff();
    setBeforeJoin(async () => {
      if (!(await confirmDiscard(t("Entrar a la sala"), t("El proyecto de la sala reemplaza al que tienes abierto. Si es una copia del mismo proyecto, lo que avanzaste en los diseños se suma a la sala."), t("Entrar a la sala")))) return false;
      await rememberMine();
      return true;
    });
    const stopNotice = onCollabNotice((m) => setStatusMessage(m));
    // Bloqueo por pestaña: sketch o diálogo abiertos = la pestaña es mía mientras dure
    const stopRoles = installCollabRoles(() => approvalWanted());
    const stopLocks = installCollabLocks((_tab, by) => {
      cadUi.cancelSketch(false);
      void cad.cancelDraft();
      setStatusMessage(by ? t("{name} está editando esta pestaña: solo lectura", { name: by }) : t("Solo lectura: el anfitrión no te dio permiso de editar"));
    });
    cad.setCollabGuard((tab) => {
      if (!canEdit()) return t("Solo lectura: el anfitrión no te dio permiso de editar");
      const l = lockedByOther(tab);
      return l ? t("{name} está editando esta pestaña: solo lectura", { name: l.name }) : undefined;
    });
    onCleanup(() => {
      stopSync();
      stopDesign();
      stopMerge();
      stopHandoff();
      stopNotice();
      stopLocks();
      stopRoles();
      cad.setCollabGuard(undefined);
    });
  });
  // Dónde estoy (área y pestaña de diseño): los demás lo ven como una línea en esa pestaña
  createEffect(() => setMyWhere({ ws: pipeline.workspace()?.id, tab: cad.tabs().active }));
  createEffect(() => {
    setActiveDesignTab(cad.tabs().active);
    // Con sala nueva o gente nueva se vuelve a pedir el bloqueo de lo que tengo abierto
    void status().on;
    void peers().length;
    setEditing(cadUi.session() !== undefined || cad.draft() !== undefined ? cad.tabs().active : null);
  });
  /** Chat con la IA (Claude Code instalado, en modo en vivo) */
  const [chatOpen, setChatOpen] = createSignal(false);
  // La IA manda una encuesta: se abre el chat para contestarla (en Android no hay chat)
  createEffect(() => {
    if (!survey()) return;
    if (IS_ANDROID) finishSurvey({ skipped: true });
    else setChatOpen(true);
  });
  /** Mensaje que otra parte de la app deja listo en el chat de IA */
  const [chatPrefill, setChatPrefill] = createSignal<{ id: number; text: string; images: ChatPicture[] }>();
  /** Asistente «Poner a punto» abierto */
  const [tuneOpen, setTuneOpen] = createSignal(false);
  // Dibujando un sketch, el panel muestra lo elegido y sus restricciones
  createEffect(
    on(
      () => !!cadUi.session(),
      (editing) => editing && inDesign() && pipeline.activeStep() !== "design" && pipeline.setActiveStep("design"),
    )
  );
  // Salir de Diseñar con un sketch abierto lo termina (queda en su diseño):
  // abierto e invisible, la IA no podría tocar el diseño
  createEffect(
    on(inDesign, (now, before) => {
      if (before && !now && cadUi.session()) void cadUi.finishSketch();
    })
  );
  // Entrar a Diseñar sin diseño crea uno vacío: no hay que "empezar" nada.
  // No mientras se abre un proyecto: su diseño todavía no llegó a la interfaz
  // y `cad_new` reemplazaría todas sus pestañas por una vacía
  let creatingDesign = false;
  createEffect(() => {
    if (!inDesign() || switching() || !cad.status()?.available || cad.doc() || creatingDesign) return;
    creatingDesign = true;
    void cad
      .newDesign()
      .catch((e) => cad.setError(String(e)))
      .finally(() => (creatingDesign = false));
  });
  // Salir de Diseñar con el diálogo de una operación abierto lo acepta (si no, quedaría oculto)
  createEffect(() => {
    if (!inDesign() && cad.draft()) void cad.acceptDraft();
  });
  /** La pestaña activa es un ensamble */
  const inAssemblyTab = () => cad.activeTab()?.kind === "assembly";
  /** El sólido del diseño, si hay (en un ensamble: sus instancias) */
  const hasDesignBody = () => !!cad.committed() && (!!cad.result()?.body || (inAssemblyTab() && (cad.committed()?.assembly?.instances.length ?? 0) > 0));
  // Exportar desde Diseñar (o sin modelo) exporta el sólido del diseño
  const [exportDesign, setExportDesign] = createSignal(false);
  /** Pieza del diseño que se exporta ("operación:índice"); sin ella, todo */
  const [exportPart, setExportPart] = createSignal<string>();
  const designParts = () => {
    const parts: { key: string; name: string; id?: PartId }[] = (cad.result()?.parts ?? []).map((p) => ({ key: `${p.id.feature}:${p.id.index}`, name: p.name, id: p.id }));
    // El ensamble: cada instancia en su lugar (STEP con nombres, 3MF con un objeto por instancia)
    const n = cad.committed()?.assembly?.instances.length ?? 0;
    if (n > 0) parts.push({ key: "assembly", name: t("Ensamble ({count})", { count: tn(n, "{n} instancia", "{n} instancias") }) });
    // Un archivo por variante (nombre-variante.ext)
    const c = cad.committed()?.configurations?.length ?? 0;
    if (c > 0) parts.push({ key: "configs", name: t("Todas las configuraciones ({n} archivos)", { n: c + 1 }) });
    // Las pestañas: un archivo por pestaña, o las piezas de todos los diseños juntas
    const tabs = cad.tabs().tabs;
    if (tabs.length > 1) parts.push({ key: "tabs", name: t("Todas las pestañas ({n} archivos)", { n: tabs.length }) });
    if (tabs.filter((x) => x.kind === "design").length > 1) parts.push({ key: "tabs-one", name: t("Todos los diseños en un archivo") });
    return parts;
  };
  const openExport = () => {
    const design = hasDesignBody() && (inDesign() || !hasWork());
    setExportDesign(design);
    // En un ensamble se exporta el ensamble
    setExportPart(design && inAssemblyTab() ? "assembly" : undefined);
    if (design && !DESIGN_FORMATS.includes(exportOptions().format)) setExportOptions({ ...exportOptions(), format: "step" });
    pipeline.setActiveStep("export");
  };
  /** Visor del diseño: en Diseñar y mientras se exporta el diseño */
  // El recálculo del CAD muestra la barra solo si tarda: los rápidos no hacen parpadear la tarjeta
  const [cadSlow, setCadSlow] = createSignal(false);
  createEffect(() => {
    if (!cad.busy()) return setCadSlow(false);
    const id = setTimeout(() => setCadSlow(true), 250);
    onCleanup(() => clearTimeout(id));
  });
  const showCad = () => inDesign() || (exportDesign() && pipeline.activeStep() === "export");
  /** Dónde pone Diseñar sus herramientas: la barra izquierda */
  const [cadToolsMount, setCadToolsMount] = createSignal<HTMLDivElement>();

  // History (undo/redo)
  // Pasos del historial como datos (se guardan en el proyecto); cada tipo
  // sabe aplicarse y deshacerse. Las funciones se definen más abajo
  type Vec3 = [number, number, number];
  const sendWeights = (vertices: number[], rows: number[]) =>
    invoke("set_vertex_weights", { vertices, influences: rows });
  const history = createHistoryStore({
    clip: {
      apply: (d: { before: AnimationClip; after: AnimationClip }) => replaceClip(d.after),
      revert: (d: { before: AnimationClip; after: AnimationClip }) => replaceClip(d.before),
    },
    clips: {
      apply: (d: { after: AnimationClip[]; activeAfter?: string }) => {
        setClips(d.after);
        setActiveClipId(d.activeAfter);
      },
      revert: (d: { before: AnimationClip[]; activeBefore?: string }) => {
        setClips(d.before);
        setActiveClipId(d.activeBefore);
      },
    },
    rig: {
      apply: (d: { after: RigSettings }) => void setRigSettings(d.after),
      revert: (d: { before: RigSettings }) => void setRigSettings(d.before),
    },
    mixer: {
      apply: (d: { after: Mixer }) => void setMixer(d.after),
      revert: (d: { before: Mixer }) => void setMixer(d.before),
    },
    poseLibrary: {
      apply: (d: { after: StoredPose[] }) => void setPoseLibrary(d.after),
      revert: (d: { before: StoredPose[] }) => void setPoseLibrary(d.before),
    },
    sceneEdit: {
      apply: (d: SceneEdit) => sendSceneEdit(d),
      revert: (d: SceneEdit) => undoSceneEdit(d),
    },
    skeletonBones: {
      apply: (d: { before: EditBone[]; after: EditBone[] }) => sendSkeletonBones(d.after),
      revert: (d: { before: EditBone[]; after: EditBone[] }) => sendSkeletonBones(d.before),
    },
    restPose: {
      apply: (d: { to: Vec3[] }) => sendRestPose(d.to),
      revert: (d: { from: Vec3[] }) => sendRestPose(d.from),
    },
    placement: {
      apply: (d: { matrix: number[] }) => sendPlacement(new THREE.Matrix4().fromArray(d.matrix)),
      revert: (d: { matrix: number[] }) => sendPlacement(new THREE.Matrix4().fromArray(d.matrix).invert()),
    },
    skeletonTransform: {
      apply: (d: { before: SkeletonTransform; after: SkeletonTransform }) => applyTransform(d.after),
      revert: (d: { before: SkeletonTransform; after: SkeletonTransform }) => applyTransform(d.before),
    },
    jointPositions: {
      apply: (d: { before: Vec3[]; after: Vec3[] }) => sendBonePositions(d.after),
      revert: (d: { before: Vec3[]; after: Vec3[] }) => sendBonePositions(d.before),
    },
    moveJoint: {
      apply: (d: { index: number; from: Vec3; to: Vec3 }) => handleBoneMoved(d.index, d.to),
      revert: (d: { index: number; from: Vec3; to: Vec3 }) => handleBoneMoved(d.index, d.from),
    },
    // Operaciones del backend (reparar, retopología, pesos, UV…): se
    // deshacen intercambiando el estado con una copia completa
    snapshot: {
      apply: (d: { id: number }) => swapSnapshot(d.id, "after"),
      revert: (d: { id: number }) => swapSnapshot(d.id, "before"),
    },
    paintWeights: {
      // Primero el backend: si falla, el visor no muestra pesos que no quedaron
      apply: async (d: { vertices: number[]; before: number[]; after: number[] }) => {
        await sendWeights(d.vertices, d.after);
        viewerRef?.applyWeightRows(new Uint32Array(d.vertices), new Float32Array(d.after));
      },
      revert: async (d: { vertices: number[]; before: number[]; after: number[] }) => {
        await sendWeights(d.vertices, d.before);
        viewerRef?.applyWeightRows(new Uint32Array(d.vertices), new Float32Array(d.before));
      },
    },
  });

  // State
  const [fps, setFps] = createSignal(0);
  const [statusMessage, setStatusMessage] = createSignal(t("Listo - Importa un modelo para comenzar"));
  // En Diseñar la barra muestra atajos; los mensajes nuevos se ven unos segundos a la derecha
  const [freshStatus, setFreshStatus] = createSignal(false);
  let freshTimer: ReturnType<typeof setTimeout> | undefined;
  createEffect(
    on(
      statusMessage,
      () => {
        clearTimeout(freshTimer);
        setFreshStatus(true);
        freshTimer = setTimeout(() => setFreshStatus(false), 6000);
      },
      { defer: true },
    ),
  );
  // value ausente = progreso indeterminado (solo etiqueta)
  const [progress, setProgress] = createSignal<{ value?: number; label?: string } | undefined>();

  /** Canal de progreso del backend que alimenta la barra */
  const progressChannel = () => {
    const channel = new Channel<Progress>();
    const generation = progressGeneration;
    // Un aviso que llega después de terminar la tarea no vuelve a mostrar la barra
    channel.onmessage = (msg) => {
      if (generation === progressGeneration) setProgress({ value: msg.percent, label: tBackend(msg.message) });
    };
    return channel;
  };
  let progressGeneration = 0;

  /** Muestra la barra mientras dura `task` (indeterminada salvo que un canal informe avance) */
  const busy = async <T,>(label: string, task: () => Promise<T>): Promise<T> => {
    setProgress({ label });
    try {
      return await task();
    } finally {
      progressGeneration++;
      setProgress(undefined);
    }
  };

  /** Malla actual del backend, en binario (sin JSON), con la estructura y
   * los materiales del archivo de origen. Si el modelo es muy pesado y
   * `onPreview` está, primero llega una versión liviana para mostrarla ya */
  const fetchMeshData = (onPreview?: (preview: MeshData) => void) =>
    busy(t("Cargando en el visor..."), async () => {
      // Estructura y texturas viajan mientras se arma la malla
      const appearance = loadSceneAppearance();
      if (onPreview && previewFirst()) {
        const buffer = await invoke<ArrayBuffer>("get_mesh_preview").catch(() => undefined);
        if (buffer && buffer.byteLength > 0) {
          setProgress({ label: t("Mostrando la vista previa...") });
          onPreview(decodeMesh(buffer));
          // Un cuadro para que se pinte antes del trabajo pesado
          await new Promise((resolve) => requestAnimationFrame(() => resolve(undefined)));
          setProgress({ label: t("Cargando el detalle completo...") });
          viewer()?.keepCameraOnNextLoad();
        }
      }
      const mesh = decodeMesh(await invoke<ArrayBuffer>("get_mesh_data"));
      await appearance;
      return mesh;
    });

  // La malla de edición de un modelo grande se arma después: se avisa en la barra de estado
  createEffect(() => {
    invoke("set_mesh_build", { mode: meshBuild() }).catch(() => {});
  });
  let meshWatch = 0;
  const watchEditMesh = (base: string) => {
    if (meshBuild() === "now") return;
    const watch = ++meshWatch;
    const tag = (suffix: string) => `${base} · ${suffix}`;
    invoke<boolean>("mesh_edit_ready")
      .then((ready) => {
        if (ready || watch !== meshWatch) return;
        setStatusMessage(tag(t("malla de edición en preparación (segundo plano)")));
        const timer = setInterval(async () => {
          const done = watch !== meshWatch || (await invoke<boolean>("mesh_edit_ready").catch(() => true));
          if (!done) return;
          clearInterval(timer);
          if (watch === meshWatch && statusMessage() === tag(t("malla de edición en preparación (segundo plano)"))) {
            setStatusMessage(tag(t("malla de edición lista")));
          }
        }, 500);
      })
      .catch(() => {});
  };

  // Archivo de origen: estructura, materiales y texturas
  const [sceneStructure, setSceneStructure] = createSignal<SceneStructure | undefined>();
  const [sceneMaterials, setSceneMaterials] = createSignal<SceneMaterial[]>([]);
  const [textureUrls, setTextureUrls] = createSignal<string[]>([]);
  const [lights, setLights] = createSignal<LightSettings>({ ...defaultLights });

  /** Materiales para el visor con sus texturas (por índice) ya decodificadas */
  const toSceneMaterials = (materials: MaterialInfo[], images: (ImageBitmap | undefined)[]): SceneMaterial[] => {
    const image = (i: number | null) => (i === null ? undefined : images[i]);
    return materials.map((m) => ({
      name: m.name,
      baseColor: m.base_color,
      metallic: m.metallic,
      roughness: m.roughness,
      emissive: m.emissive,
      normalScale: m.normal_scale,
      occlusionStrength: m.occlusion_strength,
      alphaMode: m.alpha_mode,
      alphaCutoff: m.alpha_cutoff,
      unlit: m.unlit,
      transmission: m.transmission,
      ior: m.ior,
      thickness: m.thickness,
      clearcoat: m.clearcoat,
      clearcoatRoughness: m.clearcoat_roughness,
      uvScale: m.uv_scale,
      maps: {
        base: image(m.base_color_texture),
        metallicRoughness: image(m.metallic_roughness_texture),
        normal: image(m.normal_texture),
        occlusion: image(m.occlusion_texture),
        emissive: image(m.emissive_texture),
      },
    }));
  };

  /**
   * Texturas ya bajadas y decodificadas, por firma de contenido y formato: al
   * recargar (cada cambio de malla, cada guardado en GIMP) solo se piden las
   * que cambiaron
   */
  let textureCache = new Map<string, Promise<{ url: string; image: ImageBitmap | undefined }>>();
  /** Estructura, materiales y texturas de la escena (miniaturas e imágenes para el visor) */
  let appearanceRequest = 0;
  const loadSceneAppearance = async () => {
    const request = ++appearanceRequest;
    try {
      const [structure, materials] = await Promise.all([
        invoke<SceneStructure>("get_scene_structure"),
        invoke<MaterialInfo[]>("get_scene_materials"),
      ]);
      const mime = (format: string) => (format === "JPEG" ? "image/jpeg" : format === "WebP" ? "image/webp" : "image/png");
      const keys = structure.textures.map((tex) => `${tex.hash}:${tex.bytes}:${tex.format}`);
      const entries = keys.map((key, index) => {
        let entry = textureCache.get(key);
        if (!entry) {
          entry = invoke<ArrayBuffer>("get_scene_texture", { index }).then(async (buffer) => {
            const blob = new Blob([buffer], { type: mime(structure.textures[index].format) });
            return { url: URL.createObjectURL(blob), image: await createImageBitmap(blob).catch(() => undefined) };
          });
          // Si falla, que la próxima recarga la vuelva a pedir
          entry.catch(() => textureCache.delete(key));
          textureCache.set(key, entry);
        }
        return entry;
      });
      const loaded = await Promise.all(entries);
      // Otra recarga empezó después: la suya es la que vale (lo bajado queda guardado)
      if (request !== appearanceRequest) return;
      // Se sueltan las que ya no usa la escena
      const used = new Set(keys);
      const next = new Map<string, Promise<{ url: string; image: ImageBitmap | undefined }>>();
      for (const [key, entry] of textureCache) {
        if (used.has(key)) next.set(key, entry);
        else void entry.then((e) => URL.revokeObjectURL(e.url), () => {});
      }
      textureCache = next;
      setTextureUrls(loaded.map((e) => e.url));
      setSceneMaterials(toSceneMaterials(materials, loaded.map((e) => e.image)));
      setSceneStructure(structure);
    } catch (e) {
      console.error("Scene structure error:", e);
    }
  };

  // ─── Materiales del archivo: editar, añadir, asignar ───────────────────────

  /** Edición de materiales en curso: los cambios seguidos (un slider) son un solo paso del historial */
  let materialEdit: { ready: Promise<void>; finish: () => void; timer: number } | undefined;

  /** Termina ya la edición en curso (antes de otra operación, o tras una pausa) */
  const flushMaterialEdit = async () => {
    const edit = materialEdit;
    if (!edit) return;
    clearTimeout(edit.timer);
    edit.finish();
    await edit.ready;
  };

  /** Corre `apply` dentro de la edición en curso, que empieza con una copia para deshacer */
  const inMaterialEdit = (apply: () => Promise<unknown>) => {
    if (!materialEdit) {
      let finish: () => void = () => {};
      let started: () => void = () => {};
      const ready = new Promise<void>((resolve) => (started = resolve));
      const edit = { ready, finish: () => finish(), timer: 0 };
      materialEdit = edit;
      void undoable(async (done) => {
        started();
        await new Promise<void>((resolve) => {
          finish = () => {
            if (materialEdit === edit) materialEdit = undefined;
            done(t("Editar material"));
            resolve();
          };
        });
      });
    }
    const edit = materialEdit;
    clearTimeout(edit.timer);
    edit.timer = window.setTimeout(() => edit.finish(), 800);
    void edit.ready.then(apply).catch((e) => setStatusMessage(tBackend(String(e))));
  };

  const materialEditArgs = (m: MaterialInfo) => ({
    name: m.name,
    base_color: m.base_color,
    metallic: m.metallic,
    roughness: m.roughness,
    emissive: m.emissive,
    alpha_mode: m.alpha_mode,
    alpha_cutoff: m.alpha_cutoff,
    double_sided: m.double_sided,
    unlit: m.unlit,
    transmission: m.transmission,
    ior: m.ior,
    thickness: m.thickness,
    clearcoat: m.clearcoat,
    clearcoat_roughness: m.clearcoat_roughness,
    uv_scale: m.uv_scale,
  });

  const viewerMaterial = (m: SceneMaterial, next: MaterialInfo): SceneMaterial => ({
    ...m,
    name: next.name,
    baseColor: next.base_color,
    metallic: next.metallic,
    roughness: next.roughness,
    emissive: next.emissive,
    alphaMode: next.alpha_mode,
    unlit: next.unlit,
    transmission: next.transmission,
    ior: next.ior,
    thickness: next.thickness,
    clearcoat: next.clearcoat,
    clearcoatRoughness: next.clearcoat_roughness,
    uvScale: next.uv_scale,
  });

  /** Cambia un material: el visor y la lista se actualizan al instante y el backend lo guarda */
  const editMaterial: MaterialActions["onEdit"] = (index, patch) => {
    const structure = sceneStructure();
    const current = structure?.materials[index];
    if (!structure || !current) return;
    const next: MaterialInfo = { ...current, ...patch };
    setSceneStructure({ ...structure, materials: structure.materials.map((m, i) => (i === index ? next : m)) });
    setSceneMaterials(sceneMaterials().map((m, i) => (i === index ? viewerMaterial(m, next) : m)));
    inMaterialEdit(() => invoke("set_scene_material", { index, edit: materialEditArgs(next) }));
  };

  /** Lo mismo para los materiales de la piel de la retopología */
  const editSkinMaterial = (index: number, patch: MaterialPatch) => {
    const current = skinMaterialInfos()[index];
    if (!current) return;
    const next: MaterialInfo = { ...current, ...patch };
    setSkinMaterialInfos(skinMaterialInfos().map((m, i) => (i === index ? next : m)));
    setSkinMaterials(skinMaterials().map((m, i) => (i === index ? viewerMaterial(m, next) : m)));
    inMaterialEdit(() => invoke("set_skin_material", { index, edit: materialEditArgs(next) }));
  };

  /** Cambió qué material usa cada primitiva: la malla se agrupa distinto */
  const reloadAfterMaterials = async () => setMeshData(await fetchMeshData());

  /** Operación de materiales que cambia la asignación: un paso del historial */
  const materialStep = (description: string, run: () => Promise<unknown>) =>
    flushMaterialEdit().then(() =>
      undoable(async (done) => {
        try {
          await run();
          await reloadAfterMaterials();
          done(description);
        } catch (e) {
          setStatusMessage(tBackend(String(e)));
        }
      })
    );

  const addMaterial: MaterialActions["onAdd"] = (target, copyOf) =>
    void materialStep(t("Material nuevo"), async () => {
      const count = sceneStructure()?.materials.length ?? 0;
      const base = copyOf !== undefined ? sceneStructure()?.materials[copyOf]?.name || t("material {i}", { i: copyOf }) : t("Material");
      const index = await invoke<number>("add_scene_material", { name: `${base} ${count + 1}`, copyOf: copyOf ?? null });
      if (target) await invoke("assign_scene_material", { material: index, mesh: target.mesh, primitive: target.primitive });
    });

  const assignMaterial: MaterialActions["onAssign"] = (mesh, primitive, material) =>
    void materialStep(t("Cambiar material"), () => invoke("assign_scene_material", { material, mesh, primitive }));

  const assignMany: MaterialActions["onAssignMany"] = (targets, material) =>
    void materialStep(t("Cambiar material"), async () => {
      for (const target of targets) await invoke("assign_scene_material", { material, mesh: target.mesh, primitive: target.primitive });
    });

  /** Un material nuevo que comparten todas las partes elegidas */
  const addMany: MaterialActions["onAddMany"] = (targets) =>
    void materialStep(t("Material nuevo"), async () => {
      const count = sceneStructure()?.materials.length ?? 0;
      const index = await invoke<number>("add_scene_material", { name: `${t("Material")} ${count + 1}`, copyOf: null });
      for (const target of targets) await invoke("assign_scene_material", { material: index, mesh: target.mesh, primitive: target.primitive });
    });

  // Material por triángulos: elegir caras en el visor y asignarles un material
  const [faceMode, setFaceMode] = createSignal(false);
  const [pickedFaces, setPickedFaces] = createSignal<number[]>([]);
  const pickFaces = (faces: number[], mode: "set" | "add" | "remove" | "toggle") =>
    setPickedFaces((current) => {
      if (mode === "set") return faces;
      const set = new Set(current);
      for (const f of faces) {
        if (mode === "add") set.add(f);
        else if (mode === "remove") set.delete(f);
        else if (!set.delete(f)) set.add(f);
      }
      return [...set];
    });
  const invertFaces = () => {
    const total = Math.floor((meshData()?.indices.length ?? 0) / 3);
    const picked = new Set(pickedFaces());
    setPickedFaces(Array.from({ length: total }, (_, i) => i).filter((i) => !picked.has(i)));
  };
  const allFaces = () => setPickedFaces(Array.from({ length: Math.floor((meshData()?.indices.length ?? 0) / 3) }, (_, i) => i));

  /** Material (o uno nuevo) a los triángulos elegidos; si parte primitivas, el rig y la retopología se descartan */
  const assignFaces = (material: number | null | "new") =>
    void flushMaterialEdit().then(() =>
      undoable(async (done) => {
        const faces = pickedFaces();
        if (faces.length === 0) return;
        try {
          let target: number | null;
          if (material === "new") {
            target = await invoke<number>("add_scene_material", { name: `${t("Material")} ${(sceneStructure()?.materials.length ?? 0) + 1}`, copyOf: null });
          } else target = material;
          const split = await invoke<boolean>("assign_scene_material_faces", { material: target, faces });
          if (split) await afterSceneEdit(t("Partiste el modelo para darle material a unas caras"));
          else await reloadAfterMaterials();
          setPickedFaces([]);
          done(t("Material por caras"));
        } catch (e) {
          setStatusMessage(tBackend(String(e)));
        }
      })
    );

  /** Cargar una imagen de un archivo como mapa del material (con UV; sin ellas no se ve) */
  const loadMap = async (index: number, slot: TextureSlot) => {
    const path = await open({
      multiple: false,
      filters: [{ name: t("Imágenes"), extensions: ["png", "jpg", "jpeg", "webp"] }],
    });
    if (!path || Array.isArray(path)) return;
    void materialStep(t("Cargar imagen"), async () => {
      await invoke("import_texture", { key: { target: "original", material: index, slot }, path });
    }).then(() => {
      if (meshData() && !meshData()!.uvs) setStatusMessage(t("Este modelo no tiene UV: la imagen no se ve hasta desplegarlo en UV / Piel"));
    });
  };

  const clearMap = (index: number, slot: TextureSlot) =>
    void materialStep(t("Quitar imagen"), () => invoke("clear_texture", { key: { target: "original", material: index, slot } }));

  const removeMaterial: MaterialActions["onRemove"] = (index) =>
    void materialStep(t("Quitar material"), () => invoke("remove_scene_material", { index }));

  const [fileName, setFileName] = createSignal<string | undefined>();

  // Skeleton presets (loaded from Tauri)
  const [skeletonPresets, setSkeletonPresets] = createSignal<SkeletonPreset[]>([]);
  const [templateShapes, setTemplateShapes] = createSignal(new Map<string, TemplateShape>());
  const [supportedFormats, setSupportedFormats] = createSignal<SupportedFormats | null>(null);

  // Mesh state
  const [meshLoaded, setMeshLoaded] = createSignal(false);
  const [meshInfo, setMeshInfo] = createSignal({ vertices: 0, faces: 0, format: "" });
  const [meshData, setMeshData] = createSignal<MeshData | undefined>();
  // Otra malla: los índices de triángulo ya no son los mismos
  createEffect(on(meshData, () => setPickedFaces([]), { defer: true }));
  /** Diagonal de la caja del modelo: escala del grosor del vidrio */
  const glassScale = createMemo(() => {
    const positions = meshData()?.positions;
    if (!positions || positions.length < 3) return 1;
    const min = [Infinity, Infinity, Infinity];
    const max = [-Infinity, -Infinity, -Infinity];
    for (let i = 0; i + 2 < positions.length; i += 3) {
      for (let k = 0; k < 3; k++) {
        const v = positions[i + k];
        if (v < min[k]) min[k] = v;
        if (v > max[k]) max[k] = v;
      }
    }
    return Math.hypot(max[0] - min[0], max[1] - min[1], max[2] - min[2]) || 1;
  });

  /** Sube cada vez que llega otra malla del activo */
  const meshRevision = createMemo((n: number) => (meshData(), n + 1), 0);

  // Skeleton state
  const [selectedSkeleton, setSelectedSkeleton] = createSignal<string | undefined>();
  const [skeletonLoaded, setSkeletonLoaded] = createSignal(false);
  const [skeletonData, setSkeletonData] = createSignal<SkeletonData | undefined>();

  // Autorig state
  const [autorigComplete, setAutorigComplete] = createSignal(false);
  // Tareas largas en curso: un contador, así la que termina primero no
  // libera los botones mientras otra sigue corriendo
  const [processingCount, setProcessingCount] = createSignal(0);
  const isProcessing = () => processingCount() > 0;
  const setIsProcessing = (on: boolean) => setProcessingCount((n) => Math.max(0, n + (on ? 1 : -1)));
  /** Abriendo, importando o empezando de cero: el proyecto cambia debajo */
  const [switching, setSwitching] = createSignal(false);
  // Abriendo un proyecto: el diseño se recalcula y la interfaz se rearma (puede
  // tardar varios segundos); el Inicio no se muestra encima mientras tanto
  const [opening, setOpening] = createSignal(false);
  /** Avisa y devuelve `true` si otra tarea larga está en curso */
  const blockedByTask = () => {
    if (!isProcessing() && !progress() && !switching()) return false;
    setStatusMessage(t("Hay un proceso en curso: espera a que termine"));
    return true;
  };
  const [boneNames, setBoneNames] = createSignal<string[]>([]);
  const [weightsData, setWeightsData] = createSignal<WeightsData | undefined>();

  // Orientación: qué se elige con el clic y los planos candidatos a piso
  const [placementMode, setPlacementMode] = createSignal<PlacementMode | undefined>();
  // Fabricar → Articular: franjas de las articulaciones (PLAN_ARTICULADOS)
  const [bands, setBands] = createSignal<BandItem[]>([]);
  const [bandSelected, setBandSelected] = createSignal<number | null>(null);
  const [bandMode, setBandMode] = createSignal<"translate" | "rotate">("translate");
  const [bandBusy, setBandBusy] = createSignal(false);
  // Probar el movimiento de las piezas armadas (A4)
  const [articApplied, setArticApplied] = createSignal(false);
  /** Imprimir ya armada, en una sola pieza (A7) */
  const [articInPlace, setArticInPlace] = createSignal(false);
  const [articTest, setArticTest] = createSignal<{ rig: RigView; pieces: { positions: Float32Array; indices: Uint32Array }[] } | null>(null);
  const [articTurns, setArticTurns] = createSignal<THREE.Quaternion[]>([]);
  const [articJoint, setArticJoint] = createSignal<number | null>(null);
  const [articColliding, setArticColliding] = createSignal<ReadonlySet<number>>(new Set());
  const [articHits, setArticHits] = createSignal<string | null>(null);
  /** Hueso de cada articulación armada (las que salieron del esqueleto), en el orden de armado */
  const [articLinks, setArticLinks] = createSignal<({ bone: number; childBone: number } | null)[]>([]);
  const [floorCandidates, setFloorCandidates] = createSignal<FloorCandidate[]>([]);
  const [centerOfMass, setCenterOfMass] = createSignal<THREE.Vector3 | undefined>();
  // Centro del gizmo del modelo: para girar/escalar y para mover
  const [pivotChoice, setPivotChoice] = createSignal<{ spin: PivotChoice; move: PivotChoice }>({
    spin: { mode: "auto" },
    move: { mode: "auto" },
  });

  // Retopology state
  const [retopologyConfig, setRetopologyConfig] = createSignal<RetopologyConfig>({
    targetQuads: 5000,
    preserveSharp: true,
    sharpAngle: 45,
    smoothIterations: 10,
    rebuild: "auto",
    curvatureAlignment: 1,
    adaptiveDensity: false,
    symmetry: "none",
    followSeams: true,
    perObject: true,
  });
  const [quadObjects, setQuadObjects] = createSignal<RetopologyObject[]>([]);
  const [quadQuality, setQuadQuality] = createSignal<QuadQuality | undefined>();
  const [quadMeshData, setQuadMeshData] = createSignal<MeshData | undefined>();
  const [quadMeshLoaded, setQuadMeshLoaded] = createSignal(false);
  const [quadMeshInfo, setQuadMeshInfo] = createSignal({ vertices: 0, quads: 0 });
  const [showQuadMesh, setShowQuadMesh] = createSignal(false);
  // Retopología: la original y la de quads, una al lado de la otra
  const [compareRetopo, setCompareRetopo] = createSignal(false);
  // Remallar: el modo elegido (la retopología es uno de ellos)
  const [remeshMode, setRemeshMode] = createSignal<RemeshMode>("retopology");
  const [simplifyConfig, setSimplifyConfig] = createSignal<SimplifyConfig>(DEFAULT_SIMPLIFY);
  const [smoothConfig, setSmoothConfig] = createSignal<SmoothConfig>(DEFAULT_SMOOTH);
  const [isotropicConfig, setIsotropicConfig] = createSignal<IsotropicConfig>(DEFAULT_ISOTROPIC);
  const [voxelConfig, setVoxelConfig] = createSignal<VoxelConfig>(DEFAULT_VOXEL);
  const [quadsConfig, setQuadsConfig] = createSignal<QuadsConfig>(DEFAULT_QUADS);
  /** Tamaño y arista media del modelo (para Isótropo y Vóxeles) */
  const [remeshInfo, setRemeshInfo] = createSignal<RemeshInfo>();
  const [voxelGrid, setVoxelGrid] = createSignal<VoxelGridInfo>();
  /** Vista previa del remallado (el modelo no cambió) o lo último aplicado */
  const [remeshStats, setRemeshStats] = createSignal<{ mode: RemeshMode; kind: "preview" | "applied"; stats: RemeshStats }>();
  const [remeshPreviewData, setRemeshPreviewData] = createSignal<MeshData>();
  /** Con vista previa, qué muestra el visor */
  const [previewView, setPreviewView] = createSignal<PreviewView>("both");
  const [exportIncludeRig, setExportIncludeRig] = createSignal(true);
  /** Esqueleto solo: un octaedro por hueso para verlo en cualquier visor */
  const [exportBoneShapes, setExportBoneShapes] = createSignal(false);
  /** Hay algo con qué trabajar: un modelo o, sin modelo, un esqueleto */
  const hasWork = () => meshLoaded() || !!skeletonData();
  /** Algo que guardar en el proyecto: también un diseño CAD sin modelo */
  /** Hay algo del CAD que guardar: varias pestañas, o la activa con operaciones (diseño) o instancias (ensamble) */
  const hasCadWork = () => {
    const d = cad.doc();
    return cad.tabs().tabs.length > 1 || (d?.features.length ?? 0) > 0 || (d?.assembly?.instances.length ?? 0) > 0;
  };
  const hasProjectWork = () => hasWork() || hasCadWork();
  const [exportUseRetopology, setExportUseRetopology] = createSignal(false);
  /** Compactar el mapa UV al exportar; sin elegir, sí cuando el mapa es para pintar */
  const [exportCompactUv, setExportCompactUv] = createSignal<boolean | undefined>();
  const compactUv = () =>
    exportCompactUv() ?? ((uvInfo()?.mode === "unwrapped" || canUndoUnwrap()) && (uvConfig().layout ?? "paintable") === "paintable");
  const [exportOptions, setExportOptions] = createSignal<ExportOptions>({ ...defaultExportOptions, format: defaultExportFormat() as ExportOptions["format"] });
  // Sin modelo solo sirven los formatos que llevan el esqueleto solo
  createEffect(() => {
    const opts = exportOptions();
    if (!meshLoaded() && skeletonData() && !SKELETON_FORMATS.includes(opts.format)) {
      untrack(() => setExportOptions({ ...opts, format: "glb" }));
    }
  });
  const [lastExport, setLastExport] = createSignal<{ bytes: number; files: string[] } | undefined>();

  // ── Render de una imagen ──
  const [renderSettingsRaw, setRenderSettings] = createPersisted<RenderSettings>("render.settings", defaultRenderSettings);
  // Con opciones nuevas, las guardadas de antes se completan con las de fábrica
  const renderSettings = () => ({ ...defaultRenderSettings, ...renderSettingsRaw() });
  const [renderDir, setRenderDir] = createPersisted<string>("render.dir", "");
  const [renderPreview, setRenderPreview] = createSignal<{ url: string; x: number; y: number; w: number; h: number } | undefined>();
  const [renderProgress, setRenderProgress] = createSignal<number | undefined>();
  const [renderDetail, setRenderDetail] = createSignal<string | undefined>();
  const [renderViewSize, setRenderViewSize] = createSignal({ width: 1280, height: 720 });
  let renderAbort: AbortController | undefined;
  const [canUndoPrintScale, setCanUndoPrintScale] = createSignal(false);

  // Animación: clips con keys por articulación, cuadro actual y reproducción
  const [clips, setClips] = createSignal<AnimationClip[]>([]);
  const [activeClipId, setActiveClipId] = createSignal<string | undefined>();
  const [frame, setFrame] = createSignal(0);
  const [playing, setPlaying] = createSignal(false);
  const [keySelection, setKeySelection] = createSignal<Set<string>>(new Set());
  const [autoKey, setAutoKey] = createSignal(true);
  const [keyInterpolation, setKeyInterpolation] = createSignal<KeyInterpolation>("linear");
  // Línea de tiempo: vista, filtros, papel cebolla, trayectorias, curvas y mezclador
  const [timelineMode, setTimelineMode] = createPersisted<TimelineMode>("timeline.mode", "keys");
  const [onlySelection, setOnlySelection] = createPersisted("timeline.onlySelection", false);
  const [collapsedGroups, setCollapsedGroups] = createSignal<Set<string>>(new Set());
  const [onion, setOnion] = createPersisted<OnionSettings>("timeline.onion", { enabled: false, before: 2, after: 2, step: 2, mesh: false });
  const [showPaths, setShowPaths] = createPersisted("timeline.paths", false);
  const [curveSelection, setCurveSelection] = createSignal<Set<string>>(new Set());
  /** Clip mientras se arrastra en el editor de curvas (sin pasar por el historial) */
  const [clipPreview, setClipPreview] = createSignal<AnimationClip | undefined>();
  const [mixer, setMixer] = createSignal<Mixer>(emptyMixer());
  const [mixerPreview, setMixerPreview] = createSignal<Mixer | undefined>();
  const [selectedLayer, setSelectedLayer] = createSignal<string | undefined>();
  const displayMixer = () => mixerPreview() ?? mixer();
  /** El visor muestra la mezcla de capas en vez del clip activo */
  const mixing = () => displayMixer().enabled && displayMixer().layers.length > 0;
  /** Lo que el rig agrega al esqueleto (ver lib/rig.ts): se guarda en el proyecto */
  const [rigSettings, setRigSettings] = createSignal<RigSettings>(emptyRigSettings());
  /** Articulaciones elegidas en el visor (la activa es viewSettings().selectedBone) */
  const [selectedJoints, setSelectedJoints] = createSignal<number[]>([]);
  const [selectedControl, setSelectedControl] = createSignal<string | undefined>();
  /** Cambia cada vez que el visor muestra otra pose (el panel del hueso la relee) */
  const [poseTick, setPoseTick] = createSignal(0);
  /** Poses guardadas del proyecto */
  const [poseLibrary, setPoseLibrary] = createSignal<StoredPose[]>([]);
  const [transformSpace, setTransformSpace] = createPersisted<TransformSpace>("pose.space", "global");
  const [canPaste, setCanPaste] = createSignal(readPoseClipboard() !== null);
  const [selectedChain, setSelectedChain] = createSignal<string | undefined>();
  /** Restricción elegida en el panel (o en su fila de la línea de tiempo) */
  const [selectedConstraint, setSelectedConstraint] = createSignal<string | undefined>();
  const [autoIk, setAutoIk] = createPersisted("pose.autoIk", { enabled: false, toRoot: false });
  /** El visor, como señal: los efectos de animación lo necesitan listo */
  const [viewer, setViewer] = createSignal<Viewer3D | undefined>();
  /**
   * Herramienta `viewer` del conector (modo en vivo): diagnóstico, captura de
   * la vista real, aceleración GPU y mediciones, para probar el rendimiento en
   * la app (PLAN_RENDIMIENTO)
   */
  const liveViewerAction = async (action: string, args: Record<string, unknown>): Promise<unknown> => {
    const v = viewer();
    switch (action) {
      case "diagnostics":
        return {
          viewer: v?.diagnostics() ?? null,
          gpu: { setting: gpuAcceleration(), using: usingGpuRenderer(), ...gpuStatus(), navigatorGpu: "gpu" in navigator },
          perf: perfReport(args.reset === true),
        };
      case "capture": {
        if (!v) throw new Error("the 3D viewer is not open (it is hidden while designing or in a drawing)");
        const max = typeof args.max_side === "number" ? args.max_side : 1024;
        return { png: v.captureView(max).replace(/^data:image\/png;base64,/, "") };
      }
      case "gpu": {
        const on = args.on === true;
        const changed = gpuAcceleration() !== on;
        setGpuAcceleration(on);
        // Se aplica al recargar: después de contestar
        if (changed || usingGpuRenderer() !== on) setTimeout(() => location.reload(), 400);
        return { on, reloading: changed || usingGpuRenderer() !== on };
      }
      case "benchmark": {
        if (!v) throw new Error("the 3D viewer is not open");
        return await v.benchmark(String(args.kind ?? "frame"));
      }
      case "explode": {
        const value = typeof args.value === "number" ? Math.max(0, Math.min(2, args.value)) : 0;
        if (!cadUi.assemblyMode()) throw new Error("the assembly view is not open");
        const t0 = performance.now();
        cadUi.setAssemblyExplode(value);
        // Lo que tarda el front en correr las piezas (el efecto corre al cambiar el valor)
        await new Promise((r) => requestAnimationFrame(r));
        return { value, ms: Math.round((performance.now() - t0) * 10) / 10 };
      }
      default:
        throw new Error(`unknown viewer action: ${action}`);
    }
  };
  /** Nube de puntos del escáner en edición (Orizon3D) */
  const scanCloud = createScanCloud(viewer, (text) => setStatusMessage(text));

  // UV / Piel de la malla retopologizada
  const [uvConfig, setUvConfig] = createSignal<UvConfig>(defaultUvConfig);
  const [uvInfo, setUvInfo] = createSignal<UvInfo | undefined>();
  const [uvPreview, setUvPreview] = createSignal<UvPreview>("texture");
  /** Materiales de la piel (color, metal/rugosidad, normal, oclusión, emisión) */
  const [skinMaterials, setSkinMaterials] = createSignal<SceneMaterial[]>([]);
  const [skinMaterialInfos, setSkinMaterialInfos] = createSignal<MaterialInfo[]>([]);
  const [checkerTexture, setCheckerTexture] = createSignal<ImageBitmap | undefined>();

  // Malla activa: tras retopologizar, UV, esqueleto y pesos trabajan sobre los
  // quads (lo que se exporta), salvo que se elija volver a la original
  const [activeQuad, setActiveQuad] = createSignal(false);
  const usesQuad = () => activeQuad() && quadMeshLoaded();
  /** El visor muestra los quads: a pedido, o en las etapas que los usan */
  const displayQuad = () =>
    !compareRetopo() &&
    (showQuadMesh() || (usesQuad() && ["uv", "skeleton", "animate"].includes(pipeline.activeStep()))) && !!quadMeshData();

  /** Los pesos ya no corresponden a la malla activa */
  /** Por qué se descartaron los pesos (para explicarlo en Animar) y el error del último cálculo */
  const [weightsNotice, setWeightsNotice] = createSignal<string | undefined>();
  const [autorigError, setAutorigError] = createSignal<string | undefined>();
  const dropWeights = (reason?: string) => {
    if (reason && autorigComplete()) setWeightsNotice(reason);
    setAutorigComplete(false);
    setWeightsData(undefined);
    setPaintMirrorLoaded(false);
    setViewSettings((prev) => ({ ...prev, showWeights: false }));
  };

  /** El backend trasladó el rig a la malla nueva: pesos listos otra vez */
  const keepRig = async () => {
    await reloadWeights();
    setAutorigComplete(true);
  };

  /** Relee los pesos en el orden de vértices del visor (cambia al desplegar UV) */
  const reloadWeights = async () => {
    const weights = decodeWeights(await invoke<ArrayBuffer>("get_weights_data"));
    setWeightsData(weights);
    setPaintMirrorLoaded(false);
  };

  const decodeImage = async (buffer: ArrayBuffer): Promise<ImageBitmap | undefined> =>
    buffer.byteLength > 0 ? createImageBitmap(new Blob([buffer])) : undefined;

  /** Texturas de la piel ya decodificadas, por firma de contenido */
  const skinTextureCache = new Map<string, Promise<ImageBitmap | undefined>>();
  /** Lee del backend la piel actual: estado, atlas, texturas y la malla con UV */
  let skinRequest = 0;
  const refreshSkin = async () => {
    const request = ++skinRequest;
    const info = await invoke<UvInfo | null>("get_uv_info");
    if (request !== skinRequest) return;
    setUvInfo(info ?? undefined);
    if (!info) {
      setSkinMaterials([]);
      setSkinMaterialInfos([]);
      return;
    }
    const [materials, mesh, hashes] = await Promise.all([
      invoke<MaterialInfo[]>("get_skin_materials"),
      invoke<ArrayBuffer>("get_quad_mesh_data"),
      invoke<number[]>("get_skin_texture_hashes").catch(() => [] as number[]),
    ]);
    // Solo las texturas que usa algún material
    const used = new Set(
      materials.flatMap((m) => [
        m.base_color_texture,
        m.metallic_roughness_texture,
        m.normal_texture,
        m.occlusion_texture,
        m.emissive_texture,
      ])
    );
    const count = Math.max(0, ...[...used].map((i) => (i ?? -1) + 1));
    // Lo ya bajado y decodificado se reusa por firma de contenido (solo se piden las que cambiaron)
    const keys = Array.from({ length: count }, (_, index) => (hashes[index] !== undefined ? String(hashes[index]) : undefined));
    const images = await Promise.all(
      Array.from({ length: count }, (_, index) => {
        if (!used.has(index)) return undefined;
        const key = keys[index];
        let entry = key !== undefined ? skinTextureCache.get(key) : undefined;
        if (!entry) {
          entry = invoke<ArrayBuffer>("get_skin_texture", { index }).then(decodeImage);
          if (key !== undefined) {
            skinTextureCache.set(key, entry);
            entry.catch(() => skinTextureCache.delete(key));
          }
        }
        return entry;
      })
    );
    // Otra lectura empezó después: la suya es la que vale (lo bajado queda guardado)
    if (request !== skinRequest) return;
    const usedKeys = new Set(keys.filter((k, i): k is string => k !== undefined && used.has(i)));
    for (const key of [...skinTextureCache.keys()]) if (!usedKeys.has(key)) skinTextureCache.delete(key);
    setSkinMaterials(toSceneMaterials(materials, images));
    setSkinMaterialInfos(materials);
    setQuadMeshData(decodeMesh(mesh));
    if (autorigComplete() && usesQuad()) await reloadWeights();
  };

  // Editor de texturas: la textura abierta (sobre la malla que muestra el
  // visor) y qué fracción del ancho ocupa
  const [textureEditor, setTextureEditor] = createSignal<TextureSelection | undefined>();
  const [editorFraction, setEditorFraction] = createPersisted("textureEditor.fraction", 0.5);
  let splitRef: HTMLDivElement | undefined;
  const resizeEditor = (e: PointerEvent) => {
    const start = editorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setEditorFraction(Math.min(0.8, Math.max(0.2, start + dx / width))));
  };
  /** Los quads se muestran siempre en esta etapa (no se puede elegir la original) */
  const quadForced = () => usesQuad() && ["uv", "skeleton", "animate"].includes(pipeline.activeStep());
  const editorMaterials = () => (displayQuad() ? skinMaterials() : sceneMaterials());
  /** Abre una textura en el editor, sobre la malla original o la retopología */
  const openTextureEditor = (target: "original" | "quad", selection: TextureSelection) => {
    setShowQuadMesh(target === "quad");
    setTextureEditor(selection);
    // En el espacio Materiales las texturas son una pestaña del mismo panel
    if (pipeline.workspace()?.id === "materials") {
      setMaterialEditorOpen(true);
      setMaterialEditorTab("textures");
    }
  };

  // Editar la textura en otras aplicaciones (ver apps/desktop/src/textures.rs)
  type TextureKey = TextureSelection & { target: "original" | "quad" };
  const textureKey = (): TextureKey | undefined => {
    const selection = textureEditor();
    return selection && { target: displayQuad() ? "quad" : "original", ...selection };
  };
  const sameKey = (a?: TextureKey, b?: TextureKey) =>
    !!a && !!b && a.target === b.target && a.material === b.material && a.slot === b.slot;
  /** Textura abierta en GIMP y hora de la última recarga */
  const [externalEdit, setExternalEdit] = createSignal<{ key: TextureKey; lastUpdate: string | null }>();
  const stopExternalEdit = () => {
    if (!externalEdit()) return;
    setExternalEdit(undefined);
    invoke("stop_texture_watch").catch(() => {});
  };
  // Otra textura, otra malla o editor cerrado: se deja de seguir el archivo
  createEffect(() => {
    const edit = externalEdit();
    if (edit && !sameKey(edit.key, textureKey())) stopExternalEdit();
  });

  /** Relee las imágenes después de cambiar una textura (las dos pieles si comparten) */
  const reloadTextures = async () => {
    await loadSceneAppearance();
    if (uvInfo()) await refreshSkin();
  };

  /** Nombre de archivo sugerido para una textura */
  const textureFileName = (key: TextureKey, ext: string) => {
    const materials = key.target === "quad" ? skinMaterials() : sceneMaterials();
    const material = materials[key.material]?.name || `material${key.material + 1}`;
    const slot = TEXTURE_SLOTS.find((s) => s.slot === key.slot)?.label ?? key.slot;
    const base = (fileName() ?? "modelo").replace(/\.[^.]+$/, "");
    return `${base} - ${material} - ${slot}${ext === "layout" ? " - malla UV" : ""}.${ext === "layout" ? "png" : ext}`
      .replace(/[\\/:*?"<>|]/g, "_");
  };

  const handleTextureExport = async (kind: TextureExportKind) => {
    const key = textureKey();
    if (!key) return;
    const ext = kind === "layout" ? "png" : kind;
    const names: Record<TextureExportKind, string> = {
      xcf: "GIMP",
      psd: "Photoshop / Krita",
      png: t("Imagen PNG"),
      layout: t("Malla UV (PNG)"),
    };
    const path = await save({ defaultPath: textureFileName(key, kind), filters: [{ name: names[kind], extensions: [ext] }] });
    if (!path) return;
    try {
      setIsProcessing(true);
      setStatusMessage(t("Exportando textura..."));
      await invoke("export_texture", { key, path, layoutOnly: kind === "layout" });
      setStatusMessage(t("Textura exportada: {path}", { path }));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    } finally {
      setIsProcessing(false);
    }
  };

  const handleTextureImport = () =>
    undoable(async (done) => {
      const key = textureKey();
      if (!key) return;
      const path = await open({
        multiple: false,
        filters: [{ name: t("Imágenes y capas"), extensions: ["xcf", "psd", "png", "jpg", "jpeg", "webp"] }],
      });
      if (!path || Array.isArray(path)) return;
      try {
        setIsProcessing(true);
        setStatusMessage(t("Importando textura..."));
        await invoke("import_texture", { key, path });
        done(t("Importar textura"));
        await reloadTextures();
        setStatusMessage(t("Textura reemplazada (las capas de la malla UV se ignoran)"));
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
      }
    });

  const handleTextureEditExternally = async () => {
    const key = textureKey();
    if (!key) return;
    try {
      setStatusMessage(t("Abriendo en GIMP..."));
      const path = await invoke<string>("edit_texture_externally", { key, format: "xcf" });
      setExternalEdit({ key, lastUpdate: null });
      setStatusMessage(t("Editando {path}: guarda en GIMP (Ctrl+S) y la textura se recarga sola", { path }));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  // Avisos del seguimiento del archivo editado afuera
  const unlistenTexture = [
    listen("texture-updated", async () => {
      try {
        await reloadTextures();
      } catch (e) {
        console.error("Texture reload error:", e);
        setStatusMessage(t("No se pudo recargar la textura desde GIMP: {e}", { e: tBackend(String(e)) }));
        return;
      }
      const time = new Date().toLocaleTimeString();
      setExternalEdit((prev) => prev && { ...prev, lastUpdate: time });
      setStatusMessage(t("Textura recargada desde GIMP ({time})", { time }));
    }),
    listen<{ message: string }>("texture-update-failed", (e) => {
      setStatusMessage(t("No se pudo recargar la textura: {e}", { e: tBackend(e.payload.message) }));
    }),
  ];
  onCleanup(() => unlistenTexture.forEach((p) => p.then((unlisten) => unlisten())));

  /** Materiales del visor: los de la piel sobre los quads (con la vista
   * "textura"), si no los del archivo de origen */
  const noMaterials: SceneMaterial[] = [];
  const viewerMaterials = createMemo(() => {
    if (!displayQuad()) return sceneMaterials();
    return uvInfo() && uvPreview() === "texture" ? skinMaterials() : noMaterials;
  });

  /** Tablero sobre los quads para ver la distorsión de las UV */
  const viewerTextures = (): MeshTextures | undefined =>
    displayQuad() && uvInfo() && uvPreview() === "checker" ? { base: checkerTexture() } : undefined;

  const handleUvPreview = async (preview: UvPreview) => {
    if (preview === "checker" && !checkerTexture()) {
      try {
        setCheckerTexture(await decodeImage(await invoke<ArrayBuffer>("get_checker_texture")));
      } catch (e) {
        console.error("Checker texture error:", e);
        setStatusMessage(t("No se pudo generar el tablero de UV: {e}", { e: tBackend(String(e)) }));
        return;
      }
    }
    setUvPreview(preview);
    setShowQuadMesh(true);
  };

  /** Descarta la retopología: ya no corresponde a la geometría actual */
  const clearQuadMesh = () => {
    setUvInfo(undefined);
    setSkinMaterials([]);
    setQuadMeshData(undefined);
    setQuadMeshLoaded(false);
    setQuadMeshInfo({ vertices: 0, quads: 0 });
    setQuadQuality(undefined);
    setQuadObjects([]);
    setHiddenQuadObjects([]);
    setShowQuadMesh(false);
    setExportUseRetopology(false);
    setActiveQuad(false);
  };

  // Config
  const [autorigConfig, setAutorigConfig] = createSignal<AutorigConfig>({
    quality: "default",
    diffusionWeight: 1.0,
    maxInfluences: 4,
  });

  // View settings (la navegación de notebook se recuerda entre sesiones)
  const [trackpadNavigation, setTrackpadNavigation] = createPersisted("view.trackpadNavigation", false);
  const [viewSettings, setViewSettings] = createSignal<ViewSettings>({
    trackpadNavigation: trackpadNavigation(),
    showMesh: true,
    showWireframe: false,
    showSkeleton: true,
    showWeights: false,
    selectedBone: -1,
    showTextures: true,
    xray: false,
    xrayAlpha: 0.35,
    boneDisplay: "octahedral",
  });

  // Sombreado por sección, como cada espacio de trabajo con su propio visor:
  // el esqueleto se ve dentro del modelo translúcido, sin piel y con pesos
  type Shading = Pick<ViewSettings, "showMesh" | "showWireframe" | "showTextures" | "xray" | "showWeights">;
  const DEFAULT_SHADING: Shading = { showMesh: true, showWireframe: false, showTextures: true, xray: false, showWeights: false };
  const SECTION_SHADING: Partial<Record<PipelineStepId, Shading>> = {
    skeleton: { ...DEFAULT_SHADING, showTextures: false, xray: true, showWeights: true },
  };
  const [shadingBySection, setShadingBySection] = createPersisted<Partial<Record<PipelineStepId, Shading>>>(
    "view.shadingBySection",
    {}
  );
  const shadingOf = (v: ViewSettings): Shading => ({
    showMesh: v.showMesh,
    showWireframe: v.showWireframe,
    showTextures: v.showTextures,
    xray: v.xray,
    showWeights: v.showWeights,
  });
  createEffect(
    on(
      () => pipeline.activeStep(),
      (step, prev) => {
        untrack(() => {
          if (prev !== undefined) setShadingBySection({ ...shadingBySection(), [prev]: shadingOf(viewSettings()) });
          const next = shadingBySection()[step] ?? SECTION_SHADING[step] ?? DEFAULT_SHADING;
          setViewSettings((v) => ({ ...v, ...next }));
        });
      }
    )
  );

  // Skeleton transform
  const defaultTransform: SkeletonTransform = { scale: 1, translation: [0, 0, 0], rotation: [0, 0, 0] };
  const [skeletonTransform, setSkeletonTransform] = createSignal<SkeletonTransform>({ ...defaultTransform });
  // Edición del esqueleto
  const [symmetricEdit, setSymmetricEdit] = createSignal(true);
  // Pincel de pesos (el hueso es el seleccionado)
  const [paintConfig, setPaintConfig] = createSignal<Omit<PaintSettings, "bone">>({
    mode: "add",
    radius: 0.04,
    strength: 0.3,
    mirror: true,
  });
  const [paintMirrorLoaded, setPaintMirrorLoaded] = createSignal(false);
  const [fitInfo, setFitInfo] = createSignal<SkeletonFitInfo | undefined>();
  const [bodyPlan, setBodyPlan] = createSignal<BodyPlan | undefined>();
  const [boneEditMode, setBoneEditMode] = createSignal(false);

  // Active tool
  const [activeTool, setActiveTool] = createSignal<ToolId>("select");

  // Repair state
  const [repairAnalysisConfig, setRepairAnalysisConfig] = createSignal<RepairAnalysisConfig>({
    checkSelfIntersections: false,
  });
  const [repairOptions, setRepairOptions] = createSignal<RepairOptions>({
    mergeDuplicates: true,
    removeDegenerates: true,
    fixNormals: true,
    fixNonManifold: true,
    orientOutward: true,
    removeSmallComponents: false,
    fillHoles: true,
    maxHoleEdges: 0,
    refineFill: true,
    resolveIntersections: false,
  });
  const [diagnostics, setDiagnostics] = createSignal<MeshDiagnostics | undefined>();
  const [repairResult, setRepairResult] = createSignal<RepairResult | undefined>();
  const [canUndoRepair, setCanUndoRepair] = createSignal(false);
  /** Se desplegó la malla original (sin retopología) y se puede volver atrás */
  const [canUndoUnwrap, setCanUndoUnwrap] = createSignal(false);

  // Print3D state
  const [meshAnalysis, setMeshAnalysis] = createSignal<MeshAnalysis | undefined>();
  const [subdivideResult, setSubdivideResult] = createSignal<SubdivideResult | undefined>();
  const [printPresets, setPrintPresets] = createSignal<PrintPresets | undefined>();
  const [printPrep, setPrintPrep] = createSignal<PrepSettings>(defaultPrep);
  // Pieles imprimibles: la zona de caras (la guarda el backend), la biblioteca de imágenes y la elegida
  const [skinZone, setSkinZone] = createSignal<SkinZone | undefined>();
  /** Caras de la zona y protegidas (llegan en binario, solo cuando cambian) */
  const [skinZoneFaces, setSkinZoneFaces] = createSignal<{ faces: Uint32Array; protected: Uint32Array }>();
  const [skinPicking, setSkinPicking] = createSignal(false);
  const [skinPickTarget, setSkinPickTarget] = createSignal<"zone" | "protected">("zone");
  const [skinLibrary, setSkinLibrary] = createSignal<SkinPattern[]>([]);
  const [skinImage, setSkinImage] = createSignal<SkinImageSettings>(defaultSkinImage);
  // Pincel de intensidad: encendido, sus opciones y la intensidad por vértice (`null` = todo al 100 %)
  const [skinMaskPainting, setSkinMaskPainting] = createSignal(false);
  const [skinBrush, setSkinBrush] = createSignal<MaskPaintSettings>({ mode: "subtract", radius: 0.05, strength: 0.5 });
  const [skinMask, setSkinMask] = createSignal<Float32Array | null>(null);
  // Planos de corte a mano: se dibujan en el visor mientras se eligen
  const cutPlaneQuads = createMemo(() => {
    const prep = printPrep();
    const data = meshData();
    const dims = meshAnalysis()?.dimensions;
    if (prep.cutStrategy !== "manual" || !data || !dims || pipeline.activeStep() !== "print3d") return undefined;
    const b = uiBounds(data.positions);
    const size = [0, 1, 2].map((k) => b.max[k] - b.min[k]);
    // Mm por unidad de la escena: lo que mide el modelo en mm sobre lo que mide en la escena
    const k = size[0] > 1e-9 ? dims[0] / size[0] : size[2] > 1e-9 ? dims[2] / size[2] : 1;
    return (prep.cuts ?? []).map((c) => ({ corners: planeQuad(b, c, k).corners as [number, number, number][] }));
  });
  // Ver las piezas del corte separadas y de colores, en lugar del modelo
  const [piecesViewOn, setPiecesViewOn] = createSignal(false);
  const [piecesExplode, setPiecesExplode] = createSignal(0.5);
  const [piecesViewBusy, setPiecesViewBusy] = createSignal(false);
  // Una placa de la distribución vista en 3D en el visor
  const [plateViewIndex, setPlateViewIndex] = createSignal<number | null>(null);
  const [plateViewBusy, setPlateViewBusy] = createSignal(false);
  const [plateViewData, setPlateViewData] = createSignal<MeshData | undefined>();
  const [piecesViewData, setPiecesViewData] = createSignal<MeshData | undefined>();
  const [skinEstimate, setSkinEstimate] = createSignal<SkinEstimate | undefined>();
  // Vista previa del relieve: una malla con menos detalle que se ve en lugar del modelo
  const [skinPreviewOn, setSkinPreviewOn] = createSignal(false);
  const [skinPreviewBusy, setSkinPreviewBusy] = createSignal(false);
  const [skinPreviewData, setSkinPreviewData] = createSignal<MeshData | undefined>();
  const [fabInfo, setFabInfo] = createSignal<FabInfo | undefined>();
  const [printReadiness, setPrintReadiness] = createSignal<Readiness | undefined>();
  const [printOrientations, setPrintOrientations] = createSignal<OrientationOption[] | undefined>();
  const [jointsReport, setJointsReport] = createSignal<JointsReport | undefined>();
  const [materialEstimate, setMaterialEstimate] = createSignal<MaterialEstimate | undefined>();
  const [plateResult, setPlateResult] = createSignal<PlateResult | undefined>();
  const [prepareReport, setPrepareReport] = createSignal<PrepareReport | undefined>();
  const [platePreview, setPlatePreview] = createSignal<PlatePreview | undefined>();

  // Viewer ref
  let viewerRef: Viewer3D | undefined;

  // Context panel visibility
  const [showContextPanel, setShowContextPanel] = createSignal(true);
  // Cuatro vistas (principal, superior, frontal y derecha); se recuerda entre sesiones
  const [quadView, setQuadView] = createPersisted("view.quad", false);
  createEffect(() => viewer()?.setQuadView(quadView() && !showCad()));
  // Ajuste al mover con el gizmo: ninguno, a la grilla o a los vértices
  const [gizmoSnap, setGizmoSnap] = createPersisted<"off" | "grid" | "vertex">("view.gizmoSnap", "off");
  createEffect(() => viewer()?.setGizmoSnap(gizmoSnap()));

  // Grid visibility
  const [showGrid, setShowGrid] = createSignal(true);

  // ─── Nodos del archivo (Outliner) ─────────────────────────────────────────

  /** Nodos del archivo ocultos en el visor y el elegido (índices de `sceneStructure().nodes`) */
  const [hiddenFileNodes, setHiddenFileNodes] = createSignal<number[]>([]);
  const [selectedFileNode, setSelectedFileNode] = createSignal<number | undefined>();
  /** Objetos de la malla de quads ocultos (con los quads a la vista, las partes elegidas son objetos de su piel) */
  const [hiddenQuadObjects, setHiddenQuadObjects] = createSignal<number[]>([]);
  /** El nodo y todo lo que cuelga de él */
  /** Partes elegidas además de la principal (clic con Shift o recuadro) */
  const [extraFileNodes, setExtraFileNodes] = createSignal<number[]>([]);
  const pickedNodes = (): number[] => {
    const main = selectedFileNode();
    return main === undefined ? [] : [main, ...extraFileNodes()];
  };
  const pickNodes = (nodes: number[], mode: "set" | "add" | "remove" | "toggle") => {
    const current = pickedNodes();
    const next =
      mode === "set"
        ? nodes
        : mode === "add"
          ? [...current, ...nodes.filter((n) => !current.includes(n))]
          : mode === "remove"
            ? current.filter((n) => !nodes.includes(n))
            : [...current.filter((n) => !nodes.includes(n)), ...nodes.filter((n) => !current.includes(n))];
    setSelectedFileNode(next[0]);
    setExtraFileNodes(next.slice(1));
    if (next.length === 1) {
      const node = displayQuad() ? undefined : sceneStructure()?.nodes[next[0]];
      const name = displayQuad() ? quadObjectName(next[0]) : node?.name || t("nodo {n}", { n: next[0] });
      setStatusMessage(t("Nodo del archivo: {name}", { name }));
    } else if (next.length > 1) setStatusMessage(t("{n} partes elegidas", { n: next.length }));
  };

  const nodeSubtree = (index: number): number[] => {
    const nodes = sceneStructure()?.nodes ?? [];
    const out: number[] = [];
    const stack = [index];
    while (stack.length > 0) {
      const n = stack.pop()!;
      if (out.includes(n) || !nodes[n]) continue;
      out.push(n);
      stack.push(...nodes[n].children);
    }
    return out;
  };
  createEffect(() => viewer()?.setHiddenNodes(displayQuad() ? hiddenQuadObjects() : hiddenFileNodes().flatMap(nodeSubtree)));
  // En Animar la malla se mueve con el rig y el resaltado quedaría quieto
  createEffect(() => {
    const nodes = pickedNodes();
    viewer()?.setHighlightedNodes(animating() ? [] : displayQuad() ? nodes : [...new Set(nodes.flatMap(nodeSubtree))]);
  });
  // Otra malla a la vista: lo elegido era de la otra (nodos del archivo u objetos de quads)
  createEffect(
    on(displayQuad, () => {
      setSelectedFileNode(undefined);
      setExtraFileNodes([]);
    }, { defer: true })
  );
  // Otro archivo: los índices de nodo ya no son los mismos
  createEffect(
    on(fileName, () => {
      setHiddenFileNodes([]);
      setSelectedFileNode(undefined);
    }, { defer: true })
  );

  const toggleFileNode = (index: number) =>
    setHiddenFileNodes((list) => (list.includes(index) ? list.filter((n) => n !== index) : [...list, index]));

  /** Relee la malla después de editar nodos: el rig y la retopología ya no le corresponden */
  const afterSceneEdit = async (reason: string) => {
    setMeshData(await fetchMeshData());
    if (quadMeshLoaded()) clearQuadMesh();
    dropWeights(reason);
  };

  const sendSceneEdit = async (d: SceneEdit) => {
    if (d.op === "remove") {
      await busy(t("Borrando {name}...", { name: d.name }), () => invoke("remove_scene_node", { node: d.node }));
    } else {
      await busy(t("Moviendo {name}...", { name: d.name }), () =>
        invoke("set_scene_node_transform", { node: d.node, translation: d.after.translation, rotation: d.after.rotation, scale: d.after.scale })
      );
    }
    await afterSceneEdit(d.op === "remove" ? t("Borraste {name} del modelo", { name: d.name }) : t("Moviste {name}", { name: d.name }));
  };

  const undoSceneEdit = async (d: SceneEdit) => {
    await busy(t("Deshaciendo..."), () => invoke("undo_scene_edit"));
    await afterSceneEdit(d.op === "remove" ? t("Volvió {name}", { name: d.name }) : t("{name} volvió a su lugar", { name: d.name }));
  };

  /** Borra la geometría del nodo (y de sus hijos): sale de la malla y de lo exportado */
  const deleteFileNode = async (index: number) => {
    const name = sceneStructure()?.nodes[index]?.name || t("nodo {n}", { n: index });
    try {
      await history.execute(t("Borrar {name}", { name }), { kind: "sceneEdit", data: { op: "remove", node: index, name } });
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      return;
    }
    const removed = new Set(nodeSubtree(index));
    setHiddenFileNodes((list) => list.filter((n) => !removed.has(n)));
    if (selectedFileNode() !== undefined && removed.has(selectedFileNode()!)) setSelectedFileNode(undefined);
    setStatusMessage(t("{name} borrado del modelo (también de lo que se exporte). Ctrl+Z lo trae de vuelta", { name }));
  };

  /** Transformación local de un nodo del archivo (pestaña Objeto) */
  const transformFileNode = async (index: number, after: NodeTransform) => {
    const node = sceneStructure()?.nodes[index];
    if (!node) return;
    const name = node.name || t("nodo {n}", { n: index });
    const before: NodeTransform = { translation: node.translation, rotation: node.rotation, scale: node.scale };
    try {
      await history.execute(t("Mover {name}", { name }), { kind: "sceneEdit", data: { op: "transform", node: index, name, before, after } });
      setStatusMessage(t("{name}: transformación cambiada (el rig y la retopología se descartan)", { name }));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  // ─── El diseño en el Outliner ─────────────────────────────────────────────
  // El árbol de operaciones de Diseñar va dentro del Outliner (se crea una vez)
  const featureTree = <FeatureTree store={cad} ui={cadUi} />;
  /** Planos, operaciones y piezas del diseño paramétrico para el Outliner */
  const cadOutline = (): CadOutline | undefined => {
    const doc = cad.doc();
    if (!doc) return undefined;
    const picks = cadUi.picks();
    const hiddenRefs = cadUi.hiddenSketches();
    const rollback = doc.rollback ?? null;
    const planes: CadOutlineItem[] = (["xy", "xz", "yz"] as const).map((id) => ({
      id: `plane-${id}`,
      type: "plane",
      label: PLANE_LABELS[id],
      visible: cadUi.showPlanes() && !cadUi.hiddenPlanes().includes(id),
      selected: picks.some((p) => p.kind === "plane" && p.plane === id),
      hint: t("Plano base del diseño"),
    }));
    doc.features.forEach((f, i) => {
      const kind = f.kind.type;
      if (kind !== "plane" && kind !== "axis" && kind !== "point") return;
      const state = cad.stateOf(f.id);
      const muted = !!f.suppressed || (rollback !== null && i >= rollback) || state?.state === "rolled_back";
      planes.push({
        id: `cad-${f.id}`,
        type: kind,
        label: f.name,
        visible: !hiddenRefs.includes(f.id),
        selected: cad.selected() === f.id || picks.some((p) => p.kind === "refplane" && p.feature === f.id),
        deletable: true,
        muted,
        error: state?.state === "error",
        hint: state?.state === "error" ? state.message : muted ? (f.suppressed ? t("Suprimida") : t("Después de la barra de retroceso")) : undefined,
      });
    });
    return { planes, featureTree, featureCount: doc.features.length };
  };

  /** Operación que reemplazó a la pieza (un corte que la partió o una unión), si fue así */
  const replacedEntry = (part: PartId) => cad.result()?.replaced?.find((r) => r.from.some((x) => partKey(x.id) === partKey(part)));
  /** Las piezas de hoy que salieron de `part` (siguiendo cortes y uniones) */
  const piecesOf = (part: PartId, depth = 0): PartId[] => {
    const parts = cad.result()?.parts ?? [];
    if (parts.some((p) => partKey(p.id) === partKey(part))) return [part];
    const r = depth < 64 ? replacedEntry(part) : undefined;
    return r ? [...new Map(r.into.flatMap((x) => piecesOf(x, depth + 1)).map((x) => [partKey(x), x])).values()] : [];
  };
  /** Objetos de las piezas que salieron de una tachada */
  const piecesObjects = (part: PartId) => {
    const pieces = piecesOf(part);
    return objects().filter((o) => pieces.some((p) => isPartObject(o, cad.resultTab(), p)));
  };
  /** La pieza del objeto en el recálculo que se ve (no está si es de otra pestaña o ya no existe) */
  const partView = (o: SceneObject | undefined) =>
    isCadObject(o) && studioOf(o) === cad.resultTab() ? cad.result()?.parts.find((p) => partKey(p.id) === partKey(o.source.part)) : undefined;
  /**
   * Pieza oculta con el ojo (en Diseñar, en el Outliner o en el ensamble): es
   * una sola marca guardada en el diseño, así que queda oculta en todos los
   * espacios, no solo en el que se ocultó
   */
  const partObjectHidden = (o: SceneObject | undefined) => {
    const view = partView(o);
    return !!view && partHidden(cad.committed(), view);
  };
  /** La pestaña de la pieza, si es otra que la que se ve y todavía existe */
  const otherTab = (o: CadObject) => (studioOf(o) === cad.resultTab() ? undefined : cad.tabs().tabs.find((x) => x.id === studioOf(o)));
  /**
   * El objeto es de la pestaña abierta: cada pestaña tiene su Outliner y su
   * escena propios, sin nada de las otras. Son suyas sus piezas y, en un
   * ensamble, las piezas que tiene puestas; un modelo importado no es de
   * ninguna pestaña y sale en todas.
   */
  const ownedByTab = (o: SceneObject) => {
    if (!isCadObject(o)) return true;
    const open = cad.tabs().active;
    if (studioOf(o) === open) return true;
    if (cad.activeTab()?.kind !== "assembly") return false;
    return (cad.doc()?.assembly?.instances ?? []).some(
      (inst) => !inst.suppressed && instanceStudio(inst) === studioOf(o) && splitTabFeature(inst.part.feature)[1] === o.source.part.feature && inst.part.index === o.source.part.index,
    );
  };
  /** Tachada: partida o unida en su pestaña (solo se sabe en la que se ve) */
  const replacedObject = (o: SceneObject | undefined) => isCadObject(o) && studioOf(o) === cad.resultTab() && !partView(o) ? replacedEntry(o.source.part) : undefined;

  /** Filas de los objetos para el Outliner (las piezas que ya no están y nunca tuvieron malla no salen; las reemplazadas, tachadas) */
  /** Piezas con algo suyo elegido en el visor (una cara o una arista): su fila se marca en el Outliner */
  const pickedParts = createMemo(() => {
    const parts = cad.result()?.parts ?? [];
    const keys = new Set<string>();
    for (const p of cadUi.picks()) {
      const inside = (i: number, [a, b]: [number, number]) => i >= a && i < b;
      const part = p.kind === "face" ? parts.find((x) => inside(p.face, x.faces)) : p.kind === "edge" ? parts.find((x) => inside(p.edge, x.edges)) : undefined;
      if (part) keys.add(partKey(part.id));
    }
    return keys;
  });
  const objectRows = (): ObjectRow[] => {
    const doc = cad.committed();
    const parts = cad.result()?.parts ?? [];
    const active = activeObjectId();
    return objects().flatMap((o): ObjectRow[] => {
      // Lo de otra pestaña no sale en el Outliner de esta
      if (!ownedByTab(o)) return [];
      const isActive = o.id === active;
      // Lo hecho sobre la malla: del historial vivo (activo) o del guardado (los demás)
      const trail = isActive ? (history.current(), history.trail()) : savedTrail(o.history);
      const modifications: SceneNode[] = trail.filter(isGeometryStep).map((node) => ({
        id: `mod-${o.id}-${node.id}`,
        type: "feature",
        label: node.description,
        visible: true,
        expanded: false,
        selected: false,
        readonly: true,
        children: [],
        hint: isCadObject(o) ? t("Se rehace sola si la pieza cambia en el diseño") : undefined,
      }));
      if (isCadObject(o)) {
        const tab = cad.tabs().tabs.find((x) => x.id === studioOf(o));
        // De otra pestaña que sigue: se ve tal cual (su pieza no está en el recálculo de esta)
        const other = otherTab(o);
        // En un ensamble no: cada pieza puesta tiene su propia fila (`instanceRows`)
        if (other && inDesign() && cad.activeTab()?.kind === "assembly") return [];
        if (other) {
          return [{
            id: `obj-${o.id}`,
            type: "part",
            label: o.name,
            tab: { id: other.id, name: tBackend(other.name) },
            active: isActive,
            modifications,
            meshLabel: t("Malla generada"),
            selected: isActive || extraObjects().includes(o.id),
            visible: inDesign() ? true : isActive ? viewSettings().showMesh : !hiddenGhosts().includes(o.id),
            readonly: inDesign() || (!isActive && !o.ui),
            // Se borra desde su pestaña (ahí se sabe si borrar la pieza del diseño)
            deletable: false,
            muted: inDesign(),
            hint: inDesign() ? t("Pieza de «{tab}»: clic para ir a esa pestaña", { tab: tBackend(other.name) }) : t("Pieza de «{tab}»", { tab: tBackend(other.name) }),
          }];
        }
        const i = parts.findIndex((p) => isPartObject(o, cad.resultTab(), p.id));
        const view = parts[i];
        // Partida por un corte o unida con otras: tachada; un clic elige lo que salió de ella
        const replaced = replacedObject(o);
        if (replaced && !isActive) {
          const into = piecesObjects(o.source.part).map((x) => x.name);
          return [{
            id: `obj-${o.id}`,
            type: "part",
            label: o.name,
            tab: tab && { id: tab.id, name: tBackend(tab.name) },
            active: false,
            modifications,
            selected: false,
            visible: false,
            readonly: true,
            deletable: false,
            struck: true,
            hint: (() => {
              const joined = replaced.from.length > 1;
              const n = into.length;
              if (n === 0) return joined ? t("Unida con otras: clic elige esa") : t("Partida: clic elige esa");
              const list = into.join(", ");
              if (n === 1) return joined ? t("Unida con otras en {list}: clic elige esa", { list }) : t("Partida en {list}: clic elige esa", { list });
              return joined ? t("Unida con otras en {list}: clic elige esas", { list }) : t("Partida en {list}: clic elige esas", { list });
            })(),
          }];
        }
        if (!view && !materialized(o, active)) return [];
        return [{
          id: `obj-${o.id}`,
          type: "part",
          label: o.name,
          tab: tab && { id: tab.id, name: tBackend(tab.name) },
          active: isActive,
          modifications,
          meshLabel: t("Malla generada"),
          selected: isActive || extraObjects().includes(o.id) || (!!view && pickedParts().has(partKey(view.id))),
          visible: inDesign() ? !view || !partHidden(doc, view) : !partObjectHidden(o) && (isActive ? viewSettings().showMesh : !hiddenGhosts().includes(o.id)),
          readonly: inDesign() ? !view : !isActive && !o.ui,
          deletable: true,
          // En Diseñar: botón de imprimir que la lleva a Fabricar
          fabricable: inDesign() && !!view,
          color: view ? partColor(doc, view, i) : undefined,
          colorEditable: !!view,
          muted: !view,
          hint: view
            ? t("Pieza del diseño · {vol} cm³", { vol: (view.volume / 1000).toLocaleString(locale(), { maximumFractionDigits: 2 }) })
            : t("Ya no está en el diseño: queda la última malla"),
        }];
      }
      // En Diseñar un modelo importado se ve como modelo de referencia (uno a la vez):
      // su ojo es el del botón del visor; el de otro lo pone como referencia
      const reference = inDesign() && o.id === scanObjectId();
      return [{
        id: `obj-${o.id}`,
        type: "mesh",
        label: o.name,
        active: isActive,
        modifications,
        selected: isActive || extraObjects().includes(o.id),
        visible: inDesign() ? reference && cadUi.scanVisible() : isActive ? viewSettings().showMesh : !hiddenGhosts().includes(o.id),
        readonly: inDesign() ? !cad.doc() || !materialized(o, active) : !isActive && !o.ui,
        deletable: true,
        hint: inDesign()
          ? reference
            ? t("Modelo de referencia del diseño")
            : t("Ojo: verlo como modelo de referencia")
          : isActive
            ? undefined
            : o.ui
              ? t("Clic para trabajar con este objeto")
              : t("Sin malla todavía: clic para trabajar con este objeto"),
      }];
    });
  };

  /**
   * En un ensamble, cada pieza puesta va en su propia fila (`inst-<n>`): clic
   * la elige como en el visor, el ojo la oculta, el de rayos X la deja
   * translúcida y la papelera la saca del ensamble. Las compradas (motores,
   * placas, imanes de la biblioteca) salen igual.
   */
  const instanceRows = (): ObjectRow[] => {
    if (!inDesign() || cad.activeTab()?.kind !== "assembly") return [];
    const doc = cad.doc();
    const parts = cad.result()?.parts ?? [];
    return (doc?.assembly?.instances ?? []).filter((inst) => inst.id < INLINE_BASE).map((inst): ObjectRow => {
      const i = parts.findIndex((p) => partKey(p.id) === partKey(inst.part));
      const view = parts[i];
      const tab = cad.tabs().tabs.find((x) => x.id === instanceStudio(inst));
      return {
        id: `inst-${inst.id}`,
        type: "part",
        label: inst.name,
        tab: tab && { id: tab.id, name: tBackend(tab.name) },
        active: false,
        selected: cadUi.asmPicked().includes(inst.id),
        visible: !inst.hidden,
        ghost: !!inst.ghost,
        deletable: true,
        muted: !!inst.suppressed,
        color: inst.color ?? (view ? partColor(doc, view, i) : undefined),
        colorEditable: true,
        hint: inst.suppressed ? t("Suprimida") : view?.purchased ? t("Pieza comprada: no se fabrica") : undefined,
      };
    });
  };
  /** `inst-<n>` → instancia del ensamble */
  const instanceOfNode = (nodeId: string): number | undefined => {
    const m = /^inst-(\d+)$/.exec(nodeId);
    return m ? Number(m[1]) : undefined;
  };

  /** `obj-<n>` → objeto */
  const objectOfNode = (nodeId: string): SceneObject | undefined => {
    const m = /^obj-(\d+)$/.exec(nodeId);
    return m ? objects().find((o) => o.id === Number(m[1])) : undefined;
  };
  const cadFeatureOfNode = (nodeId: string): number | undefined => {
    const m = /^cad-(\d+)$/.exec(nodeId);
    return m ? Number(m[1]) : undefined;
  };

  // ─── Objetos ──────────────────────────────────────────────────────────────

  /** Espacios que trabajan sobre la malla del objeto activo */
  const meshWorkspace = () => ["prepare", "materials", "rig", "print", "render"].includes(pipeline.workspace()?.id ?? "");

  /** Interfaz vacía: un objeto que todavía no tiene modelo */
  const EMPTY_OBJECT_UI = JSON.stringify({ model: false });

  /**
   * Deja activo el objeto `id`: el actual guarda su interfaz e historial, el
   * backend intercambia los modelos y la interfaz se pone como estaba la del
   * otro. Fuera de Diseñar, una pieza del diseño se asegura su malla.
   */
  let switchingObject: Promise<void> = Promise.resolve();
  const activateObject = (id: number, ensureMesh = !inDesign()) =>
    (switchingObject = switchingObject.then(async () => {
      if (id !== activeObjectId()) {
        if (operations > 0) return void setStatusMessage(t("Espera a que termine la operación para cambiar de objeto"));
        const current = activeObjectId();
        const ui = projectUi(false);
        const saved = history.save();
        try {
          await busy(t("Cambiando de objeto..."), () => invoke("object_activate", { id }));
        } catch (e) {
          return void setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        }
        const target = objects().find((o) => o.id === id);
        setObjects((list) =>
          list.map((o) =>
            o.id === current ? { ...o, ui, history: saved, rev: (o.rev ?? 0) + 1 } : o.id === id ? { ...o, ui: undefined, history: undefined } : o
          )
        );
        setActiveObjectId(id);
        setSwitching(true);
        try {
          await restoreProjectUi(target?.ui ?? EMPTY_OBJECT_UI, true);
          if (!target?.ui) {
            setSceneStructure(undefined);
            setSceneMaterials([]);
            setMeshInfo({ vertices: 0, faces: 0, format: "" });
          }
          loadObjectHistory(target?.history);
          setFileName(target?.name);
        } finally {
          setSwitching(false);
        }
      }
      if (ensureMesh) await ensureCadMesh();
    }));

  /** Historial del objeto que pasa a estar activo: lo que ya no se puede deshacer queda como hito */
  const loadObjectHistory = (saved: SceneObject["history"]) => {
    history.load(saved, ["sceneEdit"]);
    history.seal((step) => step.kind === "snapshot" && !snapshotUi.has((step.data as { id: number }).id));
  };

  /** Objeto nuevo y activo (vacío): para importar o escanear un modelo */
  const newObject = async (name: string, source: SceneObject["source"]) => {
    const id = nextObjectId(objects());
    setObjects((list) => [...list, { id, name, source }]);
    await activateObject(id, false);
    return id;
  };

  /**
   * Dónde va un modelo que se importa o se escanea: un objeto nuevo, salvo que
   * el activo sea importado y todavía no tenga malla (un esqueleto solo: sus
   * animaciones pasan al modelo, como siempre)
   */
  const objectForNewModel = async (name: string): Promise<{ id: number; created: boolean }> => {
    await adoptCurrentModel();
    const active = activeObject();
    if (active && active.source.kind === "import" && !meshLoaded()) {
      setObjects((list) => list.map((o) => (o.id === active.id ? { ...o, name } : o)));
      return { id: active.id, created: false };
    }
    return { id: await newObject(name, { kind: "import" }), created: true };
  };

  /** Borra un objeto; si era el activo, queda sin modelo */
  const removeObject = async (id: number) => {
    await switchingObject;
    try {
      await invoke("object_remove", { id });
    } catch (e) {
      return setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
    const was = objects().find((o) => o.id === id);
    if (was?.history) dropSnapshotsOf(was.history);
    setObjects((list) => list.filter((o) => o.id !== id));
    if (activeObjectId() === id) {
      setActiveObjectId(undefined);
      resetHistory();
      await restoreProjectUi(EMPTY_OBJECT_UI, true);
      setSceneStructure(undefined);
      setSceneMaterials([]);
      setMeshInfo({ vertices: 0, faces: 0, format: "" });
      setFileName(undefined);
    }
  };

  /** El modelo cargado antes de que hubiera objetos pasa a ser uno (proyectos viejos, recuperación) */
  const adoptCurrentModel = async () => {
    if (activeObjectId() !== undefined || (!meshLoaded() && !skeletonLoaded())) return;
    const id = nextObjectId(objects());
    await invoke("object_adopt", { id }).catch(() => {});
    setObjects((list) => [...list, { id, name: fileName() ?? "Modelo", source: { kind: "import" } }]);
    setActiveObjectId(id);
  };

  /**
   * La pieza del diseño activa tiene su malla al día: la primera vez se
   * genera; si el diseño cambió, se regenera y se rehacen sus modificaciones.
   */
  const ensureCadMesh = async () => {
    const object = activeObject();
    if (!isCadObject(object)) return;
    // De la pestaña que se ve: solo si la pieza sigue; de otra, si la pestaña sigue (el backend la recalcula aparte)
    if (studioOf(object) === cad.resultTab() ? !partView(object) : !otherTab(object)) return;
    let r: { changed: boolean; hash: string; info: MeshInfo | null };
    try {
      r = await busy(t("Preparando la malla de {name}...", { name: object.name }), () =>
        invoke("cad_part_to_model", { part: object.source.part, studio: studioOf(object), known: object.source.hash ?? null, onProgress: progressChannel() })
      );
    } catch (e) {
      return setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
    if (!r.changed || !r.info) return;
    const first = !object.source.hash;
    setObjects((list) => list.map((o) => (o.id === object.id && isCadObject(o) ? { ...o, source: { ...o.source, hash: r.hash } } : o)));
    setSwitching(true);
    try {
      if (first) await showNewModel(r.info, t("Malla de {name}", { name: object.name }));
      else await replayModifications(r.info);
      setFileName(object.name);
    } finally {
      setSwitching(false);
    }
  };

  /**
   * La pieza cambió en el diseño y el backend ya cargó su malla nueva
   * (conservando el esqueleto): se rehacen en orden las modificaciones del
   * historial (orientar, reparar, escalar, dividir, retopología, UV…) y, si
   * había pesos, se recalculan. Las copias para deshacer de esos pasos tenían
   * la malla vieja: quedan como hitos.
   */
  const replayModifications = async (info: MeshInfo) => {
    const hadWeights = autorigComplete() && skeletonLoaded();
    const revive = (args: unknown) =>
      JSON.parse(JSON.stringify(args ?? {}), (_, v) => (v && typeof v === "object" && v.__channel === true ? progressChannel() : v));
    let count = 0;
    // Lo último que dijeron los pasos de Fabricar (el panel muestra eso)
    let subdivided: TauriSubdivideResult | undefined;
    try {
      await busy(t("Rehaciendo las modificaciones..."), async () => {
        for (const node of history.trail()) {
          const step = node.step;
          if (step?.kind === "placement") {
            const matrix = new THREE.Matrix4().fromArray((step.data as { matrix: number[] }).matrix);
            await rawInvoke("apply_placement", { matrix: matrix.elements });
            count++;
          } else if (step?.kind === "snapshot") {
            for (const op of (step.data as { ops?: RecordedCall[] }).ops ?? []) {
              const args = revive(op.args);
              // La piel se rehace con la zona que se encuentre en la malla nueva, no con la elegida ahora
              if (op.cmd === "apply_print_skin") args.replay = true;
              const result = await rawInvoke(op.cmd, args);
              if (op.cmd === "subdivide_mesh") subdivided = result as TauriSubdivideResult;
              count++;
            }
          }
        }
        // Las uniones eran de las piezas viejas: se ponen de nuevo en las regeneradas
        if (subdivided && lastJointConfig && jointsReport()) {
          try {
            setJointsReport(await rawInvoke("add_print_joints", lastJointConfig) as JointsReport);
          } catch (e) {
            setJointsReport(undefined);
            setStatusMessage(t("No se pudieron rehacer las uniones: {e}", { e: tBackend(String(e)) }));
          }
        }
        if (hadWeights) {
          const config = autorigConfig();
          await rawInvoke("run_autorig", {
            config: { quality: config.quality, diffusion_weight: config.diffusionWeight, max_influences: config.maxInfluences },
            onProgress: progressChannel(),
          });
        }
      });
    } catch (e) {
      setStatusMessage(t("El diseño cambió y no se pudo rehacer todo: {e}", { e: tBackend(String(e)) }));
    }
    for (const node of history.nodes()) {
      if (node.step?.kind !== "snapshot" || node.milestone) continue;
      const id = (node.step.data as { id?: number }).id;
      if (id !== undefined) {
        snapshotUi.delete(id);
        invoke("drop_snapshot", { id }).catch(() => {});
      }
    }
    history.seal((step) => step.kind === "snapshot");
    history.milestone(t("Malla regenerada del diseño"));
    // La interfaz relee del backend lo que quedó (malla, quads, esqueleto, pesos)
    await restoreProjectUi(projectUi(false), true);
    // Las cantidades guardadas en la interfaz son de la malla vieja: se cuentan en la nueva
    const data = meshData();
    setMeshInfo((prev) => ({
      ...prev,
      format: info.format,
      ...(data ? { vertices: data.positions.length / 3, faces: data.indices.length / 3 } : {}),
    }));
    if (meshAnalysis()) setMeshAnalysis(await invoke<TauriPrint3dAnalysis>("analyze_print3d").catch(() => undefined));
    if (subdivideResult()) setSubdivideResult(subdivided);
    if (count > 0 || hadWeights) setStatusMessage(count === 1 ? t("El diseño cambió: malla nueva con 1 modificación rehecha") : t("El diseño cambió: malla nueva con {n} modificaciones rehechas", { n: count }));
  };

  // Los demás objetos se ven en gris en el visor (los que ya tienen malla y no se ocultaron)
  const [hiddenGhosts, setHiddenGhosts] = createSignal<number[]>([]);
  /** El activo es una pieza oculta con el ojo: no se dibuja (salvo en las vistas de placas y piezas, que muestran la cama) */
  const activeHiddenPart = createMemo(
    () => plateViewIndex() === null && !piecesViewOn() && partObjectHidden(objects().find((o) => o.id === activeObjectId())),
  );
  const ghostCache = new Map<string, MeshData>();
  let ghostRequest = 0;

  // Escaneo de referencia de Diseñar: el elegido en el diseño o, si no hay,
  // el importado activo o el primero importado con malla. No depende de qué
  // objeto esté activo (una pieza del diseño puede estarlo)
  const scanCandidates = createMemo(() =>
    objects()
      .filter((o) => o.source.kind === "import" && (o.id === activeObjectId() ? meshLoaded() : materialized(o, activeObjectId())))
      .map((o) => ({ id: o.id, name: o.name }))
  );
  const scanObjectId = createMemo(() => {
    const list = scanCandidates();
    const chosen = cad.doc()?.scan_object;
    if (chosen != null && list.some((o) => o.id === chosen)) return chosen;
    const active = activeObjectId();
    return list.some((o) => o.id === active) ? active : list[0]?.id;
  });
  createEffect(() => {
    const object = scanObjectId() ?? null;
    void invoke("cad_scan_use", { object }).catch(() => {});
  });
  const [scanMesh, setScanMesh] = createSignal<MeshData | null>(null);
  let scanRequest = 0;
  createEffect(() => {
    const id = scanObjectId();
    const active = activeObjectId();
    const request = ++scanRequest;
    if (id === undefined) return setScanMesh(null);
    if (id === active) return setScanMesh(meshLoaded() ? (meshData() ?? null) : null);
    // Guardado: su malla en las unidades del activo (como los objetos en gris)
    const rev = objects().find((o) => o.id === id)?.rev ?? 0;
    void (async () => {
      await switchingObject;
      const key = `${id}:${rev}:${active}`;
      let data = ghostCache.get(key);
      if (!data) {
        try {
          data = decodeMesh(await rawInvoke<ArrayBuffer>("object_mesh_data", { id }));
        } catch {
          if (request === scanRequest) setScanMesh(null);
          return;
        }
        for (const k of [...ghostCache.keys()]) if (k.startsWith(`${id}:`)) ghostCache.delete(k);
        ghostCache.set(key, data);
      }
      if (request === scanRequest) setScanMesh(data);
    })();
  });

  // ── La pieza escaneada (PLAN_ESCANEO N1) ──
  // Al entrar a Diseñar con un modelo y un diseño vacío, el STL pasa a ser la
  // pieza: se repara solo si hace falta y se agrega como primera operación. Con
  // un diseño que ya tiene trabajo no se toca nada
  const scanPieceTried = new Set<string>();
  /** Detalle completo hasta acá; más grande, la versión cerrada por vóxeles (rápida) */
  const SCAN_PIECE_MAX_EXACT = 300_000;
  const makeScanPiece = async () => {
    let faults = await invoke<string | null>("cad_scan_faults").catch(() => null);
    // Solo se repara el modelo activo (la reparación trabaja sobre él)
    if (faults && scanObjectId() === activeObjectId() && !isProcessing()) {
      await handleRepairMesh();
      faults = await invoke<string | null>("cad_scan_faults").catch(() => null);
    }
    const doc = cad.doc();
    if (!doc || doc.features.length > 0 || cad.draft()) return;
    const triangles = (scanMesh()?.indices.length ?? 0) / 3;
    const exact = !faults && triangles <= SCAN_PIECE_MAX_EXACT;
    await cad.commit((d) => insertScanPiece(d, t("Pieza escaneada"), exact));
    setStatusMessage(
      !exact && faults
        ? t("El modelo tiene fallas que no se pudieron arreglar: la pieza usa una versión cerrada, con un poco menos de detalle")
        : !exact
          ? t("Modelo muy grande: la pieza usa una versión simplificada para trabajar rápido")
          : t("El modelo es la pieza del diseño: dibuja sobre él con Sketch y clic en la pieza (Ctrl+Z lo quita)"),
    );
  };
  createEffect(() => {
    if (!inDesign() || switching() || !cad.status()?.available || cad.draft() || cadUi.session()) return;
    const tab = cad.activeTab();
    const doc = cad.doc();
    if (!tab || tab.kind !== "design" || !doc || doc.features.length > 0) return;
    const scan = scanObjectId();
    if (scan === undefined || !scanMesh()) return;
    const key = `${tab.id}:${scan}`;
    if (scanPieceTried.has(key)) return;
    scanPieceTried.add(key);
    void untrack(makeScanPiece).catch((e) => setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) })));
  });

  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const active = activeObjectId();
    const hidden = hiddenGhosts();
    const extra = extraObjects();
    // `"model":false` en su interfaz: todavía no tiene malla
    // Solo los de la pestaña abierta: lo de otras no se ve
    const list = objects().filter((o) => o.id !== active && ownedByTab(o) && o.ui && !o.ui.includes('"model":false') && !hidden.includes(o.id) && !partObjectHidden(o));
    const request = ++ghostRequest;
    void (async () => {
      await switchingObject;
      const out: MeshData[] = [];
      const selected: boolean[] = [];
      for (const o of list) {
        // En las unidades del activo: cambia con el activo y con lo hecho sobre el objeto
        const key = `${o.id}:${o.rev ?? 0}:${active}`;
        let data = ghostCache.get(key);
        if (!data) {
          try {
            data = decodeMesh(await rawInvoke<ArrayBuffer>("object_mesh_data", { id: o.id }));
          } catch {
            continue;
          }
          for (const k of [...ghostCache.keys()]) if (k.startsWith(`${o.id}:`)) ghostCache.delete(k);
          ghostCache.set(key, data);
        }
        out.push(data);
        selected.push(extra.includes(o.id));
      }
      if (request === ghostRequest) v.setGhosts(out, selected);
    })();
  });

  // Una pestaña de ensamble se ve y se edita como ensamble; una de diseño, como diseño
  const activeTabKey = createMemo(() => `${cad.tabs().active}:${cad.activeTab()?.kind}`);
  createEffect(on(activeTabKey, () => {
    const asm = cad.activeTab()?.kind === "assembly";
    cadUi.setAssemblyMode(asm);
    // Al entrar a un ensamble se abre su editor a la izquierda; al salir, se cierra
    cadUi.setAsmEditorOpen(asm);
  }));
  // Al cambiar de pestaña, lo elegido de otra deja de estar elegido (no se ve en esta)
  createEffect(
    on(activeTabKey, () => {
      const list = objects();
      setExtraObjects((ids) => {
        const kept = ids.filter((id) => list.some((o) => o.id === id && ownedByTab(o)));
        return kept.length === ids.length ? ids : kept;
      });
    })
  );

  // Cada pieza del diseño es un objeto (solo con el diseño guardado, no con la vista previa de un
  // diálogo; las piezas que ve un ensamble son de sus diseños y ya tienen el suyo)
  const syncDesignObjects = () => {
    const r = cad.result();
    if (!r || cad.draft() || cad.tabs().tabs.find((x) => x.id === cad.resultTab())?.kind === "assembly") return;
    // Las compradas (motores, placas, imanes de la biblioteca) no se fabrican: no son objetos
    const made = r.parts.filter((p) => !p.purchased && !p.context).map((p) => ({ id: p.id, name: p.name }));
    // Los vacíos de piezas que ya no están se borran, salvo los que el Outliner muestra tachados
    const keep = new Set([...r.parts.map((p) => partKey(p.id)), ...(r.replaced ?? []).flatMap((x) => x.from.map((f) => partKey(f.id)))]);
    const tabs = cad.tabs().tabs.map((x) => x.id);
    untrack(() => {
      const active = activeObjectId();
      setObjects((list) => dropOrphanTabObjects(syncCadObjects(list, made, cad.resultTab(), { parts: keep, active }), tabs, active));
    });
  };
  createEffect(syncDesignObjects);

  // Salir de Diseñar a un espacio que trabaja sobre la malla: la pieza elegida
  // (la activa, la abierta en la lista de piezas o la primera) tiene su malla al día
  createEffect(
    on(meshWorkspace, (needsMesh) => {
      if (!needsMesh) return;
      untrack(() => {
        const active = activeObject();
        // La activa sigue si es de la pestaña abierta; si es de otra, se elige una de esta
        if (active && ownedByTab(active)) return void activateObject(active.id, true);
        const parts = cad.result()?.parts ?? [];
        const wanted = parts.find((p) => partKey(p.id) === cadUi.openPart()) ?? parts[0];
        const target = (wanted && objects().find((o) => isPartObject(o, cad.resultTab(), wanted.id))) ?? objects().find((o) => isCadObject(o) && ownedByTab(o));
        if (target) void activateObject(target.id, true);
        else if (active) void activateObject(active.id, true);
      });
    })
  );

  /** Nombre de un objeto de la malla de quads (el material de su piel) */
  const quadObjectName = (index: number) => skinMaterialInfos()[index]?.name || t("Material {n}", { n: index });
  /** Objetos de la malla de quads para el Outliner: uno por material de su piel, si hay más de uno */
  const quadObjectRows = (): QuadObjectRow[] | undefined => {
    const groups = quadMeshData()?.groups;
    if (!groups || groups.length < 6 || !quadMeshLoaded()) return undefined;
    const rows: QuadObjectRow[] = [];
    const picked = displayQuad() ? pickedNodes() : [];
    for (let g = 0; g + 2 < groups.length; g += 3) {
      const index = groups[g + 2];
      if (index === 0xffffffff) continue;
      rows.push({
        index,
        name: quadObjectName(index),
        quads: groups[g + 1] / 6,
        visible: !hiddenQuadObjects().includes(index),
        selected: picked.includes(index),
      });
    }
    return rows.length > 1 ? rows : undefined;
  };

  // Derived scene tree
  const sceneTree = () => buildSceneTree({
    hasMesh: meshLoaded(),
    hasWireframe: meshLoaded(),
    hasSkeleton: skeletonLoaded(),
    hasWeights: autorigComplete(),
    hasQuadMesh: quadMeshLoaded(),
    showMesh: viewSettings().showMesh,
    showWireframe: viewSettings().showWireframe,
    showSkeleton: viewSettings().showSkeleton,
    showWeights: viewSettings().showWeights,
    showGrid: showGrid(),
    showQuadMesh: showQuadMesh(),
    skeletonData: skeletonData(),
    selectedBone: viewSettings().selectedBone,
    structure: sceneStructure(),
    hiddenNodes: new Set(hiddenFileNodes()),
    selectedNode: selectedFileNode(),
    quadObjects: quadObjectRows(),
    cad: cadOutline(),
    // En Diseñar la malla, la retopología, el esqueleto y los pesos del activo no se dibujan
    designView: inDesign(),
    objects: [...objectRows(), ...instanceRows()],
    drawings: cad.doc() ? drawingTree(drawingSheets(cad.doc()), cadUi.drawingOpen() ? cadUi.activeDrawing() : undefined, cadUi.drawingSel()) : undefined,
  });

  // ─── Deshacer operaciones del backend ────────────────────────────────────
  // Antes de una operación que cambia el backend (reparar, retopología,
  // pesos, UV…) se guarda una copia completa de su estado; deshacer la
  // intercambia con el actual y la interfaz vuelve a como estaba antes
  /** Interfaz antes y después de cada copia (en memoria, como las copias) */
  const snapshotUi = new Map<number, { before: string; after: string }>();
  /** Operaciones deshacibles en curso: deshacer espera a que terminen */
  let operations = 0;

  /** Corre `run` como paso deshacible: `done(descripción)` lo registra (si no
   *  se llama, la operación no se hizo y la copia se descarta) */
  const undoable = async <T,>(run: (done: (description: string) => void) => Promise<T>): Promise<T> => {
    let id: number | undefined;
    try {
      const taken = await invoke<{ id: number; evicted: number[] }>("take_snapshot");
      id = taken.id;
      forgetSnapshots(taken.evicted);
    } catch (e) {
      // Sin copia la operación igual se hace, pero no se puede deshacer
      console.warn("Sin copia para deshacer:", e);
    }
    const before = projectUi(false);
    let description: string | undefined;
    // Los comandos de geometría que corra quedan en el paso (para rehacerlos si cambia el diseño)
    const ops: RecordedCall[] = [];
    recorders.push(ops);
    operations++;
    try {
      return await run((d) => void (description = d));
    } finally {
      recorders.splice(recorders.lastIndexOf(ops), 1);
      // La operación cuenta como en curso hasta que su paso está en el
      // historial: un deshacer antes de eso desharía el paso anterior
      try {
        if (description === undefined) {
          if (id !== undefined) invoke("drop_snapshot", { id }).catch(() => {});
        } else if (id === undefined) {
          history.milestone(description, { kind: "snapshot", data: { ops } });
        } else {
          snapshotUi.set(id, { before, after: projectUi(false) });
          await history.execute(description, { kind: "snapshot", data: { id, ops } }, { applied: true });
        }
      } finally {
        operations--;
      }
    }
  };

  /** Copias que el backend descartó: sus pasos pasan a ser hitos */
  const forgetSnapshots = (ids: number[]) => {
    if (ids.length === 0) return;
    ids.forEach((id) => snapshotUi.delete(id));
    history.seal((step) => step.kind === "snapshot" && ids.includes((step.data as { id: number }).id));
  };

  const swapSnapshot = async (id: number, side: "before" | "after") => {
    const ui = snapshotUi.get(id);
    if (!ui) throw new Error(t("la copia para deshacer ya no está"));
    await busy(side === "before" ? t("Deshaciendo...") : t("Rehaciendo..."), () => invoke("swap_snapshot", { id }));
    await restoreProjectUi(ui[side], true);
  };

  // ─── Modo en vivo: lo que la IA hace con el modelo ───────────────────────
  /** La IA cambió el modelo: se recarga lo que dibuja el visor y su paso queda en el deshacer (copia `id` del backend) */
  const adoptAiModelChange = async (id: number, title: string) => {
    const before = projectUi(false);
    const summary = await invoke<{ model: { vertices: number; faces: number } | null; skeleton: string | null; rigged: boolean; retopology: boolean }>("workspace_summary");
    const ui = JSON.parse(before || "{}");
    ui.model = summary.model !== null;
    ui.meshInfo = { ...ui.meshInfo, vertices: summary.model?.vertices ?? 0, faces: summary.model?.faces ?? 0 };
    ui.skeleton = { ...ui.skeleton, loaded: summary.skeleton !== null };
    ui.autorig = { ...ui.autorig, complete: summary.rigged };
    ui.retopology = { ...ui.retopology, loaded: summary.retopology };
    await restoreProjectUi(JSON.stringify(ui), true);
    snapshotUi.set(id, { before, after: projectUi(false) });
    await history.execute(title, { kind: "snapshot", data: { id, ops: [] } }, { applied: true });
  };

  /** La IA pide la malla de una pieza del diseño: su objeto queda activo */
  const showAiPart = async (studio: number, part: PartId) => {
    const found = objects().find((o) => isCadObject(o) && studioOf(o) === studio && partKey(o.source.part) === partKey(part));
    const id = found?.id ?? (await newObject(t("Pieza"), { kind: "cad", studio, part }));
    await activateObject(id, true);
    if (activeObjectId() !== id || !meshLoaded()) throw new Error("the part could not be turned into a mesh in the app (is its design tab still there?)");
  };

  /** Modelo nuevo: historial nuevo (y sin copias del anterior) */
  const resetHistory = () => {
    dropSnapshotsOf(history.save());
    history.clear();
  };
  /** Descarta las copias del backend de los pasos de un historial (los demás objetos guardan las suyas) */
  const dropSnapshotsOf = (saved: SavedHistory) => {
    for (const node of saved.nodes) {
      if (node.step?.kind !== "snapshot") continue;
      const id = (node.step.data as { id: number }).id;
      snapshotUi.delete(id);
      invoke("drop_snapshot", { id }).catch(() => {});
    }
  };

  /** Deshacer y rehacer con el error a la vista si el backend falla */
  const undo = () => {
    // Con un sketch abierto se deshace dentro del sketch
    if (inDesign()) return cadUi.session() ? cadUi.undoSketch() : cad.undo();
    if (cloudEditing()) return void scanCloud.history(false);
    if (operations > 0) return setStatusMessage(t("Espera a que termine la operación para deshacer"));
    void history.undo().catch((e) => setStatusMessage(t("No se pudo deshacer: {e}", { e: tBackend(String(e)) })));
  };
  const redo = () => {
    if (inDesign()) return cadUi.session() ? cadUi.redoSketch() : cad.redo();
    if (cloudEditing()) return void scanCloud.history(true);
    if (operations > 0) return setStatusMessage(t("Espera a que termine la operación para rehacer"));
    void history.redo().catch((e) => setStatusMessage(t("No se pudo rehacer: {e}", { e: tBackend(String(e)) })));
  };

  // Shortcuts
  const shortcuts = createShortcutManager();

  // Shift+tecla de las más usadas (las demás se asignan en Configuración)
  const DESIGN_DEFAULT_KEYS: Record<string, string> = { Sketch: "s", "Extrusión": "e", "Revolución": "r", Agujero: "h" };
  const shortcutDefs: ShortcutDef[] = [
    { key: "s", ctrl: true, action: () => handleSaveProject(), area: "file", get description() { return t("Guardar proyecto"); } },
    { key: "s", ctrl: true, shift: true, action: () => handleSaveProject(true), area: "file", get description() { return t("Guardar proyecto como"); } },
    { key: "n", ctrl: true, action: () => handleNewProject(), area: "file", get description() { return t("Proyecto nuevo"); } },
    { key: "o", ctrl: true, action: () => handleOpenProject(), area: "file", get description() { return t("Abrir proyecto"); } },
    { key: "i", ctrl: true, action: () => handleLoad(), area: "file", get description() { return t("Importar modelo"); } },
    { key: "z", ctrl: true, action: () => undo(), area: "file", get description() { return t("Deshacer"); } },
    { key: "z", ctrl: true, shift: true, action: () => redo(), area: "file", get description() { return t("Rehacer"); } },
    { key: "q", action: () => useTool("select"), area: "tools", get description() { return t("Seleccionar"); } },
    // Sobre el modelo, G/R/S eligen el gizmo. Sobre el esqueleto, como en
    // Blender, G y R son operaciones modales sobre la articulación
    // seleccionada (el mouse mueve, clic confirma, clic derecho/Esc cancela)
    {
      key: "g",
      action: () => (toolCtx() === "object" ? useTool("move") : viewerRef?.startModal("grab")),
      area: "tools", get description() { return t("Mover (modelo o articulación)"); },
    },
    {
      key: "r",
      action: () => (toolCtx() === "object" ? useTool("rotate") : viewerRef?.startModal("rotate")),
      area: "tools", get description() { return t("Rotar (modelo, o pose de prueba)"); },
    },
    { key: "s", action: () => useTool("scale"), area: "tools", get description() { return t("Escalar (modelo o esqueleto entero)"); } },
    { key: "m", action: () => useTool("measure"), area: "tools", get description() { return t("Medir"); } },
    { key: "Home", action: () => viewerRef?.resetView(), area: "view", get description() { return t("Ver todo"); } },
    {
      key: " ",
      action: () =>
        animating() ? setPlaying(!playing()) : showPlayback() ? togglePreview() : viewerRef?.resetView(),
      area: "rig", get description() { return t("Reproducir / ver todo"); },
    },
    { key: "i", action: () => animating() && handleInsertKey(), area: "rig", get description() { return t("Insertar key"); } },
    {
      key: "x",
      action: () => (cloudEditing() ? scanCloud.deleteSelection() : animating() && handleDeleteKeys()),
      area: "rig", get description() { return t("Borrar keys / puntos seleccionados"); },
    },
    {
      key: "Delete",
      action: () => (cloudEditing() ? scanCloud.deleteSelection() : animating() && handleDeleteKeys()),
      area: "rig", get description() { return t("Borrar keys / puntos seleccionados"); },
    },
    { key: "i", ctrl: true, action: () => cloudEditing() && scanCloud.select("invert"), area: "scan", get description() { return t("Invertir la selección de la nube"); } },
    // Cámara del espacio Render: flechas mueven en el plano, Ctrl+arriba/abajo hacen zoom
    { id: "render.pan.up", key: "ArrowUp", when: () => inRender(), looseMods: true, action: (e) => panRenderCamera(0, 1, e), area: "view", get description() { return t("Cámara: mover arriba (Alt fino, Shift grande)"); } },
    { id: "render.pan.down", key: "ArrowDown", when: () => inRender(), looseMods: true, action: (e) => panRenderCamera(0, -1, e), area: "view", get description() { return t("Cámara: mover abajo (Alt fino, Shift grande)"); } },
    { id: "render.pan.left", key: "ArrowLeft", when: () => inRender(), looseMods: true, action: (e) => panRenderCamera(-1, 0, e), area: "view", get description() { return t("Cámara: mover a la izquierda (Alt fino, Shift grande)"); } },
    { id: "render.pan.right", key: "ArrowRight", when: () => inRender(), looseMods: true, action: (e) => panRenderCamera(1, 0, e), area: "view", get description() { return t("Cámara: mover a la derecha (Alt fino, Shift grande)"); } },
    { id: "render.zoom.in", key: "ArrowUp", ctrl: true, when: () => inRender(), action: () => viewerRef?.zoomCamera(0.9), area: "view", get description() { return t("Cámara: acercar (zoom)"); } },
    { id: "render.zoom.out", key: "ArrowDown", ctrl: true, when: () => inRender(), action: () => viewerRef?.zoomCamera(1 / 0.9), area: "view", get description() { return t("Cámara: alejar (zoom)"); } },
    { key: "ArrowLeft", action: () => animating() && stepFrame(-1), area: "rig", get description() { return t("Cuadro anterior"); } },
    { key: "ArrowRight", action: () => animating() && stepFrame(1), area: "rig", get description() { return t("Cuadro siguiente"); } },
    { key: "ArrowLeft", shift: true, action: () => animating() && stepFrame(-Infinity), area: "rig", get description() { return t("Al inicio"); } },
    { key: "ArrowRight", shift: true, action: () => animating() && stepFrame(Infinity), area: "rig", get description() { return t("Al final"); } },
    { key: ".", action: () => viewerRef?.focusSelection(), area: "tools", get description() { return t("Centrar en la selección"); } },
    {
      key: "f",
      action: () => (paintSettings() ? viewerRef?.startModal("radius") : viewerRef?.focusSelection()),
      area: "rig", get description() { return t("Radio del pincel / centrar"); },
    },
    { key: "f", shift: true, action: () => viewerRef?.startModal("strength"), area: "rig", get description() { return t("Intensidad del pincel"); } },
    { key: "q", ctrl: true, alt: true, action: () => !showCad() && setQuadView(!quadView()), area: "view", get description() { return t("Cuatro vistas"); } },
    { key: "n", action: () => setShowContextPanel(!showContextPanel()), area: "view", get description() { return t("Mostrar/ocultar panel"); } },
    { key: "F11", action: () => void toggleFullscreen(), area: "view", get description() { return t("Pantalla completa"); } },
    {
      key: "z",
      alt: true,
      action: () => setViewSettings((prev) => ({ ...prev, xray: !prev.xray })),
      area: "view", get description() { return t("Rayos X"); },
    },
    { key: "1", action: () => viewerRef?.setView("front"), area: "view", get description() { return t("Vista frontal"); } },
    { key: "3", action: () => viewerRef?.setView("right"), area: "view", get description() { return t("Vista derecha"); } },
    { key: "7", action: () => viewerRef?.setView("top"), area: "view", get description() { return t("Vista superior"); } },
    { key: "1", ctrl: true, action: () => viewerRef?.setView("back"), area: "view", get description() { return t("Vista trasera"); } },
    { key: "3", ctrl: true, action: () => viewerRef?.setView("left"), area: "view", get description() { return t("Vista izquierda"); } },
    { key: "7", ctrl: true, action: () => viewerRef?.setView("bottom"), area: "view", get description() { return t("Vista inferior"); } },
    { key: "b", action: () => useTool("paint"), area: "rig", get description() { return t("Pintar pesos"); } },
    // Pose (Animar): selección, reiniciar, copiar y pegar
    {
      key: "a",
      action: () => (cloudEditing() ? scanCloud.select("all") : rigging() && handleSelectCommand("all")),
      area: "rig", get description() { return t("Seleccionar todo"); },
    },
    {
      key: "a",
      alt: true,
      action: () => (cloudEditing() ? scanCloud.select("none") : rigging() && handleSelectCommand("none")),
      area: "rig", get description() { return t("No seleccionar nada"); },
    },
    { key: "[", action: () => rigging() && handleSelectCommand("parent"), area: "rig", get description() { return t("Seleccionar el padre"); } },
    { key: "{", shift: true, action: () => rigging() && handleSelectCommand("parent", true), area: "rig", get description() { return t("Sumar el padre"); } },
    { key: "]", action: () => rigging() && handleSelectCommand("children"), area: "rig", get description() { return t("Seleccionar los hijos"); } },
    { key: "}", shift: true, action: () => rigging() && handleSelectCommand("children", true), area: "rig", get description() { return t("Sumar los descendientes"); } },
    { key: "m", ctrl: true, shift: true, action: () => rigging() && handleSelectCommand("mirror"), area: "rig", get description() { return t("Seleccionar el espejo"); } },
    { key: "g", shift: true, action: () => rigging() && handleSelectCommand("group"), area: "rig", get description() { return t("Seleccionar el grupo"); } },
    { key: "r", alt: true, action: () => animating() && handleResetPose("rotation"), area: "rig", get description() { return t("Giro en reposo"); } },
    { key: "g", alt: true, action: () => animating() && handleResetPose("translation"), area: "rig", get description() { return t("Posición de reposo"); } },
    {
      key: "e",
      ctrl: true,
      action: () => (animating() ? toggleRigEditor() : inSkeletonStep() && toggleSkeletonEditor()),
      area: "rig", get description() { return t("Editor de pose y rig, o constructor de cuerpo"); },
    },
    { key: "c", ctrl: true, action: () => animating() && handleCopyPose(), area: "rig", get description() { return t("Copiar pose"); } },
    { key: "v", ctrl: true, action: () => animating() && handlePastePose(false), area: "rig", get description() { return t("Pegar pose"); } },
    { key: "v", ctrl: true, shift: true, action: () => animating() && handlePastePose(true), area: "rig", get description() { return t("Pegar pose espejada"); } },
    // Pestañas de Diseñar
    ...([["PageDown", 1, "Diseñar: pestaña siguiente"], ["PageUp", -1, "Diseñar: pestaña anterior"]] as const).map(([key, step, label]): ShortcutDef => ({
      key,
      ctrl: true,
      area: "design",
      when: () => showCad(),
      action: () => {
        const id = neighborTab(cad.tabs().tabs, cad.tabs().active, step);
        if (id !== undefined) void changeDesignTabs(cad, cadUi, "cad_tab_activate", { id });
      },
      get description() { return t(label); },
    })),
    // Operaciones de Diseñar: casi todas sin tecla de fábrica (se asignan en Configuración)
    ...designOperations(designActions, cadUi).map((op): ShortcutDef => {
      const first = DESIGN_DEFAULT_KEYS[op.label];
      return {
        id: `design.${op.label}`,
        key: first ?? "",
        shift: first !== undefined,
        area: "design",
        action: () => showCad() && !inAssemblyTab() && (!op.needsBody || hasDesignBody()) && op.run(),
        get description() { return t(op.label); },
      };
    }),
    // Espacios de trabajo (Alt+1…5), con el mismo criterio de la cabecera: sin modelo solo los que no lo piden
    ...WORKSPACES.map((ws): ShortcutDef => ({
      key: WORKSPACE_KEYS[ws.id],
      alt: true,
      area: "workspace",
      action: () => (meshLoaded() || hasDesignBody() || ws.withoutModel) && pipeline.openWorkspace(ws.id),
      get description() { return t("Ir a {name}", { name: t(ws.label) }); },
    })),
    { key: ",", ctrl: true, area: "file", action: () => setSettingsOpen(true), get description() { return t("Abrir Configuración"); } },
    { key: "r", ctrl: true, shift: true, area: "file", action: () => openRender(), get description() { return t("Render de la vista"); } },
    { key: "e", ctrl: true, shift: true, area: "file", action: () => (hasWork() || hasDesignBody()) && openExport(), get description() { return t("Exportar"); } },
    { key: "z", shift: true, area: "view", action: () => setViewSettings((prev) => ({ ...prev, showWireframe: !prev.showWireframe })), get description() { return t("Alambre"); } },
  ];


  // Para la pestaña de atajos del panel derecho
  // Solo los que tienen tecla (la mayoría de las operaciones de Diseñar nacen sin ella)
  const shortcutHints = createMemo(() =>
    shortcutDefs
      .filter((d) => bindingOf(d))
      .map((d) => ({
        get keys() {
          return formatBinding(bindingOf(d));
        },
        get description() {
          return d.description;
        },
      })),
  );

  // Load presets on mount
  onMount(async () => {
    // Register keyboard shortcuts
    shortcuts.register(shortcutDefs);
    shortcuts.attach();

    try {
      const presets = await invoke<TauriSkeletonPreset[]>("list_skeleton_presets");
      setSkeletonPresets(
        presets.map((p) => ({
          id: p.id,
          name: p.name,
          description: p.description,
          numBones: p.num_bones,
          category: p.category,
          shape: p.shape ?? undefined,
        }))
      );

      // Huesos de cada plantilla, para las miniaturas de la galería
      invoke<TemplateShape[]>("list_template_shapes")
        .then((shapes) => setTemplateShapes(new Map(shapes.map((s) => [s.id, s]))))
        .catch((e) => console.error("Template shapes error:", e));

      const formats = await invoke<SupportedFormats>("get_supported_formats");
      setSupportedFormats(formats);
    } catch (e) {
      console.error("Error loading presets:", e);
      setStatusMessage(t("Error conectando con el backend"));
    }
  });

  onCleanup(() => {
    shortcuts.detach();
  });

  // ═══════════════════════════════════════════════════════════════════════════
  // HANDLERS
  // ═══════════════════════════════════════════════════════════════════════════

  // Lo que tengo elegido, para la etiqueta de mi cursor en la sala de colaboración
  createEffect(() => setPresenceLabel("viewport", activeObject()?.name));
  createEffect(() => setPresenceLabel("design", cad.activeTab()?.name));

  const handleViewerReady = (v: Viewer3D) => {
    viewerRef = v;
    setViewer(v);
    registerCollabView("viewport", v.collabView());
    void scanCloud.attach(v);
  };

  /**
   * Importa un modelo. Con `projects` el mismo diálogo abre también proyectos
   * .pinocchio (pantalla de inicio); `then` es la sección a la que se pasa
   */
  const handleLoad = async (opts: { projects?: boolean; then?: PipelineStepId; files?: string[] } = {}) => {
    if (blockedByTask()) return;
    try {
      const formats = supportedFormats();
      if (!formats) return;

      const extensions = formats.import.flatMap((f) => f.extensions);
      // Con `files` (arrastrados o de la lista de recientes) no se abre el diálogo
      const selected = opts.files ?? await open({
        title: opts.projects ? t("Abrir un proyecto o importar un modelo 3D") : t("Importar modelo 3D (con sus texturas, si vienen aparte)"),
        multiple: true,
        filters: [
          {
            name: opts.projects ? t("Proyectos, modelos 3D y texturas") : t("Modelos 3D y texturas"),
            extensions: [...(opts.projects ? ["pinocchio"] : []), ...extensions, ...CAD_FILE_EXTENSIONS, ...TEXTURE_FILE_EXTENSIONS],
          },
          ...(opts.projects ? [{ name: t("Proyecto de Pinocchio"), extensions: ["pinocchio"] }] : []),
          { name: "STEP / IGES", extensions: CAD_FILE_EXTENSIONS },
          ...formats.import.map((f) => ({
            name: f.name,
            extensions: f.extensions,
          })),
        ],
      });

      if (!selected) return;
      const files = typeof selected === "string" ? [selected] : selected;
      const extensionOf = (f: string) => f.split(".").pop()?.toLowerCase() ?? "";
      const project = files.find((f) => extensionOf(f) === "pinocchio");
      if (project) {
        await handleOpenProject(project);
        return;
      }
      const models = files.filter((f) => extensions.includes(extensionOf(f)));
      // Un STEP o IGES no es una malla: se abre en Diseñar
      const solid = files.find((f) => CAD_FILE_EXTENSIONS.includes(extensionOf(f)));
      if (solid && models.length === 0) {
        const name = solid.split(/[\\/]/).pop() ?? solid;
        if (!inDesign()) pipeline.openWorkspace("design");
        setStatusMessage(t("Importando {name}...", { name }));
        const note = await cad.importStep(solid);
        setStatusMessage(note ? tBackend(note) : t("{name} abierto en Diseñar", { name }));
        return;
      }
      if (models.length !== 1) {
        setStatusMessage(models.length === 0 ? t("Elige también el modelo 3D, no solo las texturas") : t("Elige un solo modelo 3D (las texturas pueden ser varias)"));
        return;
      }
      const filePath = models[0];
      const textures = files.filter((f) => f !== filePath && TEXTURE_FILE_EXTENSIONS.includes(extensionOf(f)));
      if (peekBeforeImport() && !(await confirmImport(filePath))) return;
      await importModel(filePath, textures);
      pipeline.setActiveStep(opts.then ?? "structure");
    } catch (e) {
      console.error("Import error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      setProgress(undefined);
    }
  };

  /** Importa `filePath` como un objeto nuevo de la escena (los demás quedan); si falla, lanza el error */
  const importModel = async (filePath: string, textures: string[]) => {
    const name = filePath.split(/[\\/]/).pop() ?? filePath;
    setStatusMessage(t("Importando {name}...", { name }));
    const target = await objectForNewModel(name);
    setSwitching(true);
    try {
      let info: MeshInfo;
      try {
        info = await busy(t("Importando {name}...", { name }), () =>
          invoke<MeshInfo>("import_model", { path: filePath, textures, onProgress: progressChannel() })
        );
      } catch (e) {
        if (target.created) await removeObject(target.id);
        throw e;
      }
      await showNewModel(info, t("Importar {name}", { name }));
      // El nombre cambia solo si la importación salió bien
      setFileName(name);
      rememberRecent(filePath);
      const attached = info.textures ?? [];
      const skipped = info.textures_skipped ?? [];
      if (attached.length > 0 || skipped.length > 0) {
        const parts = [];
        if (attached.length > 0) parts.push(`${attached.length === 1 ? t("1 textura puesta") : t("{n} texturas puestas", { n: attached.length })} (${attached.join("; ")})`);
        if (skipped.length > 0) parts.push(t("sin usar: {list}", { list: skipped.join("; ") }));
        const loaded = t("Modelo cargado: {parts}", { parts: parts.join(" · ") });
        setStatusMessage(loaded);
        watchEditMesh(loaded);
      }
      return info;
    } finally {
      setSwitching(false);
    }
  };

  /** Malla una nube de puntos PLY guardada como objeto nuevo (lo pide la IA en vivo); si falla, lanza el error */
  const importScanFile = async (path: string, settings: unknown) => {
    const name = path.split(/[\\/]/).pop() ?? path;
    const target = await objectForNewModel(name);
    setSwitching(true);
    try {
      let r: { info: MeshInfo; points: number };
      try {
        r = await busy(t("Reconstruyendo la malla..."), () => invoke<{ info: MeshInfo; points: number }>("scan_mesh_file", { path, settings, onProgress: progressChannel() }));
      } catch (e) {
        if (target.created) await removeObject(target.id);
        throw e;
      }
      await showNewModel(r.info, t("Escaneo {name}", { name }));
      setFileName(name);
      return r;
    } finally {
      setSwitching(false);
    }
  };

  /** Muestra lo que se sabe del archivo sin importarlo y pregunta si seguir (sin datos, sigue) */
  const confirmImport = async (path: string) => {
    const info = await invoke<ModelPeek>("peek_model", { path }).catch(() => undefined);
    if (!info) return true;
    const lines = [
      `${info.name} · ${formatBytes(info.bytes)}`,
      info.note ? tBackend(info.note) : info.format.toUpperCase(),
      info.vertices != null ? t("{n} vértices", { n: info.vertices.toLocaleString() }) : "",
      info.faces != null ? t("{n} caras", { n: info.faces.toLocaleString() }) : "",
      info.meshes != null ? t("{n} mallas", { n: info.meshes.toLocaleString() }) : "",
      info.materials != null ? t("{n} materiales", { n: info.materials.toLocaleString() }) : "",
      info.textures != null ? t("{n} texturas", { n: info.textures.toLocaleString() }) : "",
      info.animations ? t("{n} animaciones", { n: info.animations.toLocaleString() }) : "",
      info.rigged ? t("Trae esqueleto") : "",
    ].filter(Boolean);
    const heavy = (info.faces ?? 0) > 1_000_000 || info.bytes > 300 * 1024 * 1024;
    return confirmAction({
      title: t("Importar {name}", { name: info.name }),
      message: lines.join("\n") + (heavy ? `\n\n${t("Es un modelo pesado: la importación puede tardar.")}` : ""),
      confirmLabel: t("Importar"),
    });
  };

  /** Modelo del escáner (Orizon3D), de la nube editada o del escáner: reemplaza al abierto */
  const handleScanModel = async (settings: ScanMeshSettings, fromCloud: boolean) => {
    if (blockedByTask()) return;
    const target = await objectForNewModel("Escaneo");
    setIsProcessing(true);
    try {
      let info: MeshInfo;
      try {
        info = await busy(t("Creando el modelo del escáner..."), () =>
          invoke<MeshInfo>(fromCloud ? "scan_cloud_create_model" : "scanner_create_model", { settings, onProgress: progressChannel() })
        );
      } catch (e) {
        if (target.created) await removeObject(target.id);
        throw e;
      }
      setFileName("Escaneo");
      // Se ve el modelo nuevo; la nube sigue en edición por si hay que retocarla
      scanCloud.setShown(false);
      await showNewModel(info, t("Escanear"));
    } catch (e) {
      console.error("Scan model error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    } finally {
      setIsProcessing(false);
    }
  };

  /** Muestra el modelo recién cargado en el backend y limpia lo del anterior */
  const showNewModel = async (info: MeshInfo, milestone: string) => {
    // Se venía animando el esqueleto solo: sus animaciones pasan al modelo
    const keepClips = !info.rig && !meshLoaded() && !!skeletonData() && clips().some((c) => c.tracks.length > 0);
    // Modelo nuevo: historial nuevo
    resetHistory();
    history.milestone(milestone);

    // Un modelo pesado se ve ya con una versión liviana; el detalle la reemplaza al llegar
    const data = await fetchMeshData((preview) => {
      setMeshData(preview);
      setMeshLoaded(true);
    });
    setMeshData(data);
    setMeshLoaded(true);
    setMeshInfo({ vertices: info.num_vertices, faces: info.num_faces, format: info.format });

    const loaded = t("Modelo cargado: {vertices} vertices, {faces} caras ({format})", {
      vertices: info.num_vertices.toLocaleString(),
      faces: info.num_faces.toLocaleString(),
      format: info.format,
    });
    setStatusMessage(loaded);
    watchEditMesh(loaded);

    // Reset other states
    setAutorigComplete(false);
    setWeightsData(undefined);
    setDiagnostics(undefined);
    setRepairResult(undefined);
    setCanUndoRepair(false);
    setCanUndoUnwrap(false);
    setMeshAnalysis(undefined);
    setSubdivideResult(undefined);
    setBands([]);
    setBandSelected(null);
    setArticApplied(false);
    setArticTest(null);
    setPrintReadiness(undefined);
    setPrintOrientations(undefined);
    setJointsReport(undefined);
    setMaterialEstimate(undefined);
    setPlateResult(undefined);
    setPrepareReport(undefined);
    setPlatePreview(undefined);
    if (!keepClips) {
      setClips([]);
      setActiveClipId(undefined);
      setRigSettings(emptyRigSettings());
      setMixer(emptyMixer());
    }
    setFrame(0);
    clearQuadMesh();
    setLastExport(undefined);
    setCanUndoPrintScale(false);

    if (keepClips) {
      setStatusMessage(t("Modelo cargado: calcula los pesos en Esqueleto para ver las animaciones sobre él"));
    }

    // El archivo trae esqueleto y pesos: queda listo para animar sus clips
    if (info.rig) {
      clearSkeletonUi();
      setSkeletonData(tauriSkeletonToViewer(await invoke<TauriSkeletonData>("get_skeleton_data")));
      setSkeletonLoaded(true);
      const weights = decodeWeights(await invoke<ArrayBuffer>("get_weights_data"));
      setWeightsData(weights);
      setBoneNames(weights.boneNames);
      setAutorigComplete(true);
      const imported = info.rig.clips.map((c) => ({ ...c, id: createClip(c.name, c.fps).id }));
      setClips(imported);
      setActiveClipId(imported[0]?.id);
      pipeline.markCompleted("skeleton");
      const animations = tn(imported.length, "{n} animación", "{n} animaciones");
      setStatusMessage(
        t("Modelo cargado: {vertices} vertices, esqueleto de {bones} huesos y {animations} ({format})", {
          vertices: info.num_vertices.toLocaleString(),
          bones: info.rig.num_bones,
          animations,
          format: info.format,
        })
      );
    }

    // Pipeline: importado; se muestra lo que trae el archivo
    pipeline.markCompleted("import");
  };

  /** Cuenta las elecciones de plantilla y de forma de cuerpo: una respuesta
   * vieja no pisa a la última */
  let skeletonRequest = 0;
  const handleSkeletonChange = (presetId: string) =>
    undoable(async (done) => {
      const request = ++skeletonRequest;
      const previous = selectedSkeleton();
      try {
        setSelectedSkeleton(presetId);

        const data = await invoke<TauriSkeletonData>("select_skeleton", { presetId });
        if (request !== skeletonRequest) return;
        done(`Plantilla: ${skeletonPresets().find((p) => p.id === presetId)?.name ?? presetId}`);
        recordTemplateUse(presetId);
        setSkeletonData(tauriSkeletonToViewer(data));
        setSkeletonLoaded(true);
        setFitInfo(undefined);
        setAutorigComplete(false);
        const plan = (await invoke<BodyPlan | null>("get_body_plan", { presetId })) ?? undefined;
        if (request !== skeletonRequest) return;
        setBodyPlan(plan);

        const preset = skeletonPresets().find((p) => p.id === presetId);
        if (preset) {
          setStatusMessage(t("Esqueleto seleccionado: {name} ({n} huesos)", { name: preset.name, n: preset.numBones }));
        }

        setAutorigComplete(false);
        setWeightsData(undefined);
        setSkeletonTransform({ ...defaultTransform });
        setBoneEditMode(false);
      } catch (e) {
        console.error("Skeleton error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        // La lista vuelve a mostrar la plantilla que sigue puesta
        if (request === skeletonRequest) setSelectedSkeleton(previous);
      }
    });

  const handleAutorig = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setProgress({ value: 0, label: t("Preparando...") });
        setStatusMessage(t("Ejecutando autorig..."));

        const config = autorigConfig();

        const onProgress = new Channel<Progress>();
        onProgress.onmessage = (msg) => {
          setProgress({ value: msg.percent, label: tBackend(msg.message) });
        };

        await invoke("run_autorig", {
          config: {
            quality: config.quality,
            diffusion_weight: config.diffusionWeight,
            max_influences: config.maxInfluences,
          },
          onProgress,
        });
        done(t("Calcular pesos"));

        setProgress({ value: 100, label: t("Cargando pesos en el visor...") });
        const viewerWeights = decodeWeights(await invoke<ArrayBuffer>("get_weights_data"));
        setWeightsData(viewerWeights);
        setBoneNames(viewerWeights.boneNames);

        const skelData = await invoke<TauriSkeletonData>("get_skeleton_data");
        setSkeletonData(tauriSkeletonToViewer(skelData));

        setIsProcessing(false);
        setAutorigComplete(true);
        setWeightsNotice(undefined);
        setAutorigError(undefined);
        setPaintMirrorLoaded(false);
        setProgress(undefined);
        setStatusMessage(t("Autorig completado - {n} huesos procesados", { n: viewerWeights.numBones }));

        // Pipeline: mark skeleton as completed
        pipeline.markCompleted("skeleton");
      } catch (e) {
        console.error("Autorig error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        setIsProcessing(false);
        setProgress(undefined);
        // Que no pase desapercibido: sin pesos no se puede animar ni pintar
        const message = tBackend(String(e).replace(/^Error:\s*/, ""));
        setAutorigError(message);
        void confirmAction({
          title: t("No se pudieron calcular los pesos"),
          message: t("{message}\n\nPrueba con calidad \"rápida\", revisa que el esqueleto quede dentro de la malla o repara la malla (Preparar → Reparar) y vuelve a calcularlos.", { message }),
          confirmLabel: t("Entendido"),
        });
      }
    });

  // ═══════════════════════════════════════════════════════════════════════════
  // ANIMACIÓN
  // ═══════════════════════════════════════════════════════════════════════════

  const activeClip = () => clips().find((c) => c.id === activeClipId());
  const boneIndex = createMemo(() => new Map((skeletonData()?.bones ?? []).map((b, i) => [b.name, i])));
  const rigBones = createMemo(() =>
    (skeletonData()?.bones ?? []).map((b) => ({ name: b.name, position: b.position as Vec3, parent: b.parent }))
  );
  /** Esqueleto + rig: orientación de las articulaciones, simetría y la pila de evaluación */
  const rigCtx = createMemo(() => createRigContext(rigBones(), rigSettings()));

  // Grupos automáticos la primera vez que aparece un esqueleto (no pasa por el historial)
  createEffect(
    on(
      () => rigBones().map((b) => b.name).join("|"),
      (names) => {
        if (!names) return;
        const s = untrack(rigSettings);
        if (s.groups.length === 0) setRigSettings(withAutoGroups(s, untrack(rigBones)));
      }
    )
  );

  // Lo que el visor dibuja y permite del rig
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const ctx = rigCtx();
    if (ctx.bones.length === 0) {
      v.setRigDisplay(null);
      return;
    }
    const s = ctx.settings;
    const props = ctx.bones.map((b) => boneProps(s, b.name));
    v.setRigDisplay({
      colors: ctx.bones.map((b) => rigBoneColor(s, b.name)),
      hidden: ctx.bones.map((b) => isBoneHidden(s, b.name)),
      locked: props.map((p) => p.locked),
      shapes: props.map((p) => p.shape),
      lockTranslation: props.map((p) => p.lockTranslation),
      deform: props.map((p) => p.deform),
      frames: ctx.frames,
      constrain: constrainer(ctx),
      controls: s.controls,
    });
  });

  // La selección múltiple la lleva el visor: al cambiar la activa, se relee
  createEffect(
    on(
      () => viewSettings().selectedBone,
      () => queueMicrotask(() => setSelectedJoints(viewerRef?.getSelection() ?? []))
    )
  );
  /** Hay rig para animar: esqueleto con pesos sobre la malla que se ve */
  const animationReady = () =>
    !!skeletonData() &&
    (!meshLoaded() ||
      (autorigComplete() && !!weightsData() && weightsData()!.numBones === skeletonData()!.bones.length));
  const animating = () => pipeline.activeStep() === "animate" && animationReady();
  /** Qué falta para animar, dicho para el usuario (`undefined` si nada) */
  const animationBlocker = createMemo(() => {
    if (!skeletonData()) return t("Falta el esqueleto: elige una plantilla en la sección Esqueleto.");
    if (!meshLoaded()) return undefined;
    const w = weightsData();
    if (autorigComplete() && w && w.numBones !== skeletonData()!.bones.length) {
      return t("Los pesos son de otro esqueleto ({n} huesos; el esqueleto tiene {m}): vuelve a calcularlos en Esqueleto → Pesos.", { n: w.numBones, m: skeletonData()!.bones.length });
    }
    if (autorigComplete() && w) return undefined;
    if (autorigError()) return t("El último cálculo de pesos falló: {e}", { e: autorigError()! });
    if (weightsNotice()) return t("{notice} y los pesos se descartaron: vuelve a calcularlos en Esqueleto → Pesos.", { notice: weightsNotice()! });
    return t("Faltan los pesos: calcúlalos en Esqueleto → 4. Pesos (después se pueden pintar).");
  });

  // Fuera del paso Animar, las animaciones del modelo se reproducen una tras
  // otra con la barra de reproducción (sin editar keys)
  const [previewTime, setPreviewTime] = createSignal<number | null>(null);
  const [previewPlaying, setPreviewPlaying] = createSignal(false);
  const [previewLoop, setPreviewLoop] = createPersisted("playback.loop", true);
  /** Clips con keys en fila, cada uno desde donde termina el anterior (segundos) */
  const sequence = createMemo(() => {
    let start = 0;
    return clips()
      .filter((c) => c.tracks.length > 0 && c.fps > 0)
      .map((clip) => {
        const duration = (clip.end - clip.start + 1) / clip.fps;
        const segment = { clip, start, duration };
        start += duration;
        return segment;
      });
  });
  const sequenceLength = () => sequence().reduce((sum, s) => sum + s.duration, 0);
  const playbackSegments = createMemo<PlaybackSegment[]>(() =>
    sequence().map((s) => ({ name: s.clip.name, start: s.start, duration: s.duration }))
  );
  const showPlayback = () => pipeline.activeStep() !== "animate" && animationReady() && sequence().length > 0;
  /** La barra muestra una pose (reproduciendo o en pausa fuera del reposo) */
  const previewing = () => showPlayback() && previewTime() !== null;
  const togglePreview = () => {
    if (previewPlaying()) return setPreviewPlaying(false);
    if (previewTime() === null || previewTime()! >= sequenceLength()) setPreviewTime(0);
    setPreviewPlaying(true);
  };
  const stopPreview = () => {
    setPreviewPlaying(false);
    setPreviewTime(null);
  };
  // Sin barra (paso Animar, sin rig): vuelve al reposo
  createEffect(() => {
    if (!showPlayback()) untrack(stopPreview);
  });

  // El visor entra en modo animación en el paso Animar o al reproducir con la
  // barra (y rehace el rig solo cuando cambian malla, pesos o esqueleto)
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const on = animating();
    const preview = previewing();
    untrack(() => {
      if (!on) setPlaying(false);
      v.setAnimationMode(on || preview);
      // La primera vez ya hay una animación donde poner keys
      if (on && clips().length === 0) handleNewClip();
    });
  });

  // LOD al animar: con una malla muy pesada se pide al backend una versión
  // decimada con pesos (en segundo plano); el visor sigue con la completa hasta
  // que llega y la usa solo mientras dura la animación. Ver lib/lod.ts.
  // Una sola petición en vuelo; si algo cambia mientras tanto se repite al terminar.
  // Una versión que ya dio "sin LOD" no se vuelve a pedir hasta que cambie.
  let lodInFlight = false;
  let lodDirty = false;
  let lodNullFor = -1;
  const requestAnimationLod = async (v: NonNullable<ReturnType<typeof viewer>>): Promise<void> => {
    if (lodInFlight) {
      lodDirty = true;
      return;
    }
    const version = v.getLodVersion();
    if (v.hasAnimationLod() || lodNullFor === version) return;
    lodInFlight = true;
    try {
      const data = await fetchAnimationLod();
      if (!v.setAnimationLod(data, version)) {
        // Cambió la malla o los pesos mientras se calculaba: se pide de nuevo; si no, no hay LOD para esta versión
        if (v.getLodVersion() !== version) lodDirty = true;
        else lodNullFor = version;
      }
    } catch (e) {
      lodNullFor = version;
      console.warn("LOD al animar:", e);
    } finally {
      lodInFlight = false;
    }
    if (lodDirty) {
      lodDirty = false;
      void requestAnimationLod(v);
    }
  };
  // Booleano estable: previewTime() cambia en cada cuadro y no debe re-disparar el efecto
  const inAnimationMode = createMemo(() => animating() || previewing());
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const active = inAnimationMode();
    weightsData();
    skeletonData();
    const heavy = meshInfo().faces >= LOD_FROM_FACES;
    const enabled = animationLod();
    untrack(() => {
      if (!enabled) {
        if (v.hasAnimationLod()) v.setAnimationLod(null);
      } else if (active && heavy) {
        void requestAnimationLod(v);
      }
    });
  });
  // El LOD se dibuja solo mientras se reproduce; en pausa o editando, la malla completa
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const reproducing = playing() || previewPlaying();
    v.setLodActive(reproducing);
  });

  // Pose del cuadro actual
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    weightsData();
    const ctx = rigCtx();
    if (animating()) {
      if (puppeteering()) return;
      // La pose de las keys (FK) queda a mano para rehacer el IK mientras se arrastra un control
      if (mixing()) {
        const { pose, top } = mixKeys(displayMixer(), clips(), frame(), ctx);
        lastFkPose = pose;
        v.setPose(runPoseStack(clonePose(pose), ctx, top ? { clip: top.clip, frame: top.frame } : {}));
      } else {
        const clip = clipPreview() ?? activeClip();
        lastFkPose = samplePose(clip, frame(), ctx.boneIndex, ctx.rotation);
        v.setPose(runPoseStack(clonePose(lastFkPose), ctx, { clip, frame: frame() }));
      }
      setPoseTick((t) => t + 1);
      return;
    }
    const t = previewTime();
    if (!previewing() || t === null) return;
    const segments = sequence();
    const segment = segments.find((s) => t < s.start + s.duration) ?? segments[segments.length - 1];
    const local = Math.min(t - segment.start, segment.duration);
    v.setPose(evaluatePose(segment.clip, segment.clip.start + local * segment.clip.fps, ctx));
  });

  /** Pose de las keys en el cuadro actual, antes del IK */
  let lastFkPose: Pose = emptyPose();

  /** IK en vivo: un control se mueve y las cadenas que lo usan lo siguen */
  const handleControlsDragged = () => {
    const v = viewer();
    if (!v || !animating() || (rigSettings().ikChains ?? []).length === 0) return;
    const pose = clonePose(lastFkPose);
    pose.controls = v.getPose().controls;
    v.setJointsPose(runPoseStack(pose, rigCtx(), { clip: activeClip(), frame: frame() }));
  };

  // Reproducción de la barra: al terminar vuelve a empezar (repetir) o se detiene
  createEffect(() => {
    if (!previewPlaying()) return;
    let last = performance.now();
    let handle = requestAnimationFrame(function tick(now: number) {
      const total = untrack(sequenceLength);
      let t = (untrack(previewTime) ?? 0) + (now - last) / 1000;
      last = now;
      if (t >= total) {
        if (!untrack(previewLoop)) {
          setPreviewTime(total);
          setPreviewPlaying(false);
          return;
        }
        t = total > 0 ? t % total : 0;
      }
      setPreviewTime(t);
      handle = requestAnimationFrame(tick);
    });
    onCleanup(() => cancelAnimationFrame(handle));
  });

  // Reproducción en bucle dentro del rango del clip
  createEffect(() => {
    if (!playing()) return;
    let last = performance.now();
    let handle = requestAnimationFrame(function tick(now: number) {
      const clip = untrack(activeClip);
      if (!clip) {
        setPlaying(false);
        return;
      }
      let next = untrack(frame) + ((now - last) / 1000) * clip.fps;
      last = now;
      // Con la mezcla, se recorren todas las capas
      const [start, end] = untrack(mixing) ? untrack(mixerView) : [clip.start, clip.end];
      if (next >= end + 1 || next < start) next = start + Math.max(0, next - end - 1);
      setFrame(next);
      handle = requestAnimationFrame(tick);
    });
    onCleanup(() => {
      cancelAnimationFrame(handle);
      setFrame((f) => Math.round(f));
    });
  });

  /**
   * Filas de la línea de tiempo: articulaciones con algo que girar, en orden
   * de árbol (sin las ocultas), y después los controles
   */
  const timelineRows = createMemo<TimelineRow[]>(() => {
    const bones = skeletonData()?.bones ?? [];
    const s = rigSettings();
    const children = bones.map((_, j) => bones.flatMap((b, i) => (b.parent === j ? [i] : [])));
    const rows: TimelineRow[] = [];
    const visit = (j: number, depth: number) => {
      const animatable = bones[j].parent === null || children[j].length > 0;
      if (animatable && !isBoneHidden(s, bones[j].name)) rows.push({ joint: j, bone: bones[j].name, depth });
      children[j].forEach((c) => visit(c, depth + 1));
    };
    bones.forEach((b, j) => b.parent === null && visit(j, 0));
    for (const c of s.controls) rows.push({ joint: -1, bone: c.id, label: c.name, depth: 0, control: true });
    for (const c of s.ikChains ?? []) rows.push({ joint: -1, bone: c.id, label: c.name, depth: 0, ik: true });
    for (const c of s.constraints ?? []) rows.push({ joint: -1, bone: c.id, label: c.name, depth: 0, ik: true, constraint: true });
    return rows;
  });

  const replaceClip = (clip: AnimationClip) => {
    setClips((list) => list.map((c) => (c.id === clip.id ? clip : c)));
  };

  /** Cambio de las keys del clip activo, con deshacer */
  const editClip = async (description: string, change: (clip: AnimationClip) => AnimationClip) => {
    const clip = activeClip();
    if (!clip) return;
    const next = change(clip);
    if (next === clip) return;
    await history.execute(description, { kind: "clip", data: { before: clip, after: next } });
  };

  /** Silencia o reactiva pistas desde la línea de tiempo; `branch` suma los huesos que cuelgan de cada fila */
  const handleMuteRows = (rows: TimelineRow[], muted: boolean, branch: boolean) => {
    const bones = skeletonData()?.bones ?? [];
    const refs: TrackRef[] = [];
    const addBranch = (j: number) => {
      refs.push({ bone: bones[j].name });
      bones.forEach((b, i) => b.parent === j && addBranch(i));
    };
    for (const row of rows) {
      if (row.group) refs.push(...row.group.members.map((bone) => ({ bone })));
      else if (row.control) refs.push({ bone: row.bone, kind: "control" });
      else if (row.ik) refs.push({ bone: row.bone, kind: "ik" });
      else if (branch && bones[row.joint]) addBranch(row.joint);
      else refs.push({ bone: row.bone });
    }
    void editClip(muted ? t("Silenciar pista") : t("Activar pista"), (clip) => setTracksMuted(clip, refs, muted));
  };

  const handleNewClip = () => {
    const clip = createClip(t("Acción {n}", { n: clips().length + 1 }), activeClip()?.fps ?? 24);
    setClips([...clips(), clip]);
    setActiveClipId(clip.id);
    setKeySelection(new Set<string>());
    setFrame(clip.start);
  };

  const handleDuplicateClip = () => {
    const clip = activeClip();
    if (!clip) return;
    const copy = duplicateClip(clip, t("{name} (copia)", { name: clip.name }));
    setClips([...clips(), copy]);
    setActiveClipId(copy.id);
  };

  const handleDeleteClip = async () => {
    const before = clips();
    const clip = activeClip();
    if (!clip) return;
    const after = before.filter((c) => c.id !== clip.id);
    await history.execute(t("Borrar animación"), {
      kind: "clips",
      data: { before, after, activeBefore: clip.id, activeAfter: after[after.length - 1]?.id },
    });
  };

  // Animaciones básicas que admite el esqueleto (ver lib/presetAnimations.ts)
  const body = createMemo(() => analyzeBody(skeletonData()?.bones ?? []));
  const presetAnimations = createMemo(() => {
    const b = body();
    return b ? availableAnimations(b) : [];
  });

  const handleAddPresetClip = async (id: PresetAnimationId) => {
    const b = body();
    const preset = presetAnimations().find((p) => p.id === id);
    if (!b || !preset) return;
    const before = clips();
    const active = activeClip();
    // La acción vacía que se crea al entrar al paso sobra
    const kept = active && active.tracks.length === 0 ? before.filter((c) => c.id !== active.id) : before;
    const names = new Set(kept.map((c) => c.name));
    let name = preset.name;
    for (let i = 2; names.has(name); i++) name = `${preset.name} ${i}`;
    // Son keys FK: las cadenas de IK las siguen solas mientras no se muevan sus controles
    const clip = generateAnimation(b, id, { verticalSwim: selectedSkeleton() === "plan:dolphin" || bodyPlan()?.flukes === true }, name);
    await history.execute(t("Animación: {name}", { name }), {
      kind: "clips",
      data: { before, after: [...kept, clip], activeBefore: active?.id, activeAfter: clip.id },
    });
    setKeySelection(new Set<string>());
    setFrame(clip.start);
  };

  /**
   * Keys en el cuadro actual con la pose que muestra el visor. El
   * desplazamiento solo se guarda en la raíz, en las articulaciones corridas
   * y en las que ya tienen keys de desplazamiento.
   */
  const insertKeysFor = (joints: number[], controls: string[] = []) => {
    const v = viewer();
    const bones = skeletonData()?.bones;
    if (!v || !bones || !animating()) return;
    if (!activeClip()) handleNewClip();
    const clip = activeClip();
    const s = rigSettings();
    const entries = [
      ...joints.flatMap((j) => {
        const pose = v.getJointPose(j);
        if (!pose || !bones[j]) return [];
        const name = bones[j].name;
        const track = clip?.tracks.find((t) => t.bone === name && !t.kind);
        const moved = Math.hypot(...pose.translation) > 1e-9;
        const withOffset =
          !boneProps(s, name).lockTranslation && (bones[j].parent === null || moved || (track?.translation.length ?? 0) > 0);
        return [{ bone: name, rotation: pose.rotation, translation: withOffset ? pose.translation : undefined }];
      }),
      ...controls.map((id) => ({ bone: id, kind: "control" as const, ...v.getControlPose(id) })),
    ];
    if (entries.length === 0) return;
    const f = Math.round(frame());
    void editClip(entries.length === 1 ? t("Insertar key") : t("Insertar keys"), (c) =>
      insertKeys(c, f, entries, keyInterpolation())
    );
    const label = (e: (typeof entries)[number]) => ("kind" in e ? s.controls.find((c) => c.id === e.bone)?.name ?? e.bone : e.bone);
    setStatusMessage(
      entries.length === 1 ? t("Key de {name} en el cuadro {f}", { name: label(entries[0]), f }) : t("Keys de {n} articulaciones en el cuadro {f}", { n: entries.length, f })
    );
  };

  /** I: el control o las articulaciones elegidas, o todas si no hay selección */
  const handleInsertKey = () => {
    const control = selectedControl();
    if (control) return insertKeysFor([], [control]);
    const selected = selectedJoints().length > 0 ? selectedJoints() : viewSettings().selectedBone >= 0 ? [viewSettings().selectedBone] : [];
    insertKeysFor(selected.length > 0 ? selected : timelineRows().flatMap((r) => (r.control ? [] : [r.joint])));
  };

  const handlePoseEdited = (joints: number[]) => {
    liveEdit = null;
    setPoseTick((t) => t + 1);
    if (autoKey()) insertKeysFor(joints);
  };

  const handleControlPoseEdited = (id: string) => {
    if (autoKey()) insertKeysFor([], [id]);
  };

  /**
   * Cambio de pose hecho por una herramienta (reiniciar, espejo, pegar,
   * biblioteca…): se ve en el visor y, con auto-key, queda en keys
   */
  const applyPoseEdit = (pose: Pose, status?: string) => {
    const v = viewer();
    if (!v || !animating()) return;
    v.applyPartialPose(pose);
    setPoseTick((t) => t + 1);
    const joints = [...new Set([...pose.rotations.keys(), ...pose.translations.keys()])];
    if (autoKey()) insertKeysFor(joints, [...pose.controls.keys()]);
    if (status) setStatusMessage(status);
  };

  // ─── Rig: propiedades de los huesos, grupos, controles y reposo ───────────

  const changeRig = (description: string, next: RigSettings) =>
    history.execute(description, { kind: "rig", data: { before: rigSettings(), after: next } });

  /** Articulaciones elegidas (la activa incluida), o ninguna */
  const jointSelection = () => {
    const active = viewSettings().selectedBone;
    const set = new Set(selectedJoints());
    if (active >= 0) set.add(active);
    return [...set].filter((j) => j < rigBones().length);
  };

  /** Resortes (F8) en los apéndices que cuelgan: orejas, colas, antenas, trompas y tentáculos sin IK */
  const handleAutoSprings = () => {
    const ctx = rigCtx();
    const body = ctx.body;
    if (!body) {
      setStatusMessage(t("No se reconoció el cuerpo: pon los resortes a mano en cada hueso"));
      return;
    }
    const withIk = new Set((ctx.settings.ikChains ?? []).filter((c) => !c.disabled).flatMap((c) => c.joints));
    const presets = { ear: "jiggle", antenna: "jiggle", tail: "follow", trunk: "follow", tentacle: "follow" } as const;
    let settings = rigSettings();
    let count = 0;
    for (const chain of body.chains) {
      const preset = presets[chain.kind as keyof typeof presets];
      if (!preset) continue;
      const names = chain.rotating.map((j) => ctx.bones[j].name).filter((n) => !withIk.has(n));
      if (names.length === 0) continue;
      const spring = SPRING_PRESETS.find((x) => x.id === preset)!.settings;
      settings = withBoneProps(settings, names, { spring: { ...spring } });
      count += names.length;
    }
    if (count === 0) {
      setStatusMessage(t("No hay orejas, colas, antenas ni trompas sin IK para poner resortes"));
      return;
    }
    void changeRig(t("Resortes automáticos"), settings);
    setStatusMessage(t("Resortes en {n} articulaciones: se ven al reproducir (se hornean al exportar)", { n: count }));
  };

  const changeBoneProps = (description: string, change: Partial<BoneProps>) => {
    const names = jointSelection().map((j) => rigBones()[j].name);
    if (names.length > 0) void changeRig(description, withBoneProps(rigSettings(), names, change));
  };

  /** Roll de los huesos elegidos: automático, hacia la cámara, la superficie o el espejo */
  const handleRoll = (mode: RollMode) => {
    const ctx = rigCtx();
    const v = viewer();
    let next = rigSettings();
    for (const j of jointSelection()) {
      const frame = ctx.frames[j];
      let roll: number | null = 0;
      if (mode === "view" && v) roll = rollToward(frame, vec.cross(frame.y, v.cameraDirection()));
      else if (mode === "normal" && v) {
        const n = v.nearestNormal(ctx.bones[j].position);
        roll = n ? rollToward(frame, vec.cross(frame.y, n)) : null;
      } else if (mode === "mirror") {
        const m = ctx.mirror[j];
        roll = m === null ? null : rollToward(frame, vec.scale(reflectVector(ctx.frames[m].x, ctx.symmetry.normal), -1));
      }
      if (roll !== null) next = withBoneProps(next, [ctx.bones[j].name], { roll: Math.abs(roll) < 1e-9 ? undefined : roll });
    }
    if (next !== rigSettings()) void changeRig(t("Roll"), next);
  };

  /** Giro (ejes locales, grados) y desplazamiento de la articulación activa, como los muestra el visor */
  const activeJointPose = createMemo(() => {
    poseTick();
    const v = viewer();
    const j = viewSettings().selectedBone;
    const ctx = rigCtx();
    if (!v || !animating() || j < 0 || !ctx.bones[j]) return undefined;
    const pose = v.getJointPose(j);
    if (!pose) return undefined;
    const mode = boneProps(ctx.settings, ctx.bones[j].name).rotationMode;
    return { rotation: eulerDegrees(pose.rotation, ctx.frames[j], mode), translation: pose.translation };
  });

  const setActiveJointPose = (change: { rotation?: Vec3; translation?: Vec3 }) => {
    const j = viewSettings().selectedBone;
    const ctx = rigCtx();
    if (j < 0 || !ctx.bones[j]) return;
    const pose = emptyPose();
    if (change.rotation) {
      const p = boneProps(ctx.settings, ctx.bones[j].name);
      const q = fromEulerDegrees(change.rotation, ctx.frames[j], p.rotationMode);
      pose.rotations.set(j, applyRotationLocks(q, ctx.frames[j], p.lockRotation, p.rotationMode));
    }
    if (change.translation) pose.translations.set(j, change.translation);
    applyPoseEdit(pose);
  };

  const handleAutoGroups = () => void changeRig(t("Grupos automáticos"), withAutoGroups(rigSettings(), rigBones()));

  const handleNewGroup = () => {
    const names = jointSelection().map((j) => rigBones()[j].name);
    if (names.length === 0) return;
    const s = rigSettings();
    const id = newRigId("group");
    const hue = (s.groups.length * 67) % 360;
    const color = `#${new THREE.Color().setHSL(hue / 360, 0.65, 0.58).getHexString()}`;
    const next = withBoneProps({ ...s, groups: [...s.groups, { id, name: t("Grupo {n}", { n: s.groups.length + 1 }), color }] }, names, { group: id });
    void changeRig(t("Grupo nuevo"), next);
  };

  const handleSelectGroup = (groupId: string) => {
    const s = rigSettings();
    const joints = rigBones().flatMap((b, i) => (s.bones[b.name]?.group === groupId && !isBoneHidden(s, b.name) ? [i] : []));
    if (joints.length > 0) selectJoints(joints, joints[0]);
  };

  /** Selección desde la app (panel, línea de tiempo, atajos): el visor la muestra */
  const selectJoints = (joints: number[], active: number) => {
    setSelectedControl(undefined);
    viewerRef?.setSelection(joints, active);
    setSelectedJoints(viewerRef?.getSelection() ?? joints);
    setViewSettings((prev) => ({ ...prev, selectedBone: active }));
  };

  const handleSelectControl = (id: string | null) => {
    setSelectedControl(id ?? undefined);
    viewerRef?.selectControl(id);
    if (id) {
      setSelectedJoints([]);
      setViewSettings((prev) => ({ ...prev, selectedBone: -1 }));
    }
  };

  const handleAddControl = async () => {
    const ctx = rigCtx();
    const s = rigSettings();
    const j = viewSettings().selectedBone;
    const bone = ctx.bones[j];
    // En la articulación activa, o en el centro del esqueleto
    const center = ([0, 1, 2] as const).map(
      (k) => ctx.bones.reduce((sum, b) => sum + b.position[k], 0) / Math.max(ctx.bones.length, 1)
    ) as Vec3;
    const position: Vec3 = bone ? [...bone.position] : center;

    const control: RigControl = {
      id: newRigId("ctl"),
      name: bone ? `${bone.name}_ctl` : t("Control {n}", { n: s.controls.length + 1 }),
      parent: bone?.name ?? null,
      shape: "circle",
      position,
      size: (ctx.body?.size ?? 1) * 0.05,
    };
    await changeRig(t("Agregar control"), { ...s, controls: [...s.controls, control] });
    handleSelectControl(control.id);
  };

  // ─── Estructura del esqueleto ─────────────────────────────────────────────

  /** Esqueletos guardados como plantilla propia (para otros modelos) */
  const [customSkeletons, setCustomSkeletons] = createPersisted<{ id: string; name: string; bones: EditBone[] }[]>("skeleton.custom", []);

  const editBones = (): EditBone[] =>
    (skeletonData()?.bones ?? []).map((b) => ({ name: b.name, position: [...b.position] as Vec3, parent: b.parent }));

  /** Manda la estructura nueva al backend; los pesos ya no sirven */
  const sendSkeletonBones = async (bones: EditBone[]) => {
    const data = await invoke<TauriSkeletonData>("set_skeleton_bones", { bones });
    setSkeletonData(tauriSkeletonToViewer(data));
    setSkeletonLoaded(true);
    setSelectedSkeleton(undefined);
    setBodyPlan(undefined);
    setFitInfo(undefined);
    dropWeights(t("Cambiaste la estructura del esqueleto"));
  };

  const changeSkeletonBones = async (description: string, after: EditBone[], select?: number) => {
    try {
      await history.execute(description, { kind: "skeletonBones", data: { before: editBones(), after } });
      if (select !== undefined) selectJoints([select], select);
      setStatusMessage(t("{description}: {n} huesos", { description, n: after.length }));
      return true;
    } catch (e) {
      console.error("Skeleton edit error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      return false;
    }
  };

  const handleAddChildBone = () => {
    const j = viewSettings().selectedBone;
    const bones = editBones();
    if (!bones[j]) return;
    const { bones: after, index } = addChildBone(bones, j, bodyAxes(rigCtx().body).up);
    void changeSkeletonBones(t("Hueso nuevo en {name}", { name: bones[j].name }), after, index);
  };

  const handleDeleteBone = () => {
    const j = viewSettings().selectedBone;
    const bones = editBones();
    if (!bones[j]) return;
    const after = removeBone(bones, j);
    if (!after) {
      setStatusMessage(t("El esqueleto necesita al menos un hueso"));
      return;
    }
    void changeSkeletonBones(t("Borrar {name}", { name: bones[j].name }), after);
  };

  /** Renombra un hueso y lo que lo nombra: propiedades del rig, cadenas, restricciones, controles y pistas */
  const handleRenameBone = async (name: string) => {
    const j = viewSettings().selectedBone;
    const bones = editBones();
    const from = bones[j]?.name;
    if (!from || name === from) return;
    if (bones.some((b) => b.name === name)) {
      setStatusMessage(t("Ya hay un hueso «{name}»", { name }));
      return;
    }
    const after = bones.map((b, i) => (i === j ? { ...b, name } : b));
    if (!(await changeSkeletonBones(t("Renombrar {from} a {name}", { from, name }), after, j))) return;
    const s = rigSettings();
    const rename = (n: string) => (n === from ? name : n);
    const renamedBones = { ...s.bones };
    if (renamedBones[from]) {
      renamedBones[name] = renamedBones[from];
      delete renamedBones[from];
    }
    await changeRig(t("Renombrar en el rig"), {
      ...s,
      bones: renamedBones,
      controls: s.controls.map((c) => (c.parent === from ? { ...c, parent: name } : c)),
      ikChains: (s.ikChains ?? []).map((c) => ({ ...c, joints: c.joints.map(rename) })),
      constraints: s.constraints?.map((c) => ({
        ...c,
        owner: rename(c.owner),
        target: c.target === from ? name : c.target,
        joints: c.joints?.map(rename),
      })),
    });
    const before = clips();
    const renamed = before.map((c) => ({ ...c, tracks: c.tracks.map((t) => (!t.kind && t.bone === from ? { ...t, bone: name } : t)) }));
    await history.execute(t("Renombrar en las animaciones"), {
      kind: "clips",
      data: { before, after: renamed, activeBefore: activeClipId(), activeAfter: activeClipId() },
    });
  };

  const handleExportSkeletonJson = async () => {
    const bones = editBones();
    if (bones.length === 0) return;
    const stem = (fileName() ?? "esqueleto").replace(/\.[^.]+$/, "");
    const path = await save({ title: t("Exportar esqueleto"), defaultPath: `${stem} - esqueleto.json`, filters: [{ name: t("Esqueleto JSON"), extensions: ["json"] }] });
    if (!path) return;
    try {
      await invoke("write_text_file", { path, contents: skeletonToJson(stem, bones) });
      setStatusMessage(t("Esqueleto exportado: {path}", { path }));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  const handleImportSkeletonJson = async () => {
    const picked = await pickTextFile(".json");
    if (!picked) return;
    try {
      const { bones } = skeletonFromJson(picked.text);
      if (await changeSkeletonBones(t("Esqueleto de {name}", { name: picked.name }), bones)) {
        setStatusMessage(t("Esqueleto de {name}: {n} huesos. Ajústalo al modelo o muévelo a mano", { name: picked.name, n: bones.length }));
      }
    } catch (e) {
      setStatusMessage(t("No se pudo leer {name}: {e}", { name: picked.name, e: tBackend(e instanceof Error ? e.message : String(e)) }));
    }
  };

  const skeletonEditPanel = (
    <SkeletonEditPanel
      selectedName={skeletonData()?.bones[viewSettings().selectedBone]?.name}
      disabled={isProcessing()}
      onAddChild={handleAddChildBone}
      onDelete={handleDeleteBone}
      onRename={(name) => void handleRenameBone(name)}
      onExportJson={() => void handleExportSkeletonJson()}
      onImportJson={() => void handleImportSkeletonJson()}
      custom={customSkeletons().map((s) => ({ id: s.id, name: s.name, bones: s.bones.length }))}
      onSaveCustom={(name) => {
        setCustomSkeletons([...customSkeletons(), { id: `skel-${Date.now().toString(36)}`, name, bones: editBones() }]);
        setStatusMessage(t("Esqueleto guardado: {name}", { name }));
      }}
      onApplyCustom={(id) => {
        const s = customSkeletons().find((x) => x.id === id);
        if (s) void changeSkeletonBones(t("Esqueleto: {name}", { name: s.name }), s.bones.map((b) => ({ ...b, position: [...b.position] as Vec3 })));
      }}
      onDeleteCustom={(id) => setCustomSkeletons(customSkeletons().filter((x) => x.id !== id))}
    />
  );

  const sendRestPose = async (positions: Vec3[]) => {
    const data = await invoke<TauriSkeletonData>("apply_rest_pose", { positions });
    setSkeletonData(tauriSkeletonToViewer(data));
  };

  const handleApplyRest = async () => {
    const v = viewer();
    const skeleton = skeletonData();
    if (!v || !skeleton || !animating()) return;
    const from = skeleton.bones.map((b) => [...b.position] as Vec3);
    const to = v.getPosedJointPositions();
    try {
      await history.execute(t("Aplicar pose como reposo"), { kind: "restPose", data: { from, to } });
      setStatusMessage(
        clips().some((c) => c.tracks.length > 0)
          ? t("Pose aplicada como reposo: las keys ahora giran desde el reposo nuevo")
          : t("Pose aplicada como reposo")
      );
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  /** Todas las articulaciones y controles al reposo */
  const handleClearPose = () => {
    const v = viewer();
    if (!v) return;
    const current = v.getPose();
    const reset = emptyPose();
    for (const j of current.rotations.keys()) reset.rotations.set(j, [0, 0, 0, 1]);
    for (const j of current.translations.keys()) reset.translations.set(j, [0, 0, 0]);
    for (const id of current.controls.keys()) reset.controls.set(id, { rotation: [0, 0, 0, 1], translation: [0, 0, 0] });
    applyPoseEdit(reset, t("Pose de reposo"));
  };

  const rigPanel = () => (
    <RigPanel
      boneNames={rigBones().map((b) => b.name)}
      settings={rigSettings()}
      selection={jointSelection()}
      active={viewSettings().selectedBone}
      hasMirror={(rigCtx().mirror[viewSettings().selectedBone] ?? null) !== null}
      hasMesh={meshLoaded()}
      rotation={activeJointPose()?.rotation}
      translation={activeJointPose()?.translation}
      posing={animating()}
      selectedControl={selectedControl()}
      onChange={(description, next) => void changeRig(description, next)}
      onBoneProps={changeBoneProps}
      onRoll={handleRoll}
      onRotation={(rotation) => setActiveJointPose({ rotation })}
      onTranslation={(translation) => setActiveJointPose({ translation })}
      onAutoGroups={handleAutoGroups}
      onSelectGroup={handleSelectGroup}
      onNewGroup={handleNewGroup}
      onAddControl={() => void handleAddControl()}
      onSelectControl={handleSelectControl}
      onApplyRest={() => void handleApplyRest()}
      onAutoSprings={handleAutoSprings}
      onClearPose={handleClearPose}
    />
  );

  const handleDeleteKeys = () => {
    if (timelineMode() === "curves") {
      const refs = curveRefs();
      if (refs.size === 0) return;
      void editClip(t("Borrar keys"), (c) => deleteKeyRefs(c, refs, rigCtx().rotation));
      setCurveSelection(new Set<string>());
      return;
    }
    const selection = keySelection();
    if (selection.size === 0) return;
    void editClip(t("Borrar keys"), (c) => deleteKeys(c, selection));
    setKeySelection(new Set<string>());
  };

  const handleMoveKeys = (delta: number) => {
    const selection = keySelection();
    void editClip(t("Mover keys"), (c) => moveKeys(c, selection, delta));
    setKeySelection(new Set([...selection].map((id) => {
      const { bone, frame: f } = parseKeyId(id);
      return keyId(bone, f + delta);
    })));
  };

  const handleKeyInterpolation = (interpolation: KeyInterpolation) => {
    setKeyInterpolation(interpolation);
    if (timelineMode() === "curves") {
      const refs = curveRefs();
      if (refs.size > 0) void editClip(t("Interpolación"), (c) => setInterpolation(c, refs, interpolation, rigCtx().rotation));
      return;
    }
    const selection = keySelection();
    if (selection.size > 0) void editClip(t("Interpolación"), (c) => setKeysInterpolation(c, selection, interpolation));
  };

  // ─── Edición de animación (F5): curvas, herramientas, marcadores ──────────

  /** Referencias (key de un grupo en un cuadro) de la selección del editor de curvas */
  const curveRefs = () => new Set([...curveSelection()].map((id) => keyRefId(parseCurveKeyId(id).ref)));
  /** Referencias de lo elegido en la vista activa */
  const toolRefs = () => {
    const clip = activeClip();
    if (!clip) return new Set<string>();
    return timelineMode() === "curves" ? curveRefs() : dopeToRefs(clip, keySelection());
  };

  /** Pistas que se ven en el editor de curvas: las elegidas o, sin selección, todas las que tienen keys */
  const curveTracks = createMemo(() => {
    const clip = clipPreview() ?? activeClip();
    if (!clip) return [];
    const names = new Set(jointSelection().map((j) => rigBones()[j]?.name).filter(Boolean));
    const control = selectedControl();
    const chain = selectedChain();
    const picked = clip.tracks.filter((t) =>
      t.kind === "control" ? t.bone === control : t.kind === "ik" ? t.bone === chain || t.bone === selectedConstraint() : names.has(t.bone)
    );
    // Sin selección, o si lo elegido no tiene keys, se ven todas las pistas
    return picked.length > 0 ? picked : clip.tracks;
  });

  const CHANNEL_COLORS = ["var(--color-red)", "var(--color-green)", "var(--color-cyan)"];
  const curveRows = createMemo<CurveChannelRow[]>(() => {
    const s = rigSettings();
    const rows: CurveChannelRow[] = [];
    for (const t of curveTracks()) {
      const owner =
        t.kind === "control"
          ? (s.controls.find((c) => c.id === t.bone)?.name ?? t.bone)
          : t.kind === "ik"
            ? (s.ikChains?.find((c) => c.id === t.bone)?.name ?? s.constraints?.find((c) => c.id === t.bone)?.name ?? t.bone)
            : t.bone;
      for (const group of ["rotation", "translation", "blend", "pin", "roll"] as ChannelGroup[]) {
        const keys = group === "rotation" ? t.rotation : group === "translation" ? t.translation : t[group];
        if (!keys || keys.length === 0) continue;
        GROUP_CHANNELS[group].forEach((label, channel) =>
          rows.push({
            id: `${t.kind ?? "b"}|${t.bone}|${group}|${channel}`,
            track: { bone: t.bone, kind: t.kind },
            group,
            channel,
            label,
            owner,
            color: group === "rotation" || group === "translation" ? CHANNEL_COLORS[channel] : "var(--color-yellow)",
          })
        );
      }
    }
    return rows;
  });

  const handleCurveEdit = (next: AnimationClip, commit: boolean, description: string) => {
    if (!commit) return void setClipPreview(next);
    setClipPreview(undefined);
    void editClip(description, () => next);
  };

  const handleTimelineTool = (tool: TimelineTool) => {
    const clip = activeClip();
    if (!clip) return;
    const rot = rigCtx().rotation;
    const refs = toolRefs();
    /** Sin selección, los filtros van sobre todo lo que se ve */
    const target = () => (refs.size > 0 ? refs : allRefs(clip, new Set(curveTracks().map((t) => `${t.kind ?? "b"}|${t.bone}`))));
    const needs = () => {
      if (refs.size > 0) return true;
      setStatusMessage(t("Elige keys primero"));
      return false;
    };
    const clearSelections = () => {
      setKeySelection(new Set<string>());
      setCurveSelection(new Set<string>());
    };
    switch (tool.op) {
      case "handles":
        if (needs()) void editClip(t("Manijas"), (c) => setHandleMode(c, refs, tool.value, rot));
        break;
      case "ease":
        if (needs()) void editClip({ in: t("Acelerar"), out: t("Frenar"), both: t("Acelerar y frenar"), none: t("Sin aceleración") }[tool.value], (c) => setEase(c, refs, tool.value, rot));
        break;
      case "scale":
        if (!(tool.factor > 0)) {
          setStatusMessage(t("Escalar: el factor tiene que ser mayor que 0"));
          break;
        }
        if (needs()) {
          void editClip(t("Escalar keys"), (c) => scaleKeys(c, refs, Math.round(frame()), tool.factor));
          clearSelections();
        }
        break;
      case "retime": {
        if (!(tool.factor > 0)) {
          setStatusMessage(t("Retiempo: el factor tiene que ser mayor que 0"));
          break;
        }
        if (!needs()) break;
        const frames = [...refs].map((id) => parseKeyRef(id).frame);
        const [a, b] = [Math.min(...frames), Math.max(...frames)];
        if (b <= a) {
          setStatusMessage(t("Retiempo: elige keys de al menos dos cuadros"));
          break;
        }
        void editClip(t("Retiempo"), (c) => retime(c, a, b, tool.factor));
        clearSelections();
        break;
      }
      case "closeCycle": {
        const tracks = new Set(curveTracks().map((t) => `${t.kind ?? "b"}|${t.bone}`));
        void editClip(t("Cerrar ciclo"), (c) => closeCycle(c, jointSelection().length > 0 || selectedControl() ? tracks : null, rot));
        break;
      }
      case "eulerFilter":
        void editClip(t("Filtro Euler"), (c) => eulerFilter(c, target(), rot));
        break;
      case "smooth":
        void editClip(t("Suavizar"), (c) => smoothKeys(c, target(), 0.6, rot));
        break;
      case "noise":
        if (needs()) void editClip(t("Ruido"), (c) => noiseKeys(c, refs, tool.amount, rot, Date.now() % 100000));
        break;
      case "reduce":
        void editClip(t("Reducir keys"), (c) => reduceSelectedKeys(c, target(), tool.tolerance, rot));
        clearSelections();
        break;
      case "marker": {
        const f = Math.round(frame());
        void editClip(t("Marcador"), (c) => withMarker(c, f, `M${(c.markers?.length ?? 0) + 1}`));
        break;
      }
      case "interpolation":
        handleKeyInterpolation(tool.value);
        break;
    }
  };

  const handleMarker = (change: { rename?: { frame: number; name: string }; move?: { from: number; to: number }; remove?: number }) => {
    if (change.rename) void editClip(t("Renombrar marcador"), (c) => withMarker(c, change.rename!.frame, change.rename!.name));
    if (change.remove !== undefined) void editClip(t("Borrar marcador"), (c) => withoutMarker(c, change.remove!));
    if (change.move) {
      const { from, to } = change.move;
      void editClip(t("Mover marcador"), (c) => {
        const m = c.markers?.find((x) => x.frame === from);
        return m ? withMarker(withoutMarker(c, from), to, m.name) : c;
      });
    }
  };

  /**
   * Filas de la hoja de claves: por grupo (resumen plegable) o como el árbol,
   * y con "solo elegidas" únicamente las articulaciones de la selección
   */
  const timelineDisplayRows = createMemo<TimelineRow[]>(() => {
    const s = rigSettings();
    const selected = new Set(jointSelection());
    let rows = timelineRows().filter((r) => !onlySelection() || r.control || r.ik || selected.has(r.joint));
    if (onlySelection()) {
      rows = rows.filter((r) => (r.control ? r.bone === selectedControl() : r.ik ? r.bone === selectedChain() : true));
    }
    if (s.groups.length === 0) return rows;
    const out: TimelineRow[] = [];
    const used = new Set<TimelineRow>();
    for (const g of s.groups) {
      const members = rows.filter((r) => !r.control && !r.ik && s.bones[r.bone]?.group === g.id);
      if (members.length === 0) continue;
      const collapsed = collapsedGroups().has(g.id);
      out.push({ joint: -1, bone: `grupo:${g.id}`, label: g.name, depth: 0, group: { id: g.id, color: g.color, collapsed, members: members.map((m) => m.bone) } });
      members.forEach((m) => used.add(m));
      if (!collapsed) out.push(...members.map((m) => ({ ...m, depth: 1 })));
    }
    out.push(...rows.filter((r) => !used.has(r)).map((r) => ({ ...r, depth: r.control || r.ik ? 0 : 1 })));
    return out;
  });

  // ─── Mezclador ────────────────────────────────────────────────────────────

  /** Cuadros que muestra la línea de tiempo con el mezclador */
  const mixerView = createMemo<[number, number]>(() => {
    const [lo, hi] = mixerRange(displayMixer(), clips());
    const start = Math.min(0, lo);
    return [start, Math.max(hi, start + 48)];
  });

  const changeMixer = (description: string, next: Mixer, commit: boolean) => {
    if (!commit) return void setMixerPreview(next);
    setMixerPreview(undefined);
    void history.execute(description, { kind: "mixer", data: { before: mixer(), after: next } });
  };

  const handleAddLayer = (clipId: string) => {
    const m = mixer();
    const clip = clips().find((c) => c.id === clipId);
    if (!clip) return;
    const [, hi] = mixerRange(m, clips());
    const layer: AnimationLayer = {
      id: newRigId("layer"),
      clipId,
      mode: "replace",
      weight: 1,
      start: m.layers.length === 0 ? 0 : hi + 1,
      repeat: 1,
      blendIn: 0,
      blendOut: 0,
    };
    changeMixer(t("Agregar capa"), { enabled: true, layers: [...m.layers, layer] }, true);
    setSelectedLayer(layer.id);
  };

  const handleBakeMixer = async () => {
    const baked = bakeMixer(mixer(), clips(), rigCtx(), t("Mezcla"), activeClip()?.fps ?? 24);
    const before = clips();
    await history.execute(t("Hornear la mezcla"), { kind: "clips", data: { before, after: [...before, baked], activeBefore: activeClipId(), activeAfter: baked.id } });
    setMixer({ ...mixer(), enabled: false });
    setTimelineMode("keys");
    setStatusMessage(t("La mezcla quedó horneada en la animación «Mezcla»"));
  };

  // ─── Papel cebolla y trayectorias ─────────────────────────────────────────

  /** Pose final en el cuadro `f`: de la mezcla o del clip */
  const poseAt = (f: number) => {
    const ctx = rigCtx();
    if (mixing()) {
      const { pose, top } = mixKeys(displayMixer(), clips(), f, ctx);
      return runPoseStack(clonePose(pose), ctx, top ? { clip: top.clip, frame: top.frame } : {});
    }
    return evaluatePose(clipPreview() ?? activeClip(), f, ctx);
  };

  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const o = onion();
    const clip = clipPreview() ?? activeClip();
    const f = Math.round(frame());
    if (!animating() || !o.enabled || !clip || playing()) return v.setOnionSkin([], false);
    const [start, end] = mixing() ? mixerView() : [clip.start, clip.end];
    const ghosts: { pose: Pose; color: string; opacity: number }[] = [];
    for (let k = 1; k <= o.before; k++) {
      const g = f - k * o.step;
      if (g >= start) ghosts.push({ pose: poseAt(g), color: "#ff6e6e", opacity: 0.6 * (1 - (k - 1) / (o.before + 1)) });
    }
    for (let k = 1; k <= o.after; k++) {
      const g = f + k * o.step;
      if (g <= end) ghosts.push({ pose: poseAt(g), color: "#69ff94", opacity: 0.6 * (1 - (k - 1) / (o.after + 1)) });
    }
    v.setOnionSkin(ghosts, o.mesh);
  });

  const PATH_COLORS = ["#ffb86c", "#8be9fd", "#ff79c6", "#50fa7b", "#bd93f9", "#f1fa8c"];

  /** Trayectorias de las articulaciones elegidas (y del control): una posición por cuadro */
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const clip = clipPreview() ?? activeClip();
    if (!animating() || !showPaths() || !clip) return v.setMotionPaths([]);
    const ctx = rigCtx();
    const joints = jointSelection().slice(0, 6);
    const control = selectedControl();
    const [start, end] = mixing() ? mixerView() : [Math.round(clip.start), Math.round(clip.end)];
    const frames: number[] = [];
    for (let f = start; f <= Math.min(end, start + 400); f++) frames.push(f);
    const poses = frames.map((f) => poseAt(f));
    const fks = poses.map((p) => new Fk(ctx.bones, p));
    const keysOf = (names: string[], kind?: "control") =>
      [...new Set(clip.tracks.filter((t) => t.kind === kind && names.includes(t.bone)).flatMap((t) => [...t.rotation, ...t.translation].map((k) => k.frame)))];
    const paths = joints.map((j, i) => {
      // Las keys de la articulación y de las que la mueven (hasta la ramificación)
      const chain = [j];
      for (let p = ctx.bones[j].parent; p !== null && ctx.children[p].length === 1; p = ctx.bones[p].parent) chain.push(p);
      const parent = ctx.bones[chain[chain.length - 1]].parent;
      if (parent !== null) chain.push(parent);
      return {
        id: `j:${j}`,
        points: fks.map((fk) => fk.position(j)),
        frames,
        keys: keysOf(chain.map((c) => ctx.bones[c].name)),
        color: PATH_COLORS[i % PATH_COLORS.length],
      };
    });
    const c = control ? ctx.settings.controls.find((x) => x.id === control) : undefined;
    if (c) {
      paths.push({
        id: `c:${c.id}`,
        points: fks.map((fk, i) => controlWorld(c, ctx, fk, poses[i]).position),
        frames,
        keys: keysOf([c.id], "control"),
        color: "#f8f8f2",
      });
    }
    v.setMotionPaths(paths);
  });

  /** Clic en la key de una trayectoria: a ese cuadro, y a arrastrarla (IK automático o el control) */
  const handlePathKey = (id: string, f: number) => {
    const v = viewer();
    if (!v) return;
    setPlaying(false);
    setFrame(f);
    if (id.startsWith("c:")) {
      setSelectedControl(id.slice(2));
      v.startPathDrag({ control: id.slice(2) });
    } else {
      v.startPathDrag({ joint: Number(id.slice(2)) });
    }
  };

  const handleClipRange = (range: { start?: number; end?: number; fps?: number }) => {
    const clip = activeClip();
    if (!clip) return;
    const start = Math.max(0, range.start ?? clip.start);
    const end = Math.max(start, range.end ?? clip.end);
    replaceClip({ ...clip, start, end, fps: range.fps ?? clip.fps });
    setFrame((f) => Math.min(end, Math.max(start, f)));
  };

  const stepFrame = (delta: number) => {
    const clip = activeClip();
    if (!clip) return;
    setPlaying(false);
    setFrame((f) => Math.min(clip.end, Math.max(clip.start, Math.round(f) + delta)));
  };

  // ─── Herramientas de pose (F1) ────────────────────────────────────────────

  createEffect(() => viewer()?.setTransformSpace(transformSpace()));

  /**
   * Arrastre de un deslizador (intermedia, empujar, mezcla de la biblioteca):
   * la pose de partida se toma al empezar y cada movimiento es una vista
   * previa; al soltar queda en keys. Cualquier otra edición lo corta.
   */
  let liveEdit: { kind: string; base: Pose } | null = null;
  createEffect(on([frame, activeClipId], () => (liveEdit = null), { defer: true }));

  const liveBase = (kind: string): Pose | null => {
    const v = viewer();
    if (!v) return null;
    if (!liveEdit || liveEdit.kind !== kind) liveEdit = { kind, base: v.getPose() };
    return liveEdit.base;
  };

  const livePreview = (pose: Pose, commit: boolean, status?: string) => {
    if (commit) {
      liveEdit = null;
      applyPoseEdit(pose, status);
    } else {
      viewer()?.applyPartialPose(pose);
      setPoseTick((t) => t + 1);
    }
  };

  /** Selección o, sin selección, todas las articulaciones animables */
  const jointsOrAll = () => (jointSelection().length > 0 ? jointSelection() : animatableJoints(rigCtx()));

  const handleSelectCommand = (command: SelectCommand, extend = false) => {
    const ctx = rigCtx();
    const s = ctx.settings;
    const selectable = (j: number) => !isBoneHidden(s, ctx.bones[j].name) && !boneProps(s, ctx.bones[j].name).locked;
    const current = jointSelection();
    const active = viewSettings().selectedBone;
    let next: number[] = [];
    let nextActive = active;
    switch (command) {
      case "all":
        next = ctx.bones.map((_, j) => j).filter(selectable);
        nextActive = active >= 0 ? active : (next[0] ?? -1);
        break;
      case "none":
        nextActive = -1;
        break;
      case "mirror":
        next = current.map((j) => ctx.mirror[j] ?? j);
        nextActive = active >= 0 ? (ctx.mirror[active] ?? active) : -1;
        break;
      case "parent":
        next = current.flatMap((j) => (ctx.bones[j].parent === null ? [j] : [ctx.bones[j].parent!]));
        nextActive = active >= 0 ? (ctx.bones[active].parent ?? active) : -1;
        break;
      case "children": {
        const all = (j: number): number[] => ctx.children[j].flatMap((c) => [c, ...all(c)]);
        next = current.flatMap((j) => (extend ? all(j) : ctx.children[j]));
        nextActive = active >= 0 ? (ctx.children[active][0] ?? active) : -1;
        break;
      }
      case "group": {
        const groups = new Set(current.map((j) => s.bones[ctx.bones[j].name]?.group).filter(Boolean));
        next = ctx.bones.flatMap((b, j) => (groups.has(s.bones[b.name]?.group) ? [j] : []));
        break;
      }
    }
    if (extend && command !== "none") next = [...current, ...next];
    next = [...new Set(next)].filter(selectable);
    if (nextActive >= 0 && !next.includes(nextActive)) nextActive = next[0] ?? -1;
    selectJoints(next, nextActive);
  };

  const handleResetPose = (what: "rotation" | "translation" | "all") => {
    const joints = jointsOrAll();
    const control = selectedControl();
    const controls = control ? [control] : jointSelection().length === 0 ? rigSettings().controls.map((c) => c.id) : [];
    const labels = { rotation: t("Giro en reposo"), translation: t("Posición de reposo"), all: t("Pose de reposo") };
    applyPoseEdit(resetPose(control ? [] : joints, what, controls), labels[what]);
  };

  const handleMirrorPose = (mode: "flip" | "leftToRight" | "rightToLeft") => {
    const v = viewer();
    if (!v) return;
    const selection = jointSelection();
    const pose = mirrorPose(v.getPose(), rigCtx(), mode, selection.length > 0 ? selection : undefined);
    if (pose.rotations.size === 0 && pose.controls.size === 0) {
      setStatusMessage(t("Nada que reflejar: el esqueleto no tiene pares izquierda/derecha"));
      return;
    }
    const labels = { flip: t("Pose volteada"), leftToRight: t("Izquierda copiada a la derecha"), rightToLeft: t("Derecha copiada a la izquierda") };
    applyPoseEdit(pose, labels[mode]);
  };

  const handleCopyPose = () => {
    const v = viewer();
    if (!v || !animating()) return;
    const entries = poseToNames(v.getPose(), rigCtx(), jointsOrAll());
    copyPose(entries);
    setCanPaste(true);
    setStatusMessage(t("Pose copiada ({n} huesos)", { n: Object.keys(entries).length }));
  };

  const handlePastePose = (mirrored: boolean) => {
    const entries = readPoseClipboard();
    if (!entries || !animating()) return;
    const ctx = rigCtx();
    const pose = namesToPose(mirrored ? mirrorEntries(entries, ctx) : entries, ctx);
    if (pose.rotations.size === 0) {
      setStatusMessage(t("La pose copiada no tiene huesos con estos nombres"));
      return;
    }
    applyPoseEdit(pose, mirrored ? t("Pose pegada del otro lado") : t("Pose pegada"));
  };

  const handleBreakdown = (amount: number, commit: boolean) => {
    const clip = activeClip();
    if (!clip) return;
    const pose = breakdownPose(clip, frame(), jointsOrAll(), rigCtx(), amount);
    if (pose.rotations.size === 0) {
      if (commit) setStatusMessage(t("Intermedia: hace falta una key antes y otra después de este cuadro"));
      return;
    }
    livePreview(pose, commit, t("Intermedia al {pct} %", { pct: Math.round(amount * 100) }));
  };

  const handlePushRelax = (factor: number, commit: boolean) => {
    const base = liveBase("push");
    if (!base) return;
    livePreview(pushRelax(base, jointsOrAll(), factor), commit, factor >= 1 ? t("Pose empujada") : t("Pose relajada"));
  };

  /** Pose de la biblioteca o de fábrica, lista para aplicar */
  const sourcePose = (source: PoseSource): Pose | null => {
    const ctx = rigCtx();
    if (source.kind === "stored") {
      const stored = poseLibrary().find((p) => p.id === source.id);
      return stored ? namesToPose(stored.bones, ctx) : null;
    }
    const b = body();
    if (!b) return null;
    const generated = generatePose(b, source.id);
    const pose = emptyPose();
    generated.rotations.forEach((q, j) => pose.rotations.set(j, q));
    if (generated.offset) pose.translations.set(b.root, generated.offset);
    return pose;
  };

  const handleApplyLibraryPose = (source: PoseSource, factor: number, commit: boolean) => {
    const target = sourcePose(source);
    const base = liveBase("library");
    if (!target || !base) return;
    livePreview(blendPose(base, target, factor), commit, t("Pose de la biblioteca aplicada"));
  };

  const handleSavePose = async (selectionOnly: boolean) => {
    const v = viewer();
    if (!v || !animating()) return;
    const joints = selectionOnly ? jointSelection() : animatableJoints(rigCtx());
    const pose: StoredPose = {
      id: newRigId("pose"),
      name: t("Pose {n}", { n: poseLibrary().length + 1 }),
      thumbnail: v.snapshot(96),
      bones: poseToNames(v.getPose(), rigCtx(), joints),
    };
    await history.execute(t("Guardar pose"), { kind: "poseLibrary", data: { before: poseLibrary(), after: [...poseLibrary(), pose] } });
    setStatusMessage(t("{name} guardada en la biblioteca", { name: pose.name }));
  };

  const changePoseLibrary = (description: string, after: StoredPose[]) =>
    void history.execute(description, { kind: "poseLibrary", data: { before: poseLibrary(), after } });

  /** Resumen de la articulación activa para la barra de estado */
  // ─── IK (F2) ──────────────────────────────────────────────────────────────

  createEffect(() => viewer()?.setAutoIk(autoIk()));
  createEffect(() => viewer()?.setDualQuaternion(!!rigSettings().dualQuaternion));

  const chainById = (id?: string) => (rigSettings().ikChains ?? []).find((c) => c.id === id);

  /** Mezcla, fijado y balanceo de la cadena elegida en el cuadro actual */
  const chainValues = createMemo(() => {
    const chain = chainById(selectedChain());
    const clip = activeClip();
    const ctx = rigCtx();
    const f = Math.round(frame());
    const keyed = (channel: ScalarChannel) =>
      !!clip?.tracks.find((t) => t.kind === "ik" && t.bone === chain?.id)?.[channel]?.length;
    return {
      blend: chain ? chainBlend(chain, clip, f, samplePose(clip, f, ctx.boneIndex, ctx.rotation), chain.joints.flatMap((n) => ctx.boneIndex.get(n) ?? [])) : 1,
      pinned: chain ? (sampleScalar(clip, chain.id, "pin", f) ?? 0) >= 0.5 : false,
      roll: chain ? (sampleScalar(clip, chain.id, "roll", f) ?? chain.roll ?? 0) : 0,
      keyed: { blend: keyed("blend"), pin: keyed("pin"), roll: keyed("roll") },
    };
  });

  const changeChain = (description: string, chain: IkChain) =>
    void changeRig(description, {
      ...rigSettings(),
      ikChains: (rigSettings().ikChains ?? []).map((c) => (c.id === chain.id ? chain : c)),
    });

  // ─── Restricciones (F3) ───────────────────────────────────────────────────

  const constraintById = (id?: string) => (rigSettings().constraints ?? []).find((c) => c.id === id);

  /** Influencia y valor del driver de la restricción elegida en el cuadro actual */
  const constraintValues = createMemo(() => {
    const c = constraintById(selectedConstraint());
    const clip = activeClip();
    const f = Math.round(frame());
    const track = c && clip?.tracks.find((t) => t.kind === "ik" && t.bone === c.id);
    return {
      influence: c ? constraintInfluence(c, clip, f) : 1,
      value: c ? driverValue(c, clip, f) : 0,
      keyed: { influence: !!track?.blend?.length, value: !!track?.roll?.length },
    };
  });

  const setConstraints = (description: string, constraints: RigConstraint[]) =>
    changeRig(description, { ...rigSettings(), constraints: constraints.length > 0 ? constraints : undefined });

  const changeConstraint = (description: string, constraint: RigConstraint) =>
    void setConstraints(description, (rigSettings().constraints ?? []).map((c) => (c.id === constraint.id ? constraint : c)));

  /** Restricción nueva en la articulación activa; la otra elegida es el objetivo (o la cadena) */
  const handleNewConstraint = async (type: ConstraintType) => {
    const bones = rigBones();
    const active = viewSettings().selectedBone;
    if (!bones[active]) return;
    const others = jointSelection().filter((j) => j !== active).map((j) => bones[j].name);
    const label = CONSTRAINT_TYPES.find((t) => t.value === type)!.label;
    const control = selectedControl();
    const constraint: RigConstraint = {
      id: newRigId(CONSTRAINT_PREFIX.slice(0, -1)),
      name: `${label}: ${bones[active].name}`,
      type,
      owner: bones[active].name,
      ...(type === "driver" || type === "distribute"
        ? { joints: others }
        : { target: control ? `control:${control}` : others[0] }),
      ...(type === "driver" ? { axis: 0 as const, angle: 90, value: 0 } : {}),
    };
    await setConstraints(t("Restricción: {label}", { label }), [...(rigSettings().constraints ?? []), constraint]);
    setSelectedConstraint(constraint.id);
    if (type !== "driver" && type !== "distribute" && !constraint.target) {
      setStatusMessage(t("Elige el objetivo en el panel (o crea la restricción con el objetivo elegido con Mayús)"));
    }
  };

  const handleDeleteConstraint = async (id: string) => {
    await setConstraints(t("Borrar restricción"), (rigSettings().constraints ?? []).filter((c) => c.id !== id));
    // Sus keys de influencia ya no sirven
    const before = clips();
    const after = tidyClips(before, rigSettings());
    if (after.some((c, i) => c !== before[i])) {
      await history.execute(t("Ordenar pistas del rig"), { kind: "clips", data: { before, after, activeBefore: activeClipId(), activeAfter: activeClipId() } });
    }
    setSelectedConstraint(undefined);
  };

  const handleMoveConstraint = (id: string, direction: -1 | 1) => {
    const list = [...(rigSettings().constraints ?? [])];
    const i = list.findIndex((c) => c.id === id);
    const k = i + direction;
    if (i < 0 || k < 0 || k >= list.length) return;
    [list[i], list[k]] = [list[k], list[i]];
    void setConstraints(t("Orden de las restricciones"), list);
  };

  /** Influencia o valor del driver: provisorio al arrastrar, key (o valor fijo) al soltar */
  const handleConstraintScalar = (channel: "blend" | "roll", value: number, commit: boolean) => {
    const c = constraintById(selectedConstraint());
    const v = viewer();
    if (!c || !v) return;
    const f = Math.round(frame());
    const clip = activeClip();
    const keyed = channel === "blend" ? constraintValues().keyed.influence : constraintValues().keyed.value;
    const asKey = autoKey() || keyed;
    const field = channel === "blend" ? "influence" : "value";
    if (!commit) {
      const ctx = asKey
        ? rigCtx()
        : createRigContext(rigBones(), {
            ...rigSettings(),
            constraints: (rigSettings().constraints ?? []).map((x) => (x.id === c.id ? { ...x, [field]: value } : x)),
          });
      const preview = asKey && clip ? insertScalarKey(clip, c.id, channel, f, value, keyInterpolation()) : clip;
      v.setPose(evaluatePose(preview, frame(), ctx));
      setPoseTick((t) => t + 1);
      return;
    }
    const label = channel === "blend" ? t("Influencia de la restricción") : t("Valor del driver");
    if (asKey) {
      if (!activeClip()) handleNewClip();
      void editClip(label, (x) => insertScalarKey(x, c.id, channel, f, value, keyInterpolation()));
    } else {
      changeConstraint(label, { ...c, [field]: value });
    }
  };

  /**
   * Cambio de mezcla, fijado o balanceo. Mientras se arrastra se ve con una
   * key provisoria; al soltar queda como key (con auto-key, si ya tiene
   * keys, o siempre en el fijado) o como valor fijo de la cadena.
   */
  const handleIkScalar = (channel: ScalarChannel, value: number, commit: boolean) => {
    const chain = chainById(selectedChain());
    const v = viewer();
    if (!chain || !v) return;
    const f = Math.round(frame());
    const clip = activeClip();
    // La mezcla va siempre como key de esta animación: un valor fijo de la
    // cadena valdría para todas y pisaría las que siguen sus keys FK
    const asKey = channel === "pin" || channel === "blend" || autoKey() || chainValues().keyed[channel];
    if (!commit) {
      const ctx = asKey
        ? rigCtx()
        : createRigContext(rigBones(), {
            ...rigSettings(),
            ikChains: (rigSettings().ikChains ?? []).map((c) => (c.id === chain.id ? { ...c, [channel]: value } : c)),
          });
      const preview = asKey && clip ? insertScalarKey(clip, chain.id, channel, f, value, keyInterpolation()) : clip;
      v.setPose(evaluatePose(preview, frame(), ctx));
      setPoseTick((t) => t + 1);
      return;
    }
    const labels = { blend: t("Mezcla IK/FK"), pin: value >= 0.5 ? t("Fijar") : t("Soltar"), roll: t("Balanceo del pie") };
    if (asKey) {
      if (!activeClip()) handleNewClip();
      void editClip(labels[channel], (c) => insertScalarKey(c, chain.id, channel, f, value, keyInterpolation()));
    } else {
      changeChain(labels[channel], { ...chain, [channel]: value });
    }
  };

  /**
   * Rig automático. No hace falta tocar las animaciones que ya existen: una
   * cadena sin key de mezcla sigue las keys FK de sus articulaciones mientras
   * la animación no mueva sus controles (ver `chainBlend`)
   */
  const handleAutoRig = async () => {
    const next = autoRig(rigCtx());
    const chains = (next.ikChains ?? []).filter((c) => c.auto);
    if (chains.length === 0) {
      setStatusMessage(t("No se reconoció el cuerpo: crea las cadenas a mano con la selección"));
      return;
    }
    await changeRig(t("Rig automático"), next);
    // Rehacer el rig puede dejar pistas de cadenas o controles que ya no existen
    const before = clips();
    const after = tidyClips(before, next);
    if (after.some((c, i) => c !== before[i])) {
      await history.execute(t("Ordenar pistas del rig"), { kind: "clips", data: { before, after, activeBefore: activeClipId(), activeAfter: activeClipId() } });
    }
    setSelectedChain(chains[0].id);
    setStatusMessage(
      t("Rig automático: {n} cadenas de IK. Lo animado con keys FK sigue igual; mueve un control o sube la mezcla para pasarlo a IK", { n: chains.length })
    );
  };

  /** Cadena nueva: la selección si es una cadena, o de la activa hacia arriba */
  const handleNewChain = async (solver: IkSolver) => {
    const ctx = rigCtx();
    const s = rigSettings();
    const active = viewSettings().selectedBone;
    const depth = (j: number) => {
      let d = 0;
      for (let p = ctx.bones[j].parent; p !== null; p = ctx.bones[p].parent) d++;
      return d;
    };
    let joints = [...jointSelection()].sort((a, b) => depth(a) - depth(b));
    const isPath = joints.every((j, i) => i === 0 || ctx.bones[j].parent === joints[i - 1]);
    if (!isPath || joints.length < 2) {
      const want = solver === "twoBone" ? 3 : solver === "root" ? 1 : solver === "lookAt" ? 2 : 4;
      joints = [];
      for (let j: number | null = active; j !== null && joints.length < want; j = ctx.bones[j].parent) joints.unshift(j);
    }
    if (solver === "root") joints = [ctx.body?.root ?? ctx.bones.findIndex((b) => b.parent === null)];
    if (solver === "twoBone" && joints.length < 3) {
      setStatusMessage(t("Dos huesos: elige el tobillo o la muñeca (con dos articulaciones arriba)"));
      return;
    }
    const names = joints.map((j) => ctx.bones[j].name);
    const effector = joints[joints.length - 1];
    const size = (ctx.body?.size ?? 1) * 0.03;
    const at = (j: number) => [...ctx.bones[j].position] as Vec3;
    const newControl = (name: string, position: Vec3, shape: RigControl["shape"], parent: string | null = null): RigControl => ({
      id: newRigId("ctl"),
      name,
      parent,
      shape,
      position,
      size,
    });
    const controls: RigControl[] = [];
    const chain: IkChain = { id: newRigId("ik"), name: `${names[names.length - 1]} ${solver === "twoBone" ? "IK" : solver}`, solver, joints: names };
    if (solver === "spline") {
      const count = Math.min(4, joints.length - 1);
      const parent = ctx.bones[joints[0]].parent;
      for (let i = 1; i <= count; i++) {
        const j = joints[Math.round((i * (joints.length - 1)) / count)];
        controls.push(newControl(`${ctx.bones[j].name}_curva`, at(j), "sphere", parent === null ? null : ctx.bones[parent].name));
      }
      chain.curve = controls.map((c) => c.id);
    } else if (solver === "lookAt") {
      const p = ctx.bones[effector].position;
      const f = bodyAxes(ctx.body).forward;
      const d = (ctx.body?.size ?? 1) * 0.5;
      controls.push(newControl("mirar", [p[0] + f[0] * d, p[1] + f[1] * d, p[2] + f[2] * d], "circle"));
      chain.target = controls[0].id;
    } else {
      controls.push(newControl(`${names[names.length - 1]}_ik`, at(effector), solver === "root" ? "circle" : "cube"));
      chain.target = controls[0].id;
      if (solver === "twoBone") {
        const [a, b] = joints;
        const f = bodyAxes(ctx.body).forward;
        const mid = ctx.bones[b].position;
        const len = vec.length(vec.sub(ctx.bones[b].position, ctx.bones[a].position));
        controls.push(newControl(`${names[1]}_pole`, [mid[0] + f[0] * len, mid[1] + f[1] * len, mid[2] + f[2] * len], "sphere"));
        chain.pole = controls[1].id;
      }
    }
    await changeRig(t("Cadena de IK"), { ...s, controls: [...s.controls, ...controls], ikChains: [...(s.ikChains ?? []), chain] });
    setSelectedChain(chain.id);
  };

  /**
   * Cambiar de modo sin salto. A FK: keys de las articulaciones de la cadena
   * con la pose que se ve y mezcla 0. A IK: los controles van adonde la pose
   * FK deja el efector (y el pole, la curva o la mirada) y mezcla 1.
   */
  const handleMatch = async (to: "fk" | "ik") => {
    const chain = chainById(selectedChain());
    const v = viewer();
    if (!chain || !v || !animating()) return;
    if (!activeClip()) handleNewClip();
    const ctx = rigCtx();
    const f = Math.round(frame());
    const joints = chain.joints.flatMap((n) => ctx.boneIndex.get(n) ?? []);
    if (to === "fk") {
      const entries = joints.flatMap((j) => {
        const p = v.getJointPose(j);
        return p ? [{ bone: ctx.bones[j].name, rotation: p.rotation, translation: Math.hypot(...p.translation) > 1e-9 ? p.translation : undefined }] : [];
      });
      await editClip(t("IK → FK"), (c) => insertScalarKey(insertKeys(c, f, entries, keyInterpolation()), chain.id, "blend", f, 0, keyInterpolation()));
      setStatusMessage(t("{name}: en FK", { name: chain.name }));
      return;
    }
    // La pose que se ve (en FK para esta cadena, con el resto de la pila)
    const fkPose = v.getPose();
    const fk = new Fk(ctx.bones, fkPose);
    const controls = new Map(ctx.settings.controls.map((c) => [c.id, c]));
    const entries: { bone: string; kind: "control"; rotation: Quat; translation: Vec3 }[] = [];
    /** Pose del control para que quede en `position` (y con giro `rotation`) en el mundo */
    const place = (id: string | undefined, position: Vec3, rotation?: Quat) => {
      const control = id ? controls.get(id) : undefined;
      if (!control) return;
      const current = controlWorld(control, ctx, fk, fkPose);
      const inverse = current.follow.clone().invert();
      const local = new THREE.Vector3(...position).applyMatrix4(inverse);
      const followRot = new THREE.Quaternion().setFromRotationMatrix(current.follow);
      const r = rotation ? followRot.clone().invert().multiply(new THREE.Quaternion(...rotation)) : new THREE.Quaternion();
      entries.push({
        bone: control.id,
        kind: "control",
        rotation: [r.x, r.y, r.z, r.w],
        translation: [local.x - control.position[0], local.y - control.position[1], local.z - control.position[2]],
      });
    };
    const effector = joints[joints.length - 1];
    if (chain.solver === "twoBone" && joints.length >= 3) {
      const [a, b, c] = joints;
      const q = fk.world(c);
      place(chain.target, fk.position(c), chain.footRoll || chain.alignEffector ? [q.x, q.y, q.z, q.w] : undefined);
      const A = fk.joint[a], B = fk.joint[b], C = fk.joint[c];
      const axis = C.clone().sub(A).normalize();
      const out = B.clone().sub(A.clone().add(C).multiplyScalar(0.5));
      out.sub(axis.clone().multiplyScalar(out.dot(axis)));
      if (out.lengthSq() > 1e-12) place(chain.pole, [B.x + out.normalize().x * A.distanceTo(B), B.y + out.y * A.distanceTo(B), B.z + out.z * A.distanceTo(B)]);
    } else if (chain.solver === "spline") {
      for (const id of chain.curve ?? []) {
        const control = controls.get(id);
        if (!control) continue;
        // El control va a la articulación que tenía más cerca en reposo
        const nearest = joints.reduce((best, j) =>
          vec.length(vec.sub(ctx.bones[j].position, control.position)) < vec.length(vec.sub(ctx.bones[best].position, control.position)) ? j : best
        );
        place(id, fk.position(nearest));
      }
    } else if (chain.solver === "lookAt") {
      const q = fk.world(effector);
      const facing = new THREE.Vector3(...bodyAxes(ctx.body).forward).applyQuaternion(q);
      const d = (ctx.body?.size ?? 1) * 0.5;
      const p = fk.joint[effector];
      place(chain.target, [p.x + facing.x * d, p.y + facing.y * d, p.z + facing.z * d]);
    } else {
      const q = fk.world(effector);
      place(chain.target, fk.position(effector), [q.x, q.y, q.z, q.w]);
    }
    await editClip("FK → IK", (c) => {
      let next = insertScalarKey(insertKeys(c, f, entries, keyInterpolation()), chain.id, "blend", f, 1, keyInterpolation());
      // El control ya lleva el giro del pie: sin balanceo, el tobillo queda donde está
      if (chain.footRoll) next = insertScalarKey(next, chain.id, "roll", f, 0, keyInterpolation());
      return next;
    });
    setStatusMessage(t("{name}: en IK", { name: chain.name }));
  };

  // ─── Panel de articulación (F4) ───────────────────────────────────────────

  const activeJoint = () => viewSettings().selectedBone;
  const activeName = () => rigBones()[activeJoint()]?.name;
  const limitsOf = (j: number) => (rigBones()[j] ? boneProps(rigSettings(), rigBones()[j].name).limits : undefined);
  /** Límite que se está arrastrando (se dibuja antes de guardarlo) */
  const [limitsPreview, setLimitsPreview] = createSignal<JointLimits | undefined>();

  /** Contexto sin límites: la trayectoria y las violaciones se miden antes de recortar */
  const unlimitedCtx = createMemo(() => ({ ...rigCtx(), settings: { ...rigCtx().settings, limitsOff: true } }));

  /** Giro de una articulación en sus ejes: swing, twist y ángulo de bisagra */
  const jointParts = (j: number, q: Quat) => {
    const r = toJointSpace(q, rigCtx().frames[j]);
    return { ...decompose(r), hinge: hingeAngle(r) };
  };

  const activeCurrent = createMemo(() => {
    poseTick();
    const v = viewer();
    const j = activeJoint();
    if (!v || j < 0 || !animating()) return undefined;
    const p = v.getJointPose(j);
    return p ? jointParts(j, p.rotation) : undefined;
  });

  /** La animación de la articulación activa, cuadro a cuadro (antes de los límites) */
  const trajectory = createChunked<
    { clip: AnimationClip; j: number; ctx: ReturnType<typeof unlimitedCtx>; limits: ReturnType<typeof limitsOf> },
    TrajectorySample[],
    TrajectorySample[]
  >({
    source: () => {
      const clip = activeClip();
      const j = activeJoint();
      if (!clip || j < 0 || !animating() || !rigBones()[j]) return undefined;
      return { clip, j, ctx: unlimitedCtx(), limits: limitsOf(j) };
    },
    frames: ({ clip }) => [Math.round(clip.start), Math.min(Math.round(clip.end), Math.round(clip.start) + 600)],
    start: () => [],
    step: ({ clip, j, ctx, limits }, out, f) => {
      const q = evaluatePose(clip, f, ctx).rotations.get(j) ?? ([0, 0, 0, 1] as Quat);
      const parts = jointParts(j, q);
      out.push({ frame: f, ...parts, excess: limits ? limitExcess(q, ctx.frames[j], limits) : 0 });
    },
    finish: (out) => out,
    empty: [],
    delay: 0,
  });

  const activeKeyFrames = createMemo(() => {
    const name = activeName();
    const track = activeClip()?.tracks.find((t) => !t.kind && t.bone === name);
    return track ? [...new Set(track.rotation.map((k) => k.frame))] : [];
  });

  /** Cuadros fuera del límite de cada hueso (marcas rojas en la línea de tiempo) */
  const violations = createChunked<
    { clip: AnimationClip; ctx: ReturnType<typeof unlimitedCtx>; limited: { j: number; l: JointLimits; name: string }[] },
    Map<string, number[]>,
    Map<string, number[]>
  >({
    source: () => {
      const clip = activeClip();
      if (!clip || !animating()) return undefined;
      const limited = rigBones().flatMap((b, j) => {
        const l = boneProps(rigSettings(), b.name).limits;
        return l ? [{ j, l, name: b.name }] : [];
      });
      return limited.length === 0 ? undefined : { clip, ctx: unlimitedCtx(), limited };
    },
    frames: ({ clip }) => [Math.round(clip.start), Math.min(Math.round(clip.end), Math.round(clip.start) + 600)],
    start: () => new Map(),
    step: ({ clip, ctx, limited }, out, f) => {
      const pose = evaluatePose(clip, f, ctx);
      for (const { j, l, name } of limited) {
        const q = pose.rotations.get(j);
        if (q && limitExcess(q, ctx.frames[j], l) > 0.5) {
          if (!out.has(name)) out.set(name, []);
          out.get(name)!.push(f);
        }
      }
    },
    finish: (out) => out,
    empty: new Map(),
  });

  /** Articulación activa en la barra de estado: nombre, giro, bloqueos y límite */
  const poseInfo = createMemo(() => {
    const pose = activeJointPose();
    const j = viewSettings().selectedBone;
    const name = rigBones()[j]?.name;
    if (!pose || !name) return undefined;
    const p = boneProps(rigSettings(), name);
    const locked = ["X", "Y", "Z"].filter((_, i) => p.lockRotation[i]);
    const moved = Math.hypot(...pose.translation) > 1e-9;
    const [x, y, z] = pose.rotation.map((a) => a.toFixed(1));
    // El visor muestra la pose ya recortada: se mide la animación antes de los límites
    let excess = 0;
    const clip = activeClip();
    if (p.limits && clip) {
      const ctx = unlimitedCtx();
      const q = evaluatePose(clip, frame(), ctx).rotations.get(j);
      if (q) excess = limitExcess(q, ctx.frames[j], p.limits);
    }
    return [
      name,
      `X ${x}° Y ${y}° Z ${z}°`,
      locked.length > 0 ? t("bloqueado {axes}", { axes: locked.join("") }) : "",
      moved ? t("desplazado") : "",
      excess > 0.5 ? t("fuera del límite {deg}° (se recorta)", { deg: excess.toFixed(0) }) : "",
      jointSelection().length > 1 ? t("{n} elegidas", { n: jointSelection().length }) : "",
    ]
      .filter(Boolean)
      .join(" · ");
  });

  /** Guardar los límites de la articulación activa */
  const setActiveLimits = (description: string, limits: JointLimits | undefined) => {
    const name = activeName();
    setLimitsPreview(undefined);
    if (name) void changeRig(description, withBoneProps(rigSettings(), [name], { limits }));
  };

  const handleLimitKind = (kind: "none" | "hinge" | "ball") => {
    const j = activeJoint();
    if (j < 0) return;
    if (kind === "none") return setActiveLimits(t("Sin límite"), undefined);
    const anatomical = anatomicalLimits(rigCtx()).get(j);
    setActiveLimits(kind === "hinge" ? t("Bisagra") : t("Rótula"), anatomical?.kind === kind ? anatomical : defaultLimits(kind));
  };

  /** Cambiar la key de `frame` de la activa por swing, twist o ángulo de bisagra */
  const handleLimitKeyEdit = (keyFrame: number, change: { swing?: DiskPoint; twist?: number; hinge?: number }, commit: boolean) => {
    const clip = activeClip();
    const j = activeJoint();
    const name = activeName();
    if (!clip || !name) return;
    const ctx = rigCtx();
    const q0 = samplePose(clip, keyFrame, ctx.boneIndex, ctx.rotation).rotations.get(j) ?? ([0, 0, 0, 1] as Quat);
    const parts = jointParts(j, q0);
    const r =
      change.hinge !== undefined ? hingeRotation(change.hinge) : compose(change.swing ?? parts.swing, change.twist ?? parts.twist);
    const q = fromJointSpace(r, ctx.frames[j]);
    const interpolation = clip.tracks.find((t) => t.bone === name)?.rotation.find((k) => k.frame === keyFrame)?.interpolation;
    const next = insertKeys(clip, keyFrame, [{ bone: name, rotation: q }], interpolation ?? keyInterpolation());
    if (commit) void editClip(t("Editar key"), () => next);
    else {
      viewer()?.setPose(evaluatePose(next, frame(), ctx));
      setPoseTick((t) => t + 1);
    }
  };

  /** Recorre todo el rango de la activa en el visor y vuelve a la pose que había */
  /** Barrido de "probar rango" en curso y la pose a la que vuelve */
  let probe: { handle: number; saved: Pose; frame: number; clip?: string } | undefined;
  const stopProbe = (restore: boolean) => {
    if (!probe) return;
    cancelAnimationFrame(probe.handle);
    if (restore) viewer()?.setPose(probe.saved);
    probe = undefined;
    setPoseTick((t) => t + 1);
  };
  const handleProbe = () => {
    const v = viewer();
    const j = activeJoint();
    const limits = limitsOf(j);
    if (!v || !limits || !animating()) return;
    // Otro clic mientras barre: vuelve a la pose de antes y empieza de nuevo
    stopProbe(true);
    const frameAxes = rigCtx().frames[j];
    const path = rangePath(limits);
    const current = { handle: 0, saved: v.getPose(), frame: frame(), clip: activeClipId() };
    probe = current;
    let i = 0;
    const step = () => {
      if (probe !== current) return;
      // Cambió el cuadro, la animación o se salió de Animar: la pose de antes ya no vale
      if (!animating() || frame() !== current.frame || activeClipId() !== current.clip) {
        probe = undefined;
        return;
      }
      if (i >= path.length) {
        stopProbe(true);
        return;
      }
      const pose = emptyPose();
      pose.rotations.set(j, fromJointSpace(path[i++], frameAxes));
      v.applyPartialPose(pose);
      current.handle = requestAnimationFrame(step);
    };
    current.handle = requestAnimationFrame(step);
  };
  onCleanup(() => stopProbe(false));

  /** Límites automáticos para la selección (o todo el esqueleto) */
  /** Hay un horneado/cálculo de animación en el worker: no se lanza otro igual */
  let animHeavyBusy = false;
  const handleAutoLimits = async (mode: LimitsAuto) => {
    if (animHeavyBusy) return;
    const ctx = rigCtx();
    const joints = (jointSelection().length > 0 ? jointSelection() : ctx.bones.map((_, j) => j)).filter((j) => ctx.children[j].length > 0);
    const anatomical = anatomicalLimits(ctx);
    let next = rigSettings();
    const set = (j: number, limits: JointLimits | undefined) => (next = withBoneProps(next, [ctx.bones[j].name], { limits }));
    const kindOf = (j: number) => limitsOf(j)?.kind ?? anatomical.get(j)?.kind ?? "ball";
    let count = 0;
    if (mode === "clear") joints.forEach((j) => set(j, undefined));
    if (mode === "anatomical") {
      for (const j of joints) {
        const l = anatomical.get(j);
        if (l) {
          set(j, l);
          count++;
        }
      }
    }
    if (mode === "observed") {
      // Instantánea al empezar: durante la espera el usuario puede seguir editando
      const bonesAtStart = rigBones();
      animHeavyBusy = true;
      let found: Awaited<ReturnType<typeof observedLimitsAsync>>;
      try {
        found = await busy(t("Calculando límites desde las animaciones..."), () =>
          observedLimitsAsync(clips(), bonesAtStart, rigSettings(), joints, new Map(joints.map((j) => [j, kindOf(j)])))
        );
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        return;
      } finally {
        animHeavyBusy = false;
      }
      // Si el esqueleto cambió mientras tanto, el resultado ya no corresponde
      if (rigBones() !== bonesAtStart) return;
      next = rigSettings();
      found.forEach((l, j) => (set(j, l), count++));
      if (found.size === 0) return setStatusMessage(t("No hay animaciones con keys de donde sacar los límites"));
    }
    if (mode === "mesh") {
      const mesh = meshData();
      const weights = weightsData();
      if (!mesh || !weights || weights.numVertices * 3 !== mesh.positions.length) return;
      const skin = { positions: mesh.positions, weights: weights.weights, maxInfluences: weights.maxInfluences };
      for (const j of joints) {
        const found = meshLimits(ctx, skin, j, kindOf(j));
        if (!found) continue;
        const current = limitsOf(j) ?? anatomical.get(j);
        // La malla dice hasta dónde; el sentido de la bisagra y el twist se conservan
        if (found.kind === "hinge" && current?.kind === "hinge") {
          found.min = Math.max(found.min!, current.min ?? -180);
          found.max = Math.min(found.max!, current.max ?? 180);
          if (found.min > found.max) found.min = found.max = 0;
        }
        if (found.kind === "ball" && current?.kind === "ball" && current.twist) found.twist = current.twist;
        set(j, found);
        count++;
      }
    }
    const labels = { anatomical: t("Límites anatómicos"), mesh: t("Límites por la malla"), observed: t("Límites por la animación"), clear: t("Quitar límites") };
    void changeRig(labels[mode], next);
    if (mode !== "clear") setStatusMessage(t("{what}: {n} articulaciones", { what: labels[mode], n: count }));
  };

  /** La selección ordenada de la raíz hacia la punta, si forma una cadena */
  const selectionPath = createMemo(() => {
    const ctx = rigCtx();
    const depth = (j: number) => {
      let d = 0;
      for (let p = ctx.bones[j]?.parent ?? null; p !== null; p = ctx.bones[p].parent) d++;
      return d;
    };
    const joints = [...jointSelection()].sort((a, b) => depth(a) - depth(b));
    const path = joints.length >= 2 && joints.every((j, i) => i === 0 || ctx.bones[j].parent === joints[i - 1]);
    return path ? joints : null;
  });

  /** Plano de doblez de la cadena: normal de la primera bisagra, o el plano que forman sus puntos */
  const chainPlane = (joints: number[]) => {
    const ctx = rigCtx();
    const pos = joints.map((j) => ctx.bones[j].position);
    const hinge = joints.slice(0, -1).find((j) => limitsOf(j)?.kind === "hinge");
    let n: Vec3 = hinge !== undefined ? ctx.frames[hinge].x : vec.cross(vec.sub(pos[1], pos[0]), vec.sub(pos[pos.length - 1], pos[0]));
    if (vec.length(n) < 1e-6) n = bodyAxes(ctx.body).right;
    n = vec.unit(n, [1, 0, 0]);
    // Arriba en el dibujo = arriba en el mundo (si el plano no es horizontal)
    const up = bodyAxes(ctx.body).up;
    const e2 = vec.sub(up, vec.scale(n, vec.dot(up, n)));
    if (vec.length(e2) > 0.3) {
      const v = vec.unit(e2, [0, 1, 0]);
      return { n, e1: vec.cross(v, n), e2: v };
    }
    let e1 = vec.sub(pos[pos.length - 1], pos[0]);
    e1 = vec.unit(vec.sub(e1, vec.scale(n, vec.dot(e1, n))), [0, -1, 0]);
    return { n, e1, e2: vec.cross(n, e1) };
  };

  const chainView = createMemo<ChainView | undefined>(() => {
    poseTick();
    const joints = selectionPath();
    const v = viewer();
    if (!joints || !v || !animating()) return undefined;
    const ctx = rigCtx();
    const { n, e1, e2 } = chainPlane(joints);
    // Posada: el plano gira con el marco de la base de la cadena
    const fk = new Fk(ctx.bones, v.getPose());
    const base = fk.frame(joints[0]);
    const turn = (d: Vec3) => {
      const r = new THREE.Vector3(...d).applyQuaternion(base);
      return [r.x, r.y, r.z] as Vec3;
    };
    const [pe1, pe2] = [turn(e1), turn(e2)];
    const origin = ctx.bones[joints[0]].position;
    const posedOrigin = fk.position(joints[0]);
    const project = (p: Vec3, o: Vec3, a: Vec3, b: Vec3): [number, number] => [vec.dot(vec.sub(p, o), a), vec.dot(vec.sub(p, o), b)];
    const posed = joints.map((j) => project(fk.position(j), posedOrigin, pe1, pe2));
    const rest = joints.map((j) => project(ctx.bones[j].position, origin, e1, e2));
    // Rango de cada articulación en el plano (bisagras alineadas, o el swing a lo largo del plano)
    const ranges = joints.slice(0, -1).map((j) => {
      const l = limitsOf(j);
      const f = ctx.frames[j];
      if (l?.kind === "hinge" && Math.abs(vec.dot(f.x, n)) > 0.8) {
        const s = Math.sign(vec.dot(f.x, n));
        const a = (l.min ?? -180) * s;
        const b = (l.max ?? 180) * s;
        return { lo: Math.min(a, b), hi: Math.max(a, b), hinge: true, s };
      }
      if (l?.kind === "ball" && l.swing) {
        const w = vec.cross(n, f.y);
        const u = vec.unit([vec.dot(w, f.x), vec.dot(w, f.z), 0], [1, 0, 0]);
        return { lo: -boundaryRadius(l.swing, -u[0], -u[1]), hi: boundaryRadius(l.swing, u[0], u[1]), hinge: false, s: 1 };
      }
      return { lo: -120, hi: 120, hinge: false, s: 1 };
    });
    const arcs = joints.slice(0, -1).flatMap((j, k) => {
      const r = ranges[k];
      if (!r.hinge) return [];
      const d = [posed[k + 1][0] - posed[k][0], posed[k + 1][1] - posed[k][1]];
      const child = (Math.atan2(d[1], d[0]) * 180) / Math.PI;
      const q = v.getJointPose(j)?.rotation ?? ([0, 0, 0, 1] as Quat);
      const current = jointParts(j, q).hinge * r.s;
      return [{ index: k, from: child - current + r.lo, to: child - current + r.hi }];
    });
    // Alcance: configuraciones al azar dentro de los rangos, sobre la cadena en reposo
    const segments = rest.slice(1).map((p, k) => [p[0] - rest[k][0], p[1] - rest[k][1]]);
    const reach: [number, number][] = [];
    let seed = 1;
    const random = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
    for (let s = 0; s < 500; s++) {
      let angle = 0;
      let x = 0;
      let y = 0;
      segments.forEach((seg, k) => {
        angle += ((ranges[k].lo + (ranges[k].hi - ranges[k].lo) * random()) * Math.PI) / 180;
        const [c, sn] = [Math.cos(angle), Math.sin(angle)];
        x += seg[0] * c - seg[1] * sn;
        y += seg[0] * sn + seg[1] * c;
      });
      reach.push([x, y]);
    }
    return { names: joints.map((j) => ctx.bones[j].name), posed, rest, arcs, reach };
  });

  /** Arrastre en la vista de cadena: gira la articulación `index` alrededor de la normal del plano */
  const handleChainDrag = (index: number, delta: number, commit: boolean) => {
    const joints = selectionPath();
    const base = liveBase("chain");
    if (!joints || !base) return;
    const ctx = rigCtx();
    const { n } = chainPlane(joints);
    const fk = new Fk(ctx.bones, clonePose(base));
    const q = fk.frame(joints[0]);
    const axis = new THREE.Vector3(...n).applyQuaternion(q);
    const j = joints[index];
    fk.rotate(j, axisAngle([axis.x, axis.y, axis.z], (delta * Math.PI) / 180), constrainer(ctx));
    const pose = emptyPose();
    pose.rotations.set(j, fk.pose.rotations.get(j)!);
    livePreview(pose, commit);
  };

  const disks = createMemo(() => {
    poseTick();
    const v = viewer();
    return jointSelection()
      .filter((j) => rigCtx().children[j]?.length > 0)
      .map((j) => {
        const q = v?.getJointPose(j)?.rotation ?? ([0, 0, 0, 1] as Quat);
        const parts = jointParts(j, q);
        return { name: rigBones()[j].name, limits: limitsOf(j), swing: parts.swing, hinge: parts.hinge };
      });
  });

  const handleLimitsBatch = (op: "copyActive" | "mirror" | "scale", factor = 1) => {
    const ctx = rigCtx();
    const active = limitsOf(activeJoint());
    const joints = jointSelection().length > 0 ? jointSelection() : activeJoint() >= 0 ? [activeJoint()] : [];
    let next = rigSettings();
    for (const j of joints) {
      const l = limitsOf(j);
      if (op === "copyActive" && active && j !== activeJoint()) next = withBoneProps(next, [ctx.bones[j].name], { limits: active });
      if (op === "scale" && l) next = withBoneProps(next, [ctx.bones[j].name], { limits: scaleLimits(l, factor) });
      const pair = ctx.mirror[j];
      if (op === "mirror" && l && pair !== null) next = withBoneProps(next, [ctx.bones[pair].name], { limits: mirrorLimits(l) });
    }
    const labels = { copyActive: t("Límites iguales a la activa"), mirror: t("Límites al lado espejo"), scale: t("Escalar límites") };
    void changeRig(labels[op], next);
  };

  /** Vecindario de la activa: padre, hijos, controles que la siguen y cadenas de IK que la usan */
  const relations = createMemo(() => {
    const ctx = rigCtx();
    const j = activeJoint();
    const nodes: RelationNode[] = [];
    const edges: RelationEdge[] = [];
    const bone = ctx.bones[j];
    if (!bone) return { nodes, edges };
    const id = (k: number) => `b:${k}`;
    nodes.push({ id: id(j), label: bone.name, kind: "bone", role: "active" });
    if (bone.parent !== null) {
      nodes.push({ id: id(bone.parent), label: ctx.bones[bone.parent].name, kind: "bone", role: "parent" });
      edges.push({ from: id(bone.parent), to: id(j), kind: "hierarchy" });
    }
    for (const c of ctx.children[j].slice(0, 5)) {
      nodes.push({ id: id(c), label: ctx.bones[c].name, kind: "bone", role: "child" });
      edges.push({ from: id(j), to: id(c), kind: "hierarchy" });
    }
    const controls = new Map(ctx.settings.controls.map((c) => [c.id, c]));
    const shown = new Set<string>();
    const addControl = (cid: string) => {
      const c = controls.get(cid);
      if (!c || shown.has(cid)) return;
      shown.add(cid);
      nodes.push({ id: `c:${cid}`, label: c.name, kind: "control", role: "control" });
    };
    for (const c of ctx.settings.controls.filter((c) => c.parent === bone.name)) {
      addControl(c.id);
      edges.push({ from: `c:${c.id}`, to: id(j), kind: "follows" });
    }
    for (const chain of (ctx.settings.ikChains ?? []).filter((c) => c.joints.includes(bone.name)).slice(0, 3)) {
      nodes.push({ id: `k:${chain.id}`, label: chain.name, kind: "chain", role: "chain" });
      edges.push({ from: `k:${chain.id}`, to: id(j), kind: "ik" });
      for (const cid of [chain.target, chain.pole, ...(chain.curve ?? [])].filter(Boolean) as string[]) {
        if (shown.size >= 5) break;
        addControl(cid);
        edges.push({ from: `k:${chain.id}`, to: `c:${cid}`, kind: "ik" });
      }
    }
    // Restricciones que mueven la activa o que la usan de objetivo
    const bonesShown = new Set(nodes.filter((n) => n.kind === "bone").map((n) => n.label));
    const boneNode = (name: string) => {
      const k = ctx.boneIndex.get(name);
      if (k === undefined) return undefined;
      if (!bonesShown.has(name)) {
        bonesShown.add(name);
        nodes.push({ id: id(k), label: name, kind: "bone", role: "control" });
      }
      return id(k);
    };
    const related = (ctx.settings.constraints ?? []).filter(
      (c) => c.owner === bone.name || c.target === bone.name || (c.joints ?? []).includes(bone.name)
    );
    for (const c of related.slice(0, 3)) {
      nodes.push({ id: `r:${c.id}`, label: c.name, kind: "constraint", role: "chain" });
      const owner = boneNode(c.owner);
      if (owner) edges.push({ from: `r:${c.id}`, to: owner, kind: "constraint" });
      if (c.target?.startsWith("control:")) {
        addControl(c.target.slice(8));
        edges.push({ from: `c:${c.target.slice(8)}`, to: `r:${c.id}`, kind: "constraint" });
      } else if (c.target) {
        const target = boneNode(c.target);
        if (target) edges.push({ from: target, to: `r:${c.id}`, kind: "constraint" });
      }
    }
    return { nodes, edges };
  });

  const handleRelationSelect = (node: RelationNode) => {
    const [kind, rest] = [node.id.slice(0, 1), node.id.slice(2)];
    if (kind === "b") selectJoints([Number(rest)], Number(rest));
    else if (kind === "c") handleSelectControl(rest);
    else if (kind === "r") {
      setSelectedConstraint(rest);
      setRigEditorTab("ik");
    } else setSelectedChain(rest);
  };

  /** Conectar dos huesos en el grafo: el soltado copia el giro del arrastrado (se cambia en el panel) */
  const handleConnectConstraint = async (target: string, owner: string) => {
    const constraint: RigConstraint = {
      id: newRigId(CONSTRAINT_PREFIX.slice(0, -1)),
      name: t("Copiar giro: {owner}", { owner }),
      type: "copyRotation",
      owner,
      target,
      space: "local",
    };
    await setConstraints(t("Restricción: Copiar giro"), [...(rigSettings().constraints ?? []), constraint]);
    setSelectedConstraint(constraint.id);
    setStatusMessage(t("{owner} copia el giro de {target}: cambia el tipo en Restricciones (pestaña IK)", { owner, target }));
  };

  const handleReparent = (controlNode: string, boneName: string | null) => {
    const cid = controlNode.slice(2);
    const s = rigSettings();
    void changeRig(boneName ? t("El control sigue a {name}", { name: boneName }) : t("Control suelto"), {
      ...s,
      controls: s.controls.map((c) => (c.id === cid ? { ...c, parent: boneName } : c)),
    });
  };

  /** Huesos que comparten piel con lo que mueve la activa, por cuánto peso */
  const sharedSkin = createMemo(() => {
    const weights = weightsData();
    const ctx = rigCtx();
    const j = activeJoint();
    if (!weights || j < 0 || !ctx.bones[j]) return [];
    const own = new Set(ctx.bones[j].parent === null ? [j] : ctx.children[j]);
    const k = weights.maxInfluences;
    const totals = new Map<number, number>();
    let sum = 0;
    for (let v = 0; v < weights.numVertices; v++) {
      let mine = 0;
      for (let s = 0; s < k; s++) if (own.has(weights.weights[(v * k + s) * 2])) mine += weights.weights[(v * k + s) * 2 + 1];
      if (mine < 0.05) continue;
      for (let s = 0; s < k; s++) {
        const b = weights.weights[(v * k + s) * 2];
        const w = weights.weights[(v * k + s) * 2 + 1];
        if (own.has(b) || w <= 0) continue;
        totals.set(b, (totals.get(b) ?? 0) + w * mine);
        sum += w * mine;
      }
    }
    return [...totals.entries()]
      .sort((a, b) => b[1] - a[1])
      .slice(0, 5)
      .map(([b, w]) => ({ name: ctx.bones[b]?.name ?? t("hueso {n}", { n: b }), fraction: sum > 0 ? w / sum : 0 }));
  });

  // El rango de la activa en 3D
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const j = activeJoint();
    const limits = limitsPreview() ?? limitsOf(j);
    const ctx = rigCtx();
    const child = ctx.children[j]?.[0];
    if (!limits || child === undefined || pipeline.activeStep() !== "animate") {
      v.setLimitGizmo(null);
      return;
    }
    v.setLimitGizmo({ joint: j, limits, length: vec.length(vec.sub(ctx.bones[child].position, ctx.bones[j].position)) });
  });

  const jointPanel = (
    <JointPanel
      boneName={activeName()}
      limits={limitsPreview() ?? limitsOf(activeJoint())}
      current={activeCurrent()}
      trajectory={trajectory()}
      keyFrames={activeKeyFrames()}
      limitsOff={rigSettings().limitsOff === true}
      posing={animating()}
      canMesh={!!weightsData() && !!meshData()}
      hasSelection={jointSelection().length > 0}
      onLimitsOff={(off) => void changeRig(off ? t("No aplicar límites") : t("Aplicar límites"), { ...rigSettings(), limitsOff: off || undefined })}
      onLimits={setActiveLimits}
      onLimitsPreview={setLimitsPreview}
      onKind={handleLimitKind}
      onKeyEdit={handleLimitKeyEdit}
      onProbe={handleProbe}
      onAuto={handleAutoLimits}
      chain={chainView()}
      onChainDrag={handleChainDrag}
      disks={disks()}
      onBatch={handleLimitsBatch}
      relations={relations()}
      onSelectNode={handleRelationSelect}
      onReparent={handleReparent}
      onConnect={(target, owner) => void handleConnectConstraint(target, owner)}
      shared={sharedSkin()}
    />
  );

  const ikPanel = () => (
    <IkPanel
      chains={rigSettings().ikChains ?? []}
      controls={rigSettings().controls}
      selectedChain={selectedChain()}
      posing={animating()}
      hasSelection={jointSelection().length > 0}
      blend={chainValues().blend}
      pinned={chainValues().pinned}
      roll={chainValues().roll}
      keyed={chainValues().keyed}
      autoIk={autoIk()}
      onAutoIk={setAutoIk}
      onAutoRig={() => void handleAutoRig()}
      onNewChain={(solver) => void handleNewChain(solver)}
      onSelectChain={setSelectedChain}
      onChangeChain={changeChain}
      onDeleteChain={(id) =>
        void changeRig(t("Borrar cadena"), { ...rigSettings(), ikChains: (rigSettings().ikChains ?? []).filter((c) => c.id !== id) })
      }
      onScalar={handleIkScalar}
      onMatch={(to) => void handleMatch(to)}
    />
  );

  const constraintPanel = () => (
    <ConstraintPanel
      constraints={rigSettings().constraints ?? []}
      joints={rigBones().flatMap((b, j) => (b.parent === null || rigBones().some((c) => c.parent === j) ? [b.name] : []))}
      controls={rigSettings().controls}
      selected={selectedConstraint()}
      posing={animating()}
      activeJoint={rigBones()[viewSettings().selectedBone]?.name}
      otherJoints={jointSelection()
        .filter((j) => j !== viewSettings().selectedBone)
        .map((j) => rigBones()[j].name)}
      influence={constraintValues().influence}
      value={constraintValues().value}
      keyed={constraintValues().keyed}
      onNew={(type) => void handleNewConstraint(type)}
      onSelect={setSelectedConstraint}
      onChange={changeConstraint}
      onDelete={(id) => void handleDeleteConstraint(id)}
      onMove={handleMoveConstraint}
      onScalar={handleConstraintScalar}
    />
  );

  /** Ragdoll desde la pose del cuadro actual: un clip nuevo con la caída */
  const handleRagdoll = async (seconds: number) => {
    const ctx = rigCtx();
    if (ctx.bones.length < 2) return;
    const clip = activeClip();
    const f = Math.round(frame());
    const pose = clip ? evaluatePose(clip, f, ctx) : (viewer()?.getPose() ?? evaluatePose(undefined, 0, ctx));
    const previous = clip && f > clip.start ? evaluatePose(clip, f - 1, ctx) : null;
    const baked = ragdollClip(ctx, pose, previous, { seconds, fps: clip?.fps ?? 24, name: t("Ragdoll {n}", { n: clips().length + 1 }) });
    const before = clips();
    await history.execute(t("Ragdoll"), { kind: "clips", data: { before, after: [...before, baked], activeBefore: activeClipId(), activeAfter: baked.id } });
    setFrame(baked.start);
    setStatusMessage(t("Caída horneada en «{name}» ({seconds} s)", { name: baked.name, seconds }));
  };

  const posePanel = (
    <PosePanel
      posing={animating()}
      hasSelection={jointSelection().length > 0}
      space={transformSpace()}
      onSpace={setTransformSpace}
      onSelect={(command) => handleSelectCommand(command)}
      onReset={handleResetPose}
      onMirror={handleMirrorPose}
      onCopy={handleCopyPose}
      onPaste={handlePastePose}
      canPaste={canPaste()}
      onBreakdown={handleBreakdown}
      onPushRelax={handlePushRelax}
      onRagdoll={(seconds) => void handleRagdoll(seconds)}
    />
  );

  const libraryPanel = (
    <LibraryPanel
      hasSelection={jointSelection().length > 0}
      animations={presetAnimations()}
      onAddAnimation={(id) => void handleAddPresetClip(id)}
      factory={body() ? availablePoses(body()!) : []}
      library={poseLibrary()}
      onSavePose={(selectionOnly) => void handleSavePose(selectionOnly)}
      onDeletePose={(id) => changePoseLibrary(t("Borrar pose"), poseLibrary().filter((p) => p.id !== id))}
      onRenamePose={(id, name) => changePoseLibrary(t("Renombrar pose"), poseLibrary().map((p) => (p.id === id ? { ...p, name } : p)))}
      onPoseMeta={(id, meta) =>
        changePoseLibrary(
          t("Categoría y etiquetas de la pose"),
          poseLibrary().map((p) => (p.id === id ? { ...p, category: meta.category, tags: meta.tags.length > 0 ? meta.tags : undefined } : p)),
        )
      }
      onApplyPose={handleApplyLibraryPose}
    />
  );

  // Editor de pose y rig al costado del visor (como el de texturas)
  const [rigEditorOpen, setRigEditorOpen] = createPersisted("rigEditor.open", false);
  const [rigEditorTab, setRigEditorTab] = createPersisted<RigEditorTab>("rigEditor.tab", "joint");
  const [rigEditorFraction, setRigEditorFraction] = createPersisted("rigEditor.fraction", 0.45);
  const rigEditorVisible = () => rigEditorOpen() && animating() && !textureEditor();
  const toggleRigEditor = () => {
    if (!rigEditorOpen()) setTextureEditor(undefined);
    setRigEditorOpen(!rigEditorOpen());
  };
  const resizeRigEditor = (e: PointerEvent) => {
    const start = rigEditorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setRigEditorFraction(Math.min(0.75, Math.max(0.2, start + dx / width))));
  };
  const openLibrary = () => {
    setTextureEditor(undefined);
    setRigEditorTab("library");
    setRigEditorOpen(true);
  };
  // Editor de esqueleto al costado del visor, en la sección Esqueleto:
  // crear → ajustar → pesos, y los ayudantes del rig
  const [skeletonEditorOpen, setSkeletonEditorOpen] = createPersisted("skeletonEditor.open", false);
  const [skeletonEditorTab, setSkeletonEditorTab] = createPersisted<SkeletonEditorTab>("skeletonEditor.tab", "templates");
  const [skeletonEditorFraction, setSkeletonEditorFraction] = createPersisted("skeletonEditor.fraction", 0.42);
  const inSkeletonStep = () => pipeline.activeStep() === "skeleton";
  const skeletonEditorVisible = () => skeletonEditorOpen() && inSkeletonStep() && !textureEditor();
  const toggleSkeletonEditor = () => {
    if (!skeletonEditorOpen()) setTextureEditor(undefined);
    setSkeletonEditorOpen(!skeletonEditorOpen());
  };
  const resizeSkeletonEditor = (e: PointerEvent) => {
    const start = skeletonEditorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setSkeletonEditorFraction(Math.min(0.75, Math.max(0.2, start + dx / width))));
  };
  // Panel lateral de materiales (espacio Materiales)
  const [materialEditorOpen, setMaterialEditorOpen] = createPersisted("materialEditor.open", true);
  const [materialEditorTab, setMaterialEditorTab] = createPersisted<MaterialEditorTab>("materialEditor.tab", "materials");
  // Pestañas guardadas de antes: «Objeto» se fundió con «Materiales»
  if ((materialEditorTab() as string) === "object") setMaterialEditorTab("materials");
  const [materialEditorFraction, setMaterialEditorFraction] = createPersisted("materialEditor.fraction", 0.32);
  const inMaterialsWorkspace = () => pipeline.workspace()?.id === "materials";
  const materialEditorVisible = () => inMaterialsWorkspace() && materialEditorOpen();
  const resizeMaterialEditor = (e: PointerEvent) => {
    const start = materialEditorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setMaterialEditorFraction(Math.min(0.7, Math.max(0.2, start + dx / width))));
  };
  /** Acciones sobre los materiales del archivo, y las primitivas del nodo elegido */
  const materialActions = (): MaterialActions => ({
    materials: sceneStructure()?.materials ?? [],
    onEdit: editMaterial,
    onAdd: addMaterial,
    onAssign: assignMaterial,
    onRemove: removeMaterial,
    onAssignMany: assignMany,
    onAddMany: addMany,
    modelSize: glassScale(),
    textureUrls: textureUrls(),
    onLoadMap: loadMap,
    onClearMap: clearMap,
    onOpenTexture: (index, slot) => openTextureEditor(displayQuad() ? "quad" : "original", { material: index, slot }),
  });
  const selectedNodePrimitives = (): NodePrimitive[] => {
    // Con los quads a la vista, las partes elegidas son objetos de su piel: cada uno, su material
    if (displayQuad()) {
      const count = skinMaterialInfos().length;
      return pickedNodes()
        .filter((n) => n < count)
        .map((n) => ({ mesh: 0, primitive: n, material: n, shared: 1 }));
    }
    const structure = sceneStructure();
    if (!structure) return [];
    const uses = structure.meshes.flatMap((m) => m.primitives).filter((p) => p.material !== null);
    const meshes = [...new Set(pickedNodes().flatMap((n) => structure.nodes[n]?.mesh ?? []))];
    return meshes.flatMap((meshIndex) =>
      structure.meshes[meshIndex].primitives.map((p, j) => ({
        mesh: meshIndex,
        primitive: j,
        material: p.material,
        shared: uses.filter((u) => u.material === p.material).length,
      }))
    );
  };

  // El editor de texturas sigue a la parte elegida: pasa al material de esa parte
  createEffect(
    on(
      () => [pickedNodes().join(","), selectedNodePrimitives().map((p) => p.material).join(",")],
      () => {
        const current = textureEditor();
        if (!current || displayQuad()) return;
        const materials = selectedNodePrimitives().flatMap((p) => (p.material === null ? [] : [p.material]));
        if (!materials.length || materials.includes(current.material)) return;
        setTextureEditor({ ...current, material: materials[0] });
      },
      { defer: true }
    )
  );
  // Pestaña Texturas sin textura abierta (recién abierto el proyecto): la del color del primer material
  createEffect(() => {
    if (materialEditorVisible() && materialEditorTab() === "textures" && !textureEditor()) {
      const first = untrack(selectedNodePrimitives).find((p) => p.material !== null)?.material;
      setTextureEditor({ material: first ?? 0, slot: "base" });
    }
  });
  /** Cierra el panel de materiales y, como comparten espacio, también el de texturas */
  const closeMaterialArea = () =>
    batch(() => {
      setMaterialEditorOpen(false);
      setTextureEditor(undefined);
    });

  // Panel lateral de Orizon3D (como los editores de pieles y de rig)
  const [scanEditorOpen, setScanEditorOpen] = createPersisted("scanEditor.open", true);
  const [scanEditorTab, setScanEditorTab] = createPersisted<ScanEditorTab>("scanEditor.tab", "capture");
  const [scanEditorFraction, setScanEditorFraction] = createPersisted("scanEditor.fraction", 0.4);
  const inScanWorkspace = () => pipeline.workspace()?.id === "scan";
  const scanEditorVisible = () => inScanWorkspace() && scanEditorOpen() && !textureEditor();
  const resizeScanEditor = (e: PointerEvent) => {
    const start = scanEditorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setScanEditorFraction(Math.min(0.75, Math.max(0.2, start + dx / width))));
  };
  /** Abre Orizon3D en una pestaña (desde la pantalla de inicio) */
  const openScanEditor = (tab: ScanEditorTab) => {
    setTextureEditor(undefined);
    pipeline.setActiveStep("scan");
    setScanEditorTab(tab);
    setScanEditorOpen(true);
  };
  /** La nube se ve y se edita en el visor (en Orizon3D, con una nube abierta) */
  const cloudEditing = () => inScanWorkspace() && !!scanCloud.info() && scanCloud.shown();
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const on = cloudEditing();
    v.setCloudFocus(on);
    v.setCloudTool(on ? scanCloud.tool() : null);
  });

  /** Props del paso Esqueleto: la barra lateral y las pestañas del editor */
  const skeletonStepProps = (): SkeletonStepProps => ({
    presets: skeletonPresets(),
    selectedPreset: selectedSkeleton(),
    skeletonLoaded: skeletonLoaded(),
    skeletonBones: skeletonData()?.bones.length,
    onPresetChange: handleSkeletonChange,
    autorigConfig: autorigConfig(),
    onAutorigConfigChange: setAutorigConfig,
    onAutorig: handleAutorig,
    canAutorig: meshLoaded() && skeletonLoaded(),
    hasModel: meshLoaded(),
    isProcessing: isProcessing(),
    autorigComplete: autorigComplete(),
    numBones: boneNames().length || undefined,
    skeletonTransform: skeletonTransform(),
    onTransformChange: handleTransformChange,
    onAutoFit: handleAutoFit,
    fitInfo: fitInfo(),
    editorOpen: skeletonEditorVisible(),
    onToggleEditor: toggleSkeletonEditor,
    onResetTransform: handleResetTransform,
    editing: boneEditMode() && activeTool() === "move",
    onEdit: () => useTool("move"),
    symmetric: symmetricEdit(),
    onSymmetricChange: setSymmetricEdit,
    onCenterAll: () => handleCenterBones(false),
    painting: activeTool() === "paint",
    onPaint: () => useTool("paint"),
    paintConfig: paintConfig(),
    onPaintConfigChange: setPaintConfig,
    boneNames: skeletonData()?.bones.map((b) => b.name) ?? [],
    selectedBone: viewSettings().selectedBone,
    onSelectBone: (index: number) => {
      setViewSettings((prev) => ({ ...prev, selectedBone: index, showWeights: true }));
      viewerRef?.selectBone(index);
    },
    posing: boneEditMode() && activeTool() === "rotate",
    onPose: () => useTool("rotate"),
    onResetPose: () => viewerRef?.resetPose(),
  });

  // ─── Ajuste fino de articulaciones (pestaña Ajustar) ──────────────────────

  const sendBonePositions = async (positions: Vec3[]) => {
    const data = await invoke<TauriSkeletonData>("set_bone_positions", { positions });
    setSkeletonData(tauriSkeletonToViewer(data));
  };
  const jointEditCtx = (): JointEditContext => {
    const ctx = rigCtx();
    return { parents: ctx.bones.map((b) => b.parent), mirror: ctx.mirror, symmetry: ctx.symmetry };
  };
  /** Mayor medida de la caja del esqueleto (los pasos son una fracción de ella) */
  const skeletonSize = () => {
    const ps = rigBones().map((b) => b.position);
    if (ps.length === 0) return 1;
    const extent = [0, 1, 2].map((k) => Math.max(...ps.map((p) => p[k])) - Math.min(...ps.map((p) => p[k])));
    return Math.max(...extent) || 1;
  };
  /** Aplica un ajuste a todas las posiciones; queda en el historial y descarta los pesos */
  const tuneJoints = async (description: string, edit: (positions: Vec3[], ctx: JointEditContext) => Vec3[]) => {
    const before = rigBones().map((b) => [...b.position] as Vec3);
    if (before.length === 0) return;
    const after = edit(before, jointEditCtx());
    if (after.every((p, i) => p.every((x, k) => Math.abs(x - before[i][k]) < 1e-12))) return;
    try {
      await history.execute(description, { kind: "jointPositions", data: { before, after } });
      dropWeights(t("Ajustaste el esqueleto"));
    } catch (e) {
      console.error("Joint tune error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };
  const tunedJoint = () => {
    const j = viewSettings().selectedBone;
    return j >= 0 && j < rigBones().length ? j : -1;
  };
  const DIRECTION_NAMES: Record<TuneDirection, string> = {
    forward: "adelante",
    back: "atrás",
    up: "arriba",
    down: "abajo",
    left: "a la izquierda",
    right: "a la derecha",
  };
  const handleTuneMove = (direction: TuneDirection, fraction: number, withChildren: boolean) => {
    const j = tunedJoint();
    if (j < 0) return;
    const { forward, up, right } = bodyAxes(rigCtx().body);
    const axis = { forward, back: forward, up, down: up, right, left: right }[direction];
    const sign = direction === "back" || direction === "down" || direction === "left" ? -1 : 1;
    const d = sign * fraction * skeletonSize();
    void tuneJoints(t("Mover {name} {direction}", { name: rigBones()[j].name, direction: t(DIRECTION_NAMES[direction]) }), (ps, ctx) =>
      moveJoints(ps, ctx, j, [axis[0] * d, axis[1] * d, axis[2] * d], withChildren, symmetricEdit())
    );
  };
  const handleTuneRotate = (rotation: TuneRotation, degrees: number) => {
    const j = tunedJoint();
    if (j < 0) return;
    const { forward, up, right } = bodyAxes(rigCtx().body);
    const rad = (degrees * Math.PI) / 180;
    const p = rigBones()[j].position;
    // Ángulos con el signo de la interfaz: + adelante, + abrir, + a la izquierda
    const side = sideOf(p, jointEditCtx(), skeletonSize()) || 1;
    const [axis, angle] =
      rotation === "pitch" ? [right, -rad] : rotation === "spread" ? [forward, side * rad] : [up, -rad];
    void tuneJoints(t("Girar desde {name}", { name: rigBones()[j].name }), (ps, ctx) => rotateLimb(ps, ctx, j, axis, angle, symmetricEdit()));
  };
  const handleTuneStretch = (fraction: number) => {
    const j = tunedJoint();
    if (j < 0) return;
    void tuneJoints(fraction > 0 ? t("Alargar hasta {name}", { name: rigBones()[j].name }) : t("Acortar hasta {name}", { name: rigBones()[j].name }), (ps, ctx) =>
      stretchBone(ps, ctx, j, fraction * skeletonSize(), symmetricEdit())
    );
  };
  const handleTunePosition = (view: Vec3, withChildren: boolean) => {
    const j = tunedJoint();
    if (j < 0) return;
    const target = fromView(view);
    const p = rigBones()[j].position;
    void tuneJoints(t("Posición de {name}", { name: rigBones()[j].name }), (ps, ctx) =>
      moveJoints(ps, ctx, j, [target[0] - p[0], target[1] - p[1], target[2] - p[2]], withChildren, symmetricEdit())
    );
  };
  const jointTunePanel = () => (
    <JointTunePanel
      boneNames={rigBones().map((b) => b.name)}
      selected={tunedJoint()}
      onSelect={(i) => selectJoints([i], i)}
      position={tunedJoint() >= 0 ? toView(rigBones()[tunedJoint()].position) : undefined}
      hasParent={tunedJoint() >= 0 && rigBones()[tunedJoint()].parent !== null}
      sided={
        tunedJoint() >= 0 &&
        rigCtx().mirror[tunedJoint()] != null &&
        sideOf(rigBones()[tunedJoint()].position, jointEditCtx(), skeletonSize()) !== 0
      }
      symmetric={symmetricEdit()}
      onSymmetricChange={setSymmetricEdit}
      onSetPosition={handleTunePosition}
      onMove={handleTuneMove}
      onRotate={handleTuneRotate}
      onStretch={handleTuneStretch}
      onCopySide={() => {
        const j = tunedJoint();
        if (j >= 0) void tuneJoints(t("Copiar el lado al otro"), (ps, ctx) => copySide(ps, ctx, j, skeletonSize()));
      }}
      onCenter={meshLoaded() ? () => handleCenterBones(true) : undefined}
      disabled={isProcessing()}
    />
  );

  /** Pestañas del editor de esqueleto */
  const skeletonEditorPanels: Record<SkeletonEditorTab, () => JSX.Element> = {
    templates: () => (
      <TemplateGallery
        presets={skeletonPresets()}
        shapes={templateShapes()}
        selected={selectedSkeleton()}
        onPick={(id) => void handleSkeletonChange(id)}
        onCustomize={() => setSkeletonEditorTab("create")}
        disabled={isProcessing()}
      />
    ),
    create: () => (
      <>
        <BodyBuilder plan={bodyPlan()} onChange={handleBodyPlanChange} onShape={handleBodyShape} disabled={isProcessing()} />
        <div>{skeletonEditPanel}</div>
      </>
    ),
    fit: () => <SkeletonFitTab {...skeletonStepProps()} tunePanel={jointTunePanel()} />,
    weights: () => <SkeletonWeightsTab {...skeletonStepProps()} />,
    controls: () => (
      <>
        <div>
          {ikPanel()}
          {constraintPanel()}
        </div>
        {rigPanel()}
      </>
    ),
  };

  const rigEditorPanels = { library: libraryPanel, joint: jointPanel, pose: posePanel, ik: <div>{ikPanel()}{constraintPanel()}</div>, rig: rigPanel() };

  /** Hay esqueleto y las herramientas actúan sobre él (atajos de selección de pose) */
  const rigging = () => !!skeletonData() && toolCtx() !== "object";


  /**
   * `extras` de glTF para otras herramientas: los límites de giro en los
   * nodos que giran con cada articulación (sus hijos; la raíz, el suyo), con
   * los ejes de la articulación para leerlos, y en la raíz los datos del rig
   * (controles, cadenas IK, restricciones y grupos)
   */
  const rigExtras = (): Record<string, { pinocchio: Record<string, unknown> }> => {
    const ctx = rigCtx();
    const s = rigSettings();
    const out: Record<string, { pinocchio: Record<string, unknown> }> = {};
    const put = (name: string, key: string, value: unknown) => {
      out[name] ??= { pinocchio: {} };
      out[name].pinocchio[key] = value;
    };
    ctx.bones.forEach((b, j) => {
      const limits = boneProps(s, b.name).limits;
      if (!limits) return;
      const nodes = b.parent === null ? [j] : ctx.children[j];
      for (const c of nodes) put(ctx.bones[c].name, "limits", { joint: b.name, axes: ctx.frames[j].q, ...limits });
    });
    const root = ctx.bones.find((b) => b.parent === null);
    if (root && (s.controls.length > 0 || (s.ikChains ?? []).length > 0 || (s.constraints ?? []).length > 0)) {
      put(root.name, "rig", { controls: s.controls, ikChains: s.ikChains ?? [], constraints: s.constraints ?? [], groups: s.groups });
    }
    return out;
  };

  /** Exporta el sólido del diseño (STEP exacto o malla) */
  const handleExportDesign = async () => {
    try {
      const format = exportOptions().format;
      const extensions = format === "step" ? ["step", "stp"] : format === "iges" || format === "iges-caras" ? ["igs", "iges"] : [format];
      const name = format.startsWith("iges") ? "IGES" : format.toUpperCase();
      const part = designParts().find((p) => p.key === exportPart());
      const assembly = part?.key === "assembly";
      const base = assembly ? "ensamble" : part ? part.name.replace(/[^\p{L}\p{N}_-]+/gu, "_") : (fileName() ?? "diseño").replace(/\.[^.]+$/, "");
      const selected = await save({
        title: t("Exportar {name}", { name }),
        defaultPath: `${base}.${extensions[0]}`,
        filters: [{ name, extensions }],
      });
      if (!selected) return;
      const path = /\.[^./]+$/.test(selected) ? selected : `${selected}.${extensions[0]}`;
      const file = path.split("/").pop();
      if (part?.key === "tabs" || part?.key === "tabs-one") {
        // Cada pestaña en su archivo (nombre-pestaña.ext) o todos los diseños en uno, sin cambiar la activa
        const list = part.key === "tabs" ? cad.tabs().tabs.map((x) => ({ id: x.id as number | null, path: path.replace(/(\.[^./]+)$/, `-${tBackend(x.name).replace(/[^\p{L}\p{N}_-]+/gu, "_")}$1`) })) : [{ id: null, path }];
        let total = 0;
        for (const x of list) total += await busy(t("Exportando a {file}...", { file: x.path.split("/").pop() ?? "" }), () => cad.exportTabs(x.path, format, x.id));
        setLastExport({ bytes: total, files: list.map((x) => x.path) });
        setStatusMessage(list.length > 1 ? t("Exportadas {n} pestañas ({size})", { n: list.length, size: formatBytes(total) }) : t("Diseño exportado: {file} ({size})", { file: file ?? "", size: formatBytes(total) }));
        pipeline.markCompleted("export");
        return;
      }
      if (part?.key === "configs") {
        // Cada variante (y la base) calculada y exportada; al final vuelve la que estaba
        const doc = cad.committed();
        const before = doc?.active_configuration ?? null;
        const variants: { index: number | null; name: string }[] = [
          { index: null, name: "base" },
          ...(doc?.configurations ?? []).map((c, i) => ({ index: i, name: c.name })),
        ];
        const files: string[] = [];
        let total = 0;
        try {
          for (const v of variants) {
            const p = path.replace(/(\.[^./]+)$/, `-${v.name.replace(/[^\p{L}\p{N}_-]+/gu, "_")}$1`);
            await cad.commit((d) => (d.active_configuration = v.index));
            await cad.settled();
            total += await busy(t("Exportando {name}...", { name: v.name }), () => cad.exportDesign(p, format));
            files.push(p);
          }
        } finally {
          await cad.commit((d) => (d.active_configuration = before));
        }
        setLastExport({ bytes: total, files });
        setStatusMessage(t("Exportadas {n} variantes ({size})", { n: files.length, size: formatBytes(total) }));
        pipeline.markCompleted("export");
        return;
      }
      const bytes = await busy(t("Exportando a {file}...", { file: file ?? "" }), () => cad.exportDesign(path, format, part?.id, assembly, !!exportOptions().compensate));
      setLastExport({ bytes, files: [path] });
      setStatusMessage(t("Diseño exportado: {file} ({size})", { file: file ?? "", size: formatBytes(bytes) }));
      pipeline.markCompleted("export");
    } catch (e) {
      console.error("Export error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      setProgress(undefined);
    }
  };

  const handleExport = async () => {
    try {
      const formats = supportedFormats();
      if (!formats) return;
      const opts = exportOptions();
      // Las imágenes no pasan por el exportador: se hacen en el espacio Render
      if (IMAGE_FORMATS.includes(opts.format)) return openRender(opts.format as RenderSettings["format"]);
      const format = formats.export.find((f) => f.id === opts.format);
      if (!format) return;

      const baseName = (fileName() ?? (meshLoaded() ? "modelo" : "esqueleto")).replace(/\.[^.]+$/, "");
      const selected = await save({
        title: t("Exportar {name}", { name: format.name }),
        defaultPath: `${baseName}.${format.extensions[0]}`,
        filters: [{ name: format.name, extensions: format.extensions }],
      });

      if (!selected) return;
      // El diálogo no siempre agrega la extensión
      const path = /\.[^./]+$/.test(selected) ? selected : `${selected}.${format.extensions[0]}`;
      const name = path.split("/").pop();

      const includeRig = exportIncludeRig() && autorigComplete();
      // Sin modelo va el esqueleto solo; BVH lleva el esqueleto y la animación activa
      const skeletonOnly = !meshLoaded();
      const bvh = opts.format === "bvh";
      // La mezcla de capas activa va horneada como una animación más (en BVH, en lugar de la activa)
      const mix = mixer().enabled && mixer().layers.length > 0 ? bakeMixer(mixer(), clips(), rigCtx(), "Mezcla", activeClip()?.fps ?? 24) : undefined;
      const exported = bvh ? (mix ? [mix] : clips().filter((c) => c.id === activeClipId())) : mix ? [...clips(), mix] : clips();
      const withAnimations = bvh || skeletonOnly || includeRig;
      // La pila de evaluación horneada a giros por cuadro (en el worker, sobre una instantánea del rig)
      let bakedForExport: AnimationClip[] | null = null;
      if (withAnimations) {
        if (animHeavyBusy) return;
        animHeavyBusy = true;
        try {
          bakedForExport = await busy(t("Horneando animaciones..."), () => bakeClipsAsync(exported, rigBones(), rigSettings()));
        } finally {
          animHeavyBusy = false;
        }
      }
      const result = await busy(t("Exportando a {file}...", { file: name ?? "" }), () => invoke<ExportResult>("export_model", {
        config: {
          format: opts.format,
          path,
          include_skeleton: includeRig,
          include_weights: includeRig,
          use_retopology: exportUseRetopology() && quadMeshLoaded(),
          compact_uv: compactUv(),
          draco: opts.draco,
          draco_level: opts.dracoLevel,
          draco_position_bits: opts.highPrecision ? 16 : 14,
          simplify_ratio: opts.simplifyPercent < 100 ? opts.simplifyPercent / 100 : null,
          max_texture_size: opts.maxTextureSize > 0 ? opts.maxTextureSize : null,
          texture_quality: opts.textureQuality > 0 ? opts.textureQuality : null,
          optimize_geometry: opts.cleanGeometry,
          strip_unused: opts.cleanGeometry,
          // La pila de evaluación horneada a giros por cuadro: lo único que entienden glTF, USD y BVH
          animations: bakedForExport ? clipsForExport(bakedForExport, boneIndex()) : null,
          non_deforming: rigBones().flatMap((b, i) => (boneProps(rigSettings(), b.name).deform ? [] : [i])),
          skeleton_only: skeletonOnly,
          bone_shapes: exportBoneShapes(),
          node_extras: (includeRig || skeletonOnly) && (opts.format === "glb" || opts.format === "gltf") ? rigExtras() : null,
          fps: activeClip()?.fps ?? null,
          scale_factor: (opts.format === "usdz" || opts.format === "usda") && (opts.usdScale ?? 1) !== 1 ? opts.usdScale : null,
          split_orm_channels: opts.usdSplitOrm === true,
          arkit_compatible: opts.usdArkit === true,
        },
      }));

      setLastExport({ bytes: result.total_bytes, files: result.files_created });
      setStatusMessage(t("{message}: {name} ({size})", { message: tBackend(result.message), name: name ?? "", size: formatBytes(result.total_bytes) }));

      // Pipeline: mark export as completed
      pipeline.markCompleted("export");
    } catch (e) {
      console.error("Export error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      setProgress(undefined);
    }
  };

  // ── Render de una imagen ──
  // Sin cámaras todavía: sale de la vista, recortada al aspecto elegido (PLAN_RENDER.md, fase 1)

  const inRender = () => pipeline.workspace()?.id === "render";
  // Panel de opciones a la izquierda del visor (como Orizon3D y los demás editores)
  const [renderEditorOpen, setRenderEditorOpen] = createPersisted("renderEditor.open", true);
  const [renderEditorFraction, setRenderEditorFraction] = createPersisted("renderEditor.fraction", 0.3);
  const renderEditorVisible = () => inRender() && renderEditorOpen() && !textureEditor();
  const resizeRenderEditor = (e: PointerEvent) => {
    const start = renderEditorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setRenderEditorFraction(Math.min(0.6, Math.max(0.2, start + dx / width))));
  };
  // ── Fabricar: preparar e imprimir (laminador incluido) en pestañas, a la izquierda del visor ──
  const inPrint = () => pipeline.workspace()?.id === "print";
  const [printEditorOpen, setPrintEditorOpen] = createPersisted("printEditor.open", false);
  const [printEditorTab, setPrintEditorTab] = createPersisted<FabTab>("printEditor.tab", "printer");
  const [printEditorFraction, setPrintEditorFraction] = createPersisted("printEditor.fraction", 0.3);
  const printEditorVisible = () => inPrint() && printEditorOpen() && !textureEditor();
  const openPrintEditor = (tab: FabTab) => {
    setPrintEditorTab(tab);
    setPrintEditorOpen(true);
  };
  // La impresora y el material de Fabricar siguen siempre a la máquina y al filamento elegidos
  const [slicerInfo] = createResource(loadSlicerInfo);
  createEffect(() => {
    const info = slicerInfo();
    if (!info) return;
    const next = syncedPrep(printPrep(), info, printPresets()?.materials ?? []);
    if (next) setPrintPrep(next);
  });
  const resizePrintEditor = (e: PointerEvent) => {
    const start = printEditorFraction();
    const width = splitRef?.clientWidth ?? 1;
    startDrag(e, "col-resize", (dx) => setPrintEditorFraction(Math.min(0.6, Math.max(0.2, start + dx / width))));
  };
  /** Lo que reciben el panel derecho de Fabricar y su panel izquierdo */
  const fabProps = (): Print3DStepProps => ({
    onTune: () => setTuneOpen(true),
    articulate: meshLoaded() ? articulateProps() : undefined,
    bricks: meshLoaded() ? bricksProps() : undefined,
    onAnalyze: handleAnalyzePrint3d,
    onScale: handleScaleForPrint,
    onUndoScale: handleUndoPrintScale,
    canUndoScale: canUndoPrintScale(),
    onSubdivide: handleSubdivide,
    onExportPiece: handleExportPiece,
    presets: printPresets(),
    piecesView: {
      on: piecesViewOn(),
      explode: piecesExplode(),
      busy: piecesViewBusy(),
      onToggle: () => setPiecesViewOn(!piecesViewOn()),
      onExplode: setPiecesExplode,
    },
    skin: {
      zone: skinZone(),
      picking: skinPicking(),
      onTogglePicking: () => setSkinPicking(!skinPicking()),
      previewing: skinPreviewOn(),
      previewBusy: skinPreviewBusy(),
      onTogglePreview: () => {
        if (!skinPreviewOn()) setSkinPicking(false);
        setSkinPreviewOn(!skinPreviewOn());
      },
      onGrow: growSkinZone,
      onInvert: invertSkinZone,
      onClear: clearSkinZone,
      pickTarget: skinPickTarget(),
      onPickTarget: setSkinPickTarget,
      onProtectHoles: protectSkinHoles,
      onClearProtected: clearSkinProtected,
      painting: skinMaskPainting(),
      onTogglePainting: toggleSkinMaskPainting,
      brush: skinBrush(),
      onBrush: setSkinBrush,
      onClearMask: clearSkinMask,
      library: skinLibrary(),
      settings: skinImage(),
      onSettings: setSkinImage,
      onImport: importSkinImage,
      onRemove: removeSkinImage,
      estimate: skinEstimate(),
      onApply: applySkin,
    },
    fab: fabInfo(),
    onFabNeeded: handleFabNeeded,
    prep: printPrep(),
    onPrep: setPrintPrep,
    readiness: printReadiness(),
    onCheck: handleCheckPrint,
    orientations: printOrientations(),
    onSuggestOrientation: handleSuggestOrientation,
    onApplyOrientation: handleApplyOrientation,
    jointsReport: jointsReport(),
    onAddJoints: handleAddJoints,
    materialEstimate: materialEstimate(),
    onEstimate: handleEstimateMaterial,
    plateResult: plateResult(),
    prepareReport: prepareReport(),
    onPrepareAll: handlePrepareAll,
    platePreview: platePreview(),
    plateView: { plate: plateViewIndex(), busy: plateViewBusy(), onView: setPlateViewIndex },
    onPreviewPlates: handlePreviewPlates,
    onExportPlates: handleExportPlates,
    onOpenEditor: openPrintEditor,
    editorTab: printEditorVisible() ? printEditorTab() : undefined,
    selection: {
      objects: selectedObjects().map((o) => ({ id: o.id, name: o.name })),
      revision: selectedObjects().map((o) => `${o.id}:${o.rev ?? 0}`).join(",") + `|${meshRevision()}`,
      onExport: (format, spacing) => void handleExportObjects(format, spacing),
    },
    analysis: meshAnalysis(),
    subdivideResult: subdivideResult(),
    canAnalyze: meshLoaded(),
    isProcessing: isProcessing(),
    });
  // En Fabricar el modelo se ve sobre la cama de la impresora: la del laminador si está
  // abierto (su perfil de Orca), si no la elegida en Fabricar
  createEffect(() => {
    const v = viewer();
    if (!v) return;
    const bed = inPrint() ? prepPrinter(printPrep(), printPresets()).build_volume : undefined;
    v.setPrintBed(bed ? [bed[0], bed[1], bed[2]] : null);
  });

  /** Abre el espacio Render; con `format`, ya con ese formato de imagen elegido */
  const openRender = (format?: RenderSettings["format"]) => {
    if (!viewer() || !hasWork() || inDesign()) return;
    if (format) setRenderSettings({ ...renderSettings(), format });
    setRenderEditorOpen(true);
    pipeline.openWorkspace("render");
  };
  // El editor de texturas queda abierto al costado al cambiar de espacio y tapa las opciones del
  // render (comparten el lugar a la izquierda del visor): al entrar a Render se cierra
  createEffect(
    on(inRender, (now) => {
      if (now) setTextureEditor(undefined);
    }, { defer: true })
  );
  // El tamaño de la vista cambia con la ventana y los paneles
  createEffect(() => {
    if (!inRender()) return;
    const update = () => {
      const v = viewer();
      if (v) setRenderViewSize(v.getViewSize());
    };
    update();
    const id = window.setInterval(update, 400);
    onCleanup(() => clearInterval(id));
  });
  // Marco con el área exacta que saldrá, mientras el diálogo está abierto
  createEffect(() => {
    const v = viewer();
    if (!v || !inRender()) return;
    const { cell } = renderLayout(renderSettings(), renderViewSize());
    v.setRenderFrame(cell.width / cell.height);
    onCleanup(() => v.setRenderFrame(null));
  });
  /** Lleva el visor a una cámara del render, encuadrada para la imagen que saldrá */
  /** Fondo de estudio en el visor mientras se está en Render: se ve como saldrá en la imagen */
  const liveStudio = () => {
    const s = renderSettings();
    return inRender() && s.studio && meshLoaded() ? { color: s.studioColor, gloss: s.studioGloss } : null;
  };
  createEffect(() => {
    const v = viewer();
    // Depende de la malla: si se reemplaza, el set se mide de nuevo
    meshData();
    if (v) v.setStudio(liveStudio());
  });

  const previewRenderCamera = (id: string, zoom?: number) => {
    const v = viewer();
    const camera = renderCameraById(id);
    if (!v || !camera?.direction) return;
    const { cell } = renderLayout(renderSettings(), v.getViewSize());
    v.setRenderCamera(camera.direction, cell.width / cell.height, zoom ?? cameraZoom(renderSettings(), id));
    // El muro queda detrás del modelo según la nueva cámara
    if (liveStudio()) v.setStudio(liveStudio());
  };

  /** Flechas de la cámara del render, como en Inkscape: 2 px, Alt 1 px y Shift 10 veces más */
  const panRenderCamera = (dx: number, dy: number, mods?: { shiftKey: boolean; altKey: boolean }) => {
    viewerRef?.panCamera(dx, dy, mods?.altKey ? 1 : mods?.shiftKey ? 20 : 2);
  };
  /**
   * Una imagen con el motor elegido: el del visor o GeppettoRay (Rust, en segundo plano).
   * Con GeppettoRay el avance trae pasada y tiempo estimado, y `onPreview` recibe la
   * imagen que se va afinando.
   */
  const renderImage = async (
    v: Viewer3D,
    opts: RenderStillOptions,
    s: RenderSettings,
    onProgress: (fraction: number) => void,
    signal: AbortSignal,
    onPreview?: (png: Uint8Array) => void,
  ): Promise<StillImage> => {
    if (s.engine !== "geppettoray") return v.renderStill(opts, onProgress, signal);
    const view = v.getRayView();
    if (opts.lights) view.lights = opts.lights;
    const show = (p: RayProgress) => {
      onProgress(p.fraction);
      setRenderDetail(
        t("Pasada {pass} de {passes} · {samples} de {total} muestras{eta}", {
          pass: p.pass,
          passes: p.passes,
          samples: p.samples,
          total: p.totalSamples,
          eta: p.etaSecs > 0 ? t(" · faltan {time}", { time: formatEta(p.etaSecs) }) : "",
        }),
      );
    };
    try {
      const hdri = s.rayHdri ? { path: s.rayHdri, intensity: s.rayHdriIntensity, rotationDeg: s.rayHdriRotation } : undefined;
      return await renderRay(invoke as never, view, opts, { samples: s.raySamples, denoise: s.rayDenoise, exposure: s.rayExposure, hdri }, show, signal, onPreview);
    } finally {
      setRenderDetail(undefined);
    }
  };
  /** Contenedor donde se dibuja la vista previa del render: su origen es el de sus coordenadas */
  let renderHost: HTMLDivElement | undefined;
  const closeRenderPreview = () => {
    const old = renderPreview();
    if (old) URL.revokeObjectURL(old.url);
    setRenderPreview(undefined);
  };
  /** Render de verdad de la vista actual, del tamaño del marco, para ver cómo va saliendo */
  const handleRenderPreview = async () => {
    const v = viewer();
    if (!v || renderProgress() !== undefined) return;
    const s = renderSettings();
    const layout = renderLayout(s, v.getViewSize());
    // Del tamaño del marco en el visor, así la imagen lo cubre exacto
    const frame = v.getRenderFrameRect(layout.cell.width / layout.cell.height, renderHost);
    const scale = Math.min(1, 2048 / Math.max(frame.pixels.width, frame.pixels.height));
    const width = Math.max(16, Math.round(frame.pixels.width * scale));
    const height = Math.max(16, Math.round(frame.pixels.height * scale));
    const controller = new AbortController();
    renderAbort = controller;
    setRenderProgress(0);
    try {
      const image = await renderImage(
        v,
        {
          width,
          height,
          background: s.studio ? "color" : s.background,
          color: s.studio ? s.studioColor : s.color,
          color2: s.color2,
          lights: renderLightById(s.lightPreset)?.lights ?? null,
          groundShadow: s.groundShadow,
          studio: s.studio ? { color: s.studioColor, gloss: s.studioGloss } : null,
          samples: s.samples,
          format: "png",
          quality: 1,
          hideGrid: s.hideGrid,
          hideSkeleton: s.hideSkeleton,
          hideGizmos: s.hideGizmos,
          hideSelection: s.hideSelection,
          shadows: s.shadows || s.studio,
          ambientOcclusion: s.ambientOcclusion,
        },
        s,
        setRenderProgress,
        controller.signal,
        // La imagen se ve mientras se afina
        (png) => {
          closeRenderPreview();
          setRenderPreview({ url: URL.createObjectURL(new Blob([png as BlobPart], { type: "image/png" })), ...frame.css });
        },
      );
      closeRenderPreview();
      setRenderPreview({ url: URL.createObjectURL(new Blob([image.bytes as BlobPart], { type: "image/png" })), ...frame.css });
    } catch (e) {
      const cancelled = e instanceof DOMException && e.name === "AbortError";
      setStatusMessage(cancelled ? t("Render cancelado") : t("Error: {e}", { e: tBackend(String(e instanceof Error ? e.message : e)) }));
    } finally {
      renderAbort = undefined;
      setRenderProgress(undefined);
    }
  };

  /** Clips que se pueden renderizar: los de la línea de tiempo con claves y la mezcla activa */
  const renderableClips = createMemo(() => {
    const list = clips()
      .filter((c) => c.tracks.some((tr) => !tr.kind && !tr.muted && keyFrames(tr).length > 0))
      .map((c) => ({ id: c.id, name: c.name }));
    if (mixer().enabled && mixer().layers.length > 0) list.push({ id: "__mix__", name: t("Mezcla") });
    return list;
  });
  const renderAnimationInfo = () => ({ clips: renderableClips(), ready: autorigComplete() && renderableClips().length > 0 });

  /** Renderiza cada cuadro de un clip con GeppettoRay: un PNG por cuadro en la carpeta elegida */
  const handleRenderAnimation = async () => {
    const v = viewer();
    if (!v || renderProgress() !== undefined) return;
    const s = renderSettings();
    const list = renderableClips();
    const id = list.some((c) => c.id === s.animClip) ? s.animClip : list[0]?.id;
    const layout = renderLayout(s, v.getViewSize());
    const camera = layout.cameras[0];
    if (!id || !camera) return;
    const source = id === "__mix__" ? bakeMixer(mixer(), clips(), rigCtx(), t("Mezcla"), activeClip()?.fps ?? 24) : clips().find((c) => c.id === id);
    if (!source) return;
    // La misma pila de evaluación horneada que se exporta
    let baked: AnimationClip;
    if (animHeavyBusy) return;
    animHeavyBusy = true;
    try {
      [baked] = await busy(t("Horneando animaciones..."), () => bakeClipsAsync([source], rigBones(), rigSettings()));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      return;
    } finally {
      animHeavyBusy = false;
    }
    const [clip] = clipsForExport([baked], boneIndex());
    const keyed = clip.tracks.flatMap((tr) => [...tr.rotation, ...tr.translation].map((k) => k.frame));
    const first = Math.round(clip.start ?? Math.min(...keyed));
    const last = Math.round(clip.end ?? Math.max(...keyed));
    if (!Number.isFinite(first) || !Number.isFinite(last) || last < first) {
      setStatusMessage(t("La animación no tiene claves"));
      return;
    }
    const chosen = await open({ directory: true, title: t("Carpeta para los cuadros"), defaultPath: renderDir() || undefined });
    if (typeof chosen !== "string") return;
    setRenderDir(chosen);
    const base = (fileName() ?? "render").replace(/\.[^.]+$/, "");
    const name = `${base}_${source.name}`.replace(/[^\p{L}\p{N}_-]+/gu, "_");
    // Un MP4 pide medidas pares
    const size = renderPixels(s, v.getViewSize());
    const width = s.animVideo ? size.width & ~1 : size.width;
    const height = s.animVideo ? size.height & ~1 : size.height;
    const controller = new AbortController();
    renderAbort = controller;
    setRenderProgress(0);
    const pose = v.getCameraPose();
    if (camera.direction) v.setRenderCamera(camera.direction, width / height, cameraZoom(s, camera.id));
    const liveFrame = v.getRenderFrameRect(width / height, renderHost);
    try {
      const view = v.getRayView();
      const lights = renderLightById(s.lightPreset)?.lights ?? null;
      if (lights) view.lights = lights;
      const hdri = s.rayHdri ? { path: s.rayHdri, intensity: s.rayHdriIntensity, rotationDeg: s.rayHdriRotation } : undefined;
      const result = await renderRayAnimation(
        invoke as never,
        view,
        {
          width,
          height,
          background: s.studio ? "color" : s.background,
          color: s.studio ? s.studioColor : s.color,
          color2: s.color2,
          lights,
          groundShadow: s.groundShadow,
          studio: s.studio ? { color: s.studioColor, gloss: s.studioGloss } : null,
          samples: s.samples,
          format: "png",
          quality: 1,
          hideGrid: s.hideGrid,
          hideSkeleton: s.hideSkeleton,
          hideGizmos: s.hideGizmos,
          hideSelection: s.hideSelection,
          shadows: s.shadows || s.studio,
          ambientOcclusion: s.ambientOcclusion,
        },
        { samples: s.raySamples, denoise: s.rayDenoise, exposure: s.rayExposure, hdri },
        {
          clips: [clip],
          clip: 0,
          firstFrame: first,
          lastFrame: last,
          fps: baked.fps,
          dir: chosen,
          name,
          shutter: s.animBlur ? 0.5 : 0,
          motionSamples: s.animBlur ? 8 : 1,
          resume: s.animResume,
          video: s.animVideo,
          nonDeforming: rigBones().flatMap((b, i) => (boneProps(rigSettings(), b.name).deform ? [] : [i])),
          useRetopology: exportUseRetopology() && quadMeshLoaded(),
        },
        (p) => {
          setRenderProgress(p.fraction);
          setRenderDetail(
            t("Cuadro {frame} de {frames} · pasada {pass} de {passes}{eta}", {
              frame: p.frame,
              frames: p.frames,
              pass: p.pass,
              passes: p.passes,
              eta: p.etaSecs > 0 ? t(" · faltan {time}", { time: formatEta(p.etaSecs) }) : "",
            }),
          );
        },
        controller.signal,
        (png) => {
          closeRenderPreview();
          setRenderPreview({ url: URL.createObjectURL(new Blob([png as BlobPart], { type: "image/png" })), ...liveFrame.css });
        },
      );
      const done = result.video
        ? t("Animación guardada: {n} cuadros y {video}", { n: result.frames, video: result.video.split("/").pop() ?? "" })
        : t("{n} cuadros guardados en {dir}", { n: result.frames, dir: chosen });
      setStatusMessage(result.note ? `${done}. ${tBackend(result.note)}` : done);
    } catch (e) {
      const cancelled = e instanceof DOMException && e.name === "AbortError";
      setStatusMessage(
        cancelled ? t("Render cancelado: los cuadros hechos quedaron en {dir}", { dir: chosen }) : t("Error: {e}", { e: tBackend(String(e instanceof Error ? e.message : e)) }),
      );
    } finally {
      v.restoreCameraPose(pose);
      closeRenderPreview();
      renderAbort = undefined;
      setRenderProgress(undefined);
      setRenderDetail(undefined);
    }
  };

  const handleRender = async () => {
    const v = viewer();
    if (!v || renderProgress() !== undefined) return;
    const s = renderSettings();
    const layout = renderLayout(s, v.getViewSize());
    if (layout.cameras.length === 0) return;
    const ext = s.format === "jpeg" ? "jpg" : s.format;
    const base = (fileName() ?? "render").replace(/\.[^.]+$/, "");
    const dir = renderDir();
    const selected = await save({
      title: t("Guardar render"),
      defaultPath: dir ? `${dir}/${base}.${ext}` : `${base}.${ext}`,
      filters: [{ name: t("Imagen"), extensions: [ext] }],
    });
    if (!selected) return;
    const path = /\.[^./]+$/.test(selected) ? selected : `${selected}.${ext}`;
    setRenderDir(path.slice(0, Math.max(0, path.lastIndexOf("/"))));
    const stem = path.replace(/\.[^./]+$/, "");
    const controller = new AbortController();
    renderAbort = controller;
    setRenderProgress(0);
    const pose = v.getCameraPose();
    const saved: string[] = [];
    // El archivo viaja como cuerpo crudo (sin JSON): las imágenes grandes pesan megas
    const write = (image: StillImage, to: string) => writeBytes(to, image.bytes);
    try {
      const cells: SheetCell[] = [];
      let size = 0;
      // Dónde se muestra la imagen mientras GeppettoRay la afina
      const liveFrame = v.getRenderFrameRect(layout.cell.width / layout.cell.height, renderHost);
      const count = layout.cameras.length;
      for (let i = 0; i < count; i++) {
        const camera = layout.cameras[i];
        if (camera.direction) v.setRenderCamera(camera.direction, layout.cell.width / layout.cell.height, cameraZoom(s, camera.id));
        else v.restoreCameraPose(pose);
        const image = await renderImage(
          v,
          {
            width: layout.cell.width,
            height: layout.cell.height,
            background: s.studio ? "color" : s.background,
            color: s.studio ? s.studioColor : s.color,
            color2: s.color2,
            lights: renderLightById(s.lightPreset)?.lights ?? null,
            groundShadow: s.groundShadow,
            studio: s.studio ? { color: s.studioColor, gloss: s.studioGloss } : null,
            samples: s.samples,
            // En la hoja las celdas van sin pérdida y el formato es el de la hoja
            format: layout.sheet ? "png" : s.format,
            quality: s.quality / 100,
            hideGrid: s.hideGrid,
            hideSkeleton: s.hideSkeleton,
            hideGizmos: s.hideGizmos,
            hideSelection: s.hideSelection,
            shadows: s.shadows || s.studio,
            ambientOcclusion: s.ambientOcclusion,
          },
          s,
          (fraction) => setRenderProgress((i + fraction) / count),
          controller.signal,
          (png) => {
            closeRenderPreview();
            setRenderPreview({ url: URL.createObjectURL(new Blob([png as BlobPart], { type: "image/png" })), ...liveFrame.css });
          },
        );
        if (layout.sheet) {
          cells.push({ image, label: camera.label() });
        } else {
          const to = count === 1 ? path : `${stem}_${cameraFileSuffix(camera)}.${ext}`;
          size = await write(image, to);
          saved.push(to);
        }
      }
      let last = saved[saved.length - 1] ?? path;
      let info = { w: layout.cell.width, h: layout.cell.height };
      if (layout.sheet) {
        const sheet = await composeSheet(cells, {
          cols: layout.cols,
          rows: layout.rows,
          cellWidth: layout.cell.width,
          cellHeight: layout.cell.height,
          background: s.background,
          color: s.color,
          format: s.format,
          quality: s.quality / 100,
          labels: s.sheetLabels,
        });
        size = await write(sheet, path);
        last = path;
        info = { w: sheet.width, h: sheet.height };
      }
      setStatusMessage(
        saved.length > 1
          ? t("{n} renders guardados en {dir}", { n: saved.length, dir: last.slice(0, Math.max(0, last.lastIndexOf("/"))) })
          : t("Render guardado: {name} ({w} × {h}, {size})", { name: last.split("/").pop() ?? "", w: info.w, h: info.h, size: formatBytes(size) }),
      );
    } catch (e) {
      const cancelled = e instanceof DOMException && e.name === "AbortError";
      setStatusMessage(cancelled ? t("Render cancelado") : t("Error: {e}", { e: tBackend(String(e instanceof Error ? e.message : e)) }));
    } finally {
      v.restoreCameraPose(pose);
      if (s.engine === "geppettoray") closeRenderPreview();
      renderAbort = undefined;
      setRenderProgress(undefined);
    }
  };

  // ── Orientación ──
  // El backend aplica la transformación a malla, quads, esqueleto y rig;
  // deshacer es aplicar la inversa

  /** Planos candidatos y centro de masa de la malla actual */
  const loadPlacementInfo = async () => {
    const info = await busy(t("Buscando planos de apoyo..."), () => invoke<PlacementInfo>("get_placement_info"));
    setFloorCandidates(info.candidates);
    setCenterOfMass(new THREE.Vector3(...info.center_of_mass));
    return info;
  };

  /** Relee del backend todo lo que se movió */
  const refreshAfterPlacement = async (skeletonReset: boolean) => {
    setMeshData(await fetchMeshData());
    if (quadMeshLoaded()) setQuadMeshData(decodeMesh(await invoke<ArrayBuffer>("get_quad_mesh_data")));
    // Mismos pesos por vértice, pero el visor rehace su malla de colores sobre la nueva
    const weights = weightsData();
    if (weights) setWeightsData({ ...weights });
    if (skeletonReset) {
      setSkeletonData(tauriSkeletonToViewer(await invoke<TauriSkeletonData>("get_skeleton_data")));
      setSkeletonTransform({ ...defaultTransform });
    }
    setCenterOfMass(undefined);
    setFloorCandidates([]);
  };

  const sendPlacement = async (matrix: THREE.Matrix4) => {
    const result = await invoke<{ skeleton_reset: boolean }>("apply_placement", { matrix: matrix.elements });
    // El punto elegido con un clic viaja con el modelo
    setPivotChoice((c) => {
      const move = (p: PivotChoice): PivotChoice =>
        p.point ? { ...p, point: new THREE.Vector3(...p.point).applyMatrix4(matrix).toArray() as [number, number, number] } : p;
      return { spin: move(c.spin), move: move(c.move) };
    });
    await refreshAfterPlacement(result.skeleton_reset);
  };

  /** Centro de masa solo si algún pivote lo pide (se recalcula tras cada cambio de la malla) */
  createEffect(() => {
    const wantsMass = pivotChoice().spin.mode === "mass" || pivotChoice().move.mode === "mass";
    if (!wantsMass || !meshData() || centerOfMass()) return;
    invoke<PlacementInfo>("get_placement_info")
      .then((info) => setCenterOfMass(new THREE.Vector3(...info.center_of_mass)))
      .catch((e) => setStatusMessage(t("No se pudo calcular el centro de masa: {e}", { e: tBackend(String(e)) })));
  });

  const objectPivots = createMemo(() => {
    const data = meshData();
    if (!data) return { spin: null, move: null };
    const choice = pivotChoice();
    return {
      spin: pivotPosition(data.positions, choice.spin, centerOfMass()),
      move: pivotPosition(data.positions, choice.move, centerOfMass()),
    };
  });

  /** Posición actual de la referencia al mover (ejes que se muestran, unidades de la escena) */
  const moveReference = createMemo((): [number, number, number] | undefined => {
    const data = meshData();
    if (!data) return undefined;
    const custom = objectPivots().move;
    if (custom) return toView(custom);
    const box = boundsAfter(data.positions);
    const c = box.getCenter(new THREE.Vector3());
    return toView([c.x, box.min.y, c.z]);
  });

  /**
   * Alinear el escaneo desde Diseñar: la matriz viene en coordenadas del CAD.
   * El escaneo pasa a ser el objeto activo (la orientación se aplica al
   * activo, con su deshacer, y mueve también quads, esqueleto y rig)
   */
  const alignScan = async (matrix: Mat4, description: string) => {
    const id = scanObjectId();
    if (id === undefined) throw new Error(t("No hay escaneo"));
    if (id !== activeObjectId()) await activateObject(id);
    if (id !== activeObjectId()) throw new Error(t("No se pudo elegir el escaneo"));
    const mm = await invoke<number>("cad_mm_per_unit");
    await applyPlacement(new THREE.Matrix4().fromArray(toSceneMatrix(matrix, mm)), description);
  };

  /** Lleva a Preparar → Reparar con el escaneo activo (una malla con fallas no sirve en el diseño) */
  const repairScan = async () => {
    const id = scanObjectId();
    if (id !== undefined && id !== activeObjectId()) await activateObject(id);
    pipeline.setActiveStep("repair");
  };

  const applyPlacement = async (matrix: THREE.Matrix4 | null, description: string) => {
    if (!matrix) return false;
    try {
      await history.execute(description, { kind: "placement", data: { matrix: matrix.toArray() } });
      setStatusMessage(description);
      return true;
    } catch (e) {
      console.error("Placement error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      return false;
    }
  };

  const handlePlacementMode = async (mode: PlacementMode | undefined) => {
    if (mode === "floor") {
      try {
        await loadPlacementInfo();
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        return;
      }
    }
    setPlacementMode(mode);
  };

  /** Normal de la zona bajo el clic (radio: 3 % de la diagonal) */
  const surfaceNormal = (pick: Extract<PlacementPick, { kind: "surface" }>, positions: Float32Array) => {
    const data = meshData()!;
    const radius = 0.03 * boundsAfter(positions).getSize(new THREE.Vector3()).length();
    return zoneNormal(positions, data.indices, new THREE.Vector3(...pick.point), radius) ?? new THREE.Vector3(...pick.normal);
  };

  // ── Articular: franjas ──
  const runBand = async <T,>(task: () => Promise<T>): Promise<T | undefined> => {
    setBandBusy(true);
    try {
      return await task();
    } catch (e) {
      setStatusMessage(tBackend(String(e)));
      return undefined;
    } finally {
      setBandBusy(false);
    }
  };
  const replaceBand = (index: number, view: BandView) => setBands((list) => list.map((b, k) => (k === index ? { ...b, view, bend: undefined } : b)));
  /** Holgura y pared de la impresora y el material elegidos */
  const jointFit = () => {
    const fab = fabInfo();
    return { clearance: fab?.normal ?? 0.3, minWall: Math.max(fab?.min_wall ?? 1.6, 1.2) };
  };
  const addBandAt = async (point: BandV3, normal: BandV3) => {
    const view = await runBand(() => suggestBand(point, normal));
    if (!view) return;
    // Lo mismo que la última, para no elegirlo de nuevo en cada articulación
    const mech = bands()[bands().length - 1]?.mech ?? DEFAULT_MECHANISM;
    setBands((list) => [...list, { view, mech: { ...mech } }]);
    setBandSelected(bands().length - 1);
  };
  const handleApplyJoints = async () => {
    if (
      subdivideResult() &&
      !(await confirmAction({
        title: t("Aplicar articulaciones"),
        message: t("El modelo ya está cortado en piezas. Al aplicar las articulaciones esas piezas se reemplazan por las nuevas."),
        confirmLabel: t("Aplicar y reemplazar"),
        danger: true,
      }))
    )
      return;
    const { clearance, minWall } = jointFit();
    await undoable(async (done) => {
      const result = await runBand(() => busy(t("Armando las articulaciones..."), () => applyJoints(bands(), clearance, minWall, articInPlace())));
      if (!result) return;
      done(t("Aplicar articulaciones"));
      setSubdivideResult(result);
      setJointsReport(undefined);
      setPlateResult(undefined);
      setPlatePreview(undefined);
      setPiecesViewOn(true);
      // Ya armada es una sola pieza: no hay piezas sueltas que mover ni hoja de armado
      setArticApplied(!result.in_place);
      setArticTest(null);
      setArticLinks(bands().map((b) => (b.bone !== undefined && b.childBone !== undefined ? { bone: b.bone, childBone: b.childBone } : null)));
      const notes = result.notes.map((n) => tBackend(n)).join(" · ");
      const summary = result.in_place ? t("Figura lista para imprimir ya armada: lamínala sin soportes") : t("Articulaciones listas: {n} piezas", { n: result.piece_count });
      setStatusMessage(notes ? `${summary} · ${notes}` : summary);
    });
  };
  // ── Ladrillos (PLAN_LADRILLOS): el objeto como modelo armable ──
  const bricksProps = (): BricksPanelProps => ({
    confirm: confirmAction,
    hasPieces: !!subdivideResult(),
    resin: isResinId(printPrep().slicer?.printer),
    calTarget: activeCalTarget(resolveSlicerTarget(slicerInfo(), printPrep().slicer)),
    onStatus: setStatusMessage,
    onOpenTab: openPrintEditor,
    // Retocar una pieza: su pestaña de diseño queda activa y se pasa a Diseñar
    openInDesign: async (tab) => {
      await cad.changeTabs("cad_tab_activate", { id: tab });
      pipeline.setActiveStep("design");
    },
    // Las piezas nuevas reemplazan a las de Fabricar, como al aplicar articulaciones
    applyPieces: (description, label, task) =>
      undoable(async (done) => {
        try {
          const result = await busy(label, task);
          if (!result) return false;
          done(description);
          setSubdivideResult(result);
          setJointsReport(undefined);
          setPlateResult(undefined);
          setPlatePreview(undefined);
          setArticApplied(false);
          setArticTest(null);
          return true;
        } catch (e) {
          setStatusMessage(tBackend(String(e)));
          return false;
        }
      }),
  });
  /** La vista previa de ladrillos se ve solo con su pestaña abierta */
  const bricksVisible = () => printEditorVisible() && printEditorTab() === "bricks" && !!bricksView();
  const articulateProps = (): ArticulatePanelProps => ({
    bands: bands(),
    selected: bandSelected(),
    picking: placementMode() === "band",
    busy: bandBusy(),
    mode: bandMode(),
    onAdd: () => setPlacementMode("band"),
    onCancelPick: () => setPlacementMode(undefined),
    onSelect: setBandSelected,
    onRemove: (index) => {
      setBands((list) => list.filter((_, k) => k !== index));
      const sel = bandSelected();
      setBandSelected(sel === null || bands().length === 0 ? null : sel > index ? sel - 1 : sel === index ? null : sel);
    },
    onWidth: async (index, width_mm) => {
      const view = await runBand(() => previewBand({ ...bands()[index].view.band, width_mm }));
      if (view) replaceBand(index, view);
    },
    onStraighten: async (index) => {
      const view = await runBand(() => straightenBand(bands()[index].view.band));
      if (view) replaceBand(index, view);
    },
    onMode: setBandMode,
    onMechanism: (index, mech) => setBands((list) => list.map((b, k) => (k === index ? { ...b, mech, bend: undefined } : b))),
    onMeasure: async (index) => {
      const item = bands()[index];
      if (!item) return;
      const { clearance, minWall } = jointFit();
      const bend = await runBand(() => busy(t("Midiendo cuánto dobla..."), () => measureBend(item, clearance, minWall)));
      if (bend) setBands((list) => list.map((b, k) => (k === index && b === item ? { ...b, bend } : b)));
    },
    onApply: handleApplyJoints,
    inPlace: articInPlace(),
    onInPlace: setArticInPlace,
    onPropose: skeletonData()?.bones.length ? () => void proposeFromSkeleton() : undefined,
    onAssemblySheet: articApplied() ? () => void saveAssemblySheet() : undefined,
    test: {
      poses: articPoses().map((p) => ({ id: p.id, name: p.name })),
      onPose: applyArticPose,
      available: articApplied(),
      on: !!articTest(),
      joints: articTest()?.rig.joints.map((j) => j.kind) ?? [],
      joint: articJoint(),
      hits: articHits(),
      onStart: () => void startArticTest(),
      onStop: () => setArticTest(null),
      onJoint: setArticJoint,
      onReset: () => {
        setArticTurns((list) => list.map(() => new THREE.Quaternion()));
        setArticColliding(new Set<number>());
        setArticHits(null);
      },
    },
  });
  const handleBandMoved = async (index: number, center: BandV3, normal: BandV3) => {
    const old = bands()[index]?.view;
    if (!old) return;
    // El punto que elige la parte se mueve con la franja
    const d: BandV3 = [center[0] - old.band.center[0], center[1] - old.band.center[1], center[2] - old.band.center[2]];
    const pick: BandV3 = [old.band.pick[0] + d[0], old.band.pick[1] + d[1], old.band.pick[2] + d[2]];
    const view = await runBand(() => previewBand({ ...old.band, center, normal, pick }));
    if (view) replaceBand(index, view);
  };
  /** Las franjas se ven solo con la pestaña Articular abierta (y no mientras se prueba el movimiento) */
  const bandsVisible = () => printEditorVisible() && printEditorTab() === "articulate" && !articTest();

  // ── Probar el movimiento ──
  const articMatrices = createMemo(() => {
    const test = articTest();
    return test ? poseMatrices(test.rig, articTurns()) : [];
  });
  const startArticTest = async () => {
    const loaded = await runBand(async () => {
      const rig = await invoke<RigView>("articulated_rig");
      const pieces = decodeRigMesh(await invoke<ArrayBuffer>("articulated_rig_mesh"));
      return { rig, pieces };
    });
    if (!loaded) return;
    setPiecesViewOn(false);
    setArticTurns(loaded.rig.joints.map(() => new THREE.Quaternion()));
    setArticColliding(new Set<number>());
    setArticHits(null);
    setArticJoint(loaded.rig.joints.length ? 0 : null);
    setArticTest(loaded);
  };
  let poseCheck = 0;
  const checkArticPose = async () => {
    const test = articTest();
    if (!test) return;
    const mine = ++poseCheck;
    const pairs = await runBand(() => invoke<[number, number][]>("articulated_check_pose", { transforms: articMatrices().map((m) => Array.from(m.elements)) }));
    if (!pairs || mine !== poseCheck) return;
    setArticColliding(new Set(pairs.flat()));
    const name = (i: number) => tBackend(test.rig.labels[i] ?? "");
    setArticHits(pairs.length ? pairs.map(([a, b]) => t("{a} con {b}", { a: name(a), b: name(b) })).join(" · ") : null);
  };
  const handleArticRotate = (joint: number, q: [number, number, number, number], done: boolean) => {
    const test = articTest();
    if (!test) return;
    const turn = turnFromGizmo(test.rig, joint, articMatrices(), q);
    setArticTurns((list) => list.map((old, k) => (k === joint ? turn : old)));
    if (done) void checkArticPose();
  };
  /** Hoja de armado: los pasos para encajar las piezas numeradas, en un HTML para imprimir o mirar */
  const saveAssemblySheet = async () => {
    const rig = await runBand(() => invoke<RigView>("articulated_rig"));
    if (!rig) return;
    const path = await save({ title: t("Guardar la hoja de armado"), defaultPath: "armado.html", filters: [{ name: "HTML", extensions: ["html"] }] });
    if (!path) return;
    const esc = (x: string) => x.replace(/&/g, "&amp;").replace(/</g, "&lt;");
    const name = (i: number) => esc(tBackend(rig.labels[i] ?? String(i + 1)));
    const steps = rig.joints.map((j) => {
      const [child, parent] = [name(j.child), name(j.parent)];
      switch (j.kind) {
        case "hinge": {
          const pin = (j.pins ?? []).map(name).join(", ");
          return pin
            ? t("Pon la lengüeta de «{child}» entre las dos mejillas de «{parent}» y pasa «{pin}» por los agujeros (sirve también un trozo de filamento de 1,75 mm).", { child, parent, pin })
            : t("Pon la lengüeta de «{child}» entre las dos mejillas de «{parent}» y pasa un pasador por los agujeros.", { child, parent });
        }
        case "swivel":
          return t("Empuja el eje de «{child}» en el agujero de «{parent}» hasta que la cabeza pase y quede girando.", { child, parent });
        default:
          return t("Empuja la bola de «{child}» en la copa de «{parent}» hasta que entre con un clic.", { child, parent });
      }
    });
    const html = `<!doctype html><html lang="${esc(locale())}"><head><meta charset="utf-8"><title>${esc(t("Hoja de armado"))}</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:720px;margin:2rem auto;padding:0 1rem;color:#222}h1{font-size:1.5rem}li{margin:.6rem 0}.pieces{columns:2;font-size:.95rem;color:#444}</style></head><body>
<h1>${esc(t("Hoja de armado"))}</h1>
<p>${esc(t("Cada pieza lleva un número. Arma en este orden; si una unión entra muy dura, lija un poco la bola o el eje."))}</p>
<h2>${esc(t("Piezas"))}</h2><ul class="pieces">${rig.labels.map((_, i) => `<li>${name(i)}</li>`).join("")}</ul>
<h2>${esc(t("Pasos"))}</h2><ol>${steps.map((s) => `<li>${s}</li>`).join("")}</ol></body></html>`;
    await runBand(() => invoke("write_text_file", { path, contents: html }));
    setStatusMessage(t("Hoja de armado guardada"));
  };
  /** Esqueleto como lo entienden las poses */
  const skeletonBones = (): SkeletonBone[] | undefined => skeletonData()?.bones.map((b) => ({ name: b.name, position: b.position, parent: b.parent }));
  const articPoses = createMemo(() => {
    const bones = skeletonBones();
    const body = bones && articLinks().some((l) => l) ? analyzeBody(bones) : null;
    return body ? availablePoses(body) : [];
  });
  const applyArticPose = (id: string) => {
    const test = articTest();
    const bones = skeletonBones();
    const body = bones ? analyzeBody(bones) : null;
    if (!test || !bones || !body) return;
    const { rotations } = generatePose(body, id as Parameters<typeof generatePose>[1]);
    setArticTurns(poseTurns(test.rig.joints, articLinks(), bones, rotations, test.rig.labels.length));
    void checkArticPose();
  };
  /** Franjas propuestas en cada articulación del esqueleto (las que se pueden cortar y tienen grosor) */
  const proposeFromSkeleton = async () => {
    const bones = skeletonBones();
    if (!bones) return;
    const candidates = proposeJoints(bones);
    if (candidates.length === 0) {
      setStatusMessage(t("No encontré patas, brazos ni cola en el esqueleto."));
      return;
    }
    const views = await runBand(() =>
      busy(t("Buscando dónde van las articulaciones..."), () =>
        invoke<(BandView | null)[]>("articulated_propose", { candidates: candidates.map((c) => ({ from: c.from, to: c.to, starts: c.starts })) }),
      ),
    );
    if (!views) return;
    const existing = bands();
    const near = (a: BandV3, b: BandV3, d: number) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]) < d;
    const added: BandItem[] = [];
    let skipped = 0;
    views.forEach((view, i) => {
      const c = candidates[i];
      // Sin cortar, sin lugar para el mecanismo o encima de una franja que ya está: afuera
      // Encima de otra = a menos de un cuarto del largo del hueso (en unidades de la escena)
      const bone = Math.hypot(c.to[0] - c.from[0], c.to[1] - c.from[1], c.to[2] - c.from[2]);
      if (!view || view.issue || maxMechanismMm(view) < 3 || existing.some((b) => near(b.view.band.center, view.band.center, 0.25 * bone))) {
        skipped++;
        return;
      }
      const hinge_turn_deg = c.hingeAxis ? Math.round(hingeTurnDeg(view.band.normal, c.hingeAxis)) : 0;
      added.push({ view, mech: { ...DEFAULT_MECHANISM, kind: c.kind, hinge_turn_deg }, bone: c.bone, childBone: c.childBone });
    });
    setBands([...existing, ...added]);
    if (added.length) setBandSelected(existing.length);
    setStatusMessage(
      skipped
        ? t("Propuse {n} articulaciones; {m} quedaron afuera (muy delgadas o no se pudieron cortar).", { n: added.length, m: skipped })
        : t("Propuse {n} articulaciones.", { n: added.length }),
    );
  };
  const articulatedView = () => {
    const test = articTest();
    if (!test || !printEditorVisible() || printEditorTab() !== "articulate") return undefined;
    const matrices = articMatrices();
    const joint = articJoint();
    const gizmo = joint !== null && test.rig.joints[joint] ? { joint, kind: test.rig.joints[joint].kind, ...gizmoPlacement(test.rig, articTurns(), joint, matrices) } : null;
    return { pieces: test.pieces, matrices: matrices.map((m) => m.elements), colliding: articColliding(), gizmo };
  };

  const handlePlacementPick = async (pick: PlacementPick) => {
    const data = meshData();
    const mode = placementMode();
    if (!data || !mode) return;
    setPlacementMode(undefined);
    const positions = data.positions;
    if (mode === "floor") {
      const normal =
        pick.kind === "candidate"
          ? new THREE.Vector3(...floorCandidates()[pick.index].normal)
          : surfaceNormal(pick, positions);
      await applyPlacement(floorMatrix(positions, normal), t("Piso elegido: modelo apoyado en la grilla"));
    } else if (pick.kind === "surface" && mode === "front") {
      const matrix = frontMatrix(positions, surfaceNormal(pick, positions));
      if (!matrix) {
        setStatusMessage(t("Esa cara mira hacia arriba o abajo: elige una lateral"));
        return;
      }
      await applyPlacement(matrix, t("Frente elegido: el modelo mira hacia −Y (vista frontal)"));
    } else if (pick.kind === "surface" && (mode === "pivotSpin" || mode === "pivotMove")) {
      const kind = mode === "pivotSpin" ? "spin" : "move";
      setPivotChoice((c) => ({ ...c, [kind]: { mode: "point", point: pick.point } }));
    } else if (pick.kind === "surface" && mode === "band") {
      await addBandAt(pick.point, pick.normal);
    } else if (pick.kind === "surface" && mode === "point") {
      await applyPlacement(originMatrix(positions, "point", undefined, new THREE.Vector3(...pick.point)), t("Origen en el punto elegido"));
    }
  };

  /** Giro en torno a un eje como se muestra (Z arriba) */
  const handleRotate = (axis: Axis, degrees: number) => {
    const data = meshData();
    const { axis: inner, sign } = VIEW_AXES[axis];
    const pivot = objectPivots().spin;
    if (data) applyPlacement(rotationMatrix(data.positions, inner, sign * degrees, pivot ? new THREE.Vector3(...pivot) : undefined), t("Giro de {degrees}° en {axis}", { degrees, axis: axis.toUpperCase() }));
  };

  const handleMirror = (axis: Axis) => {
    const data = meshData();
    const pivot = objectPivots().spin;
    if (data) applyPlacement(mirrorMatrix(data.positions, VIEW_AXES[axis].axis, pivot ? new THREE.Vector3(...pivot) : undefined), t("Espejado en {axis}", { axis: axis.toUpperCase() }));
  };

  const handleScaleModel = (factor: number, description: string) => {
    const data = meshData();
    const pivot = objectPivots().spin;
    if (data && factor > 0 && factor !== 1) applyPlacement(scaleMatrix(data.positions, factor, pivot ? new THREE.Vector3(...pivot) : undefined), description);
  };

  /** Traslación en los ejes que se muestran (Z arriba) */
  const handleMoveModel = (offset: [number, number, number]) => {
    const u = gridUnits();
    const shown = offset.map((v) => Number((v * (u.metersPerUnit / u.unitMeters)).toPrecision(5)));
    applyPlacement(translationMatrix(fromView(offset)), t("Mover {amount} {unit}", { amount: shown.join(", "), unit: u.unitLabel }));
  };

  const handleDrop = () => {
    const data = meshData();
    if (data) applyPlacement(dropMatrix(data.positions), t("Modelo apoyado en el piso"));
  };

  const ORIGIN_LABELS: Record<OriginMode, string> = {
    base: "centro de la base",
    box: "centro de la caja",
    mass: "centro de masa",
    point: "punto elegido",
  };

  const handleOrigin = async (mode: OriginMode) => {
    const data = meshData();
    if (!data) return;
    if (mode === "point") {
      setPlacementMode("point");
      return;
    }
    let com: THREE.Vector3 | undefined;
    if (mode === "mass") {
      try {
        com = centerOfMass() ?? new THREE.Vector3(...(await loadPlacementInfo()).center_of_mass);
      } catch (e) {
        console.error("Center of mass error:", e);
        setStatusMessage(t("No se pudo calcular el centro de masa: {e}", { e: tBackend(String(e)) }));
        return;
      }
    }
    await applyPlacement(originMatrix(data.positions, mode, com), t("Origen en el {what}", { what: t(ORIGIN_LABELS[mode]) }));
  };

  const handleUvUnwrap = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setProgress({ value: 0, label: t("Desplegando...") });
        setStatusMessage(t("Desplegando UV y horneando texturas..."));
        const onProgress = new Channel<Progress>();
        onProgress.onmessage = (msg) => setProgress({ value: msg.percent, label: tBackend(msg.message) });
        const config = uvConfig();
        const info = await invoke<UvInfo>("run_uv_unwrap", {
          config: {
            texture_size: config.textureSize,
            padding: config.padding,
            max_angle: config.maxAngle,
            // Proyectos viejos no guardaban la distribución
            layout: config.layout ?? "paintable",
            by_parts: config.byParts === true && autorigComplete(),
          },
          onProgress,
        });
        done(t("Desplegar UV"));
        setProgress({ value: 100, label: t("Cargando en el visor...") });
        await refreshSkin();
        setUvPreview("texture");
        setShowQuadMesh(true);
        setExportUseRetopology(true);
        pipeline.markCompleted("uv");
        setStatusMessage(
          (info.texture_size > 0
            ? t("UV desplegadas: {charts} islas, estiramiento {stretch}, texturas de {size} px", { charts: info.num_charts ?? 0, stretch: info.stretch?.toFixed(3) ?? "--", size: info.texture_size })
            : t("UV desplegadas: {charts} islas, estiramiento {stretch}", { charts: info.num_charts ?? 0, stretch: info.stretch?.toFixed(3) ?? "--" }))
        );
      } catch (e) {
        console.error("UV unwrap error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
        setProgress(undefined);
      }
    });

  /** Despliega la malla original (sin retopología): la escena pasa a tener
   *  UV nuevas y texturas horneadas; el rig la sigue, como al reparar */
  const handleUvUnwrapOriginal = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setProgress({ value: 0, label: t("Desplegando...") });
        setStatusMessage(t("Desplegando UV de la malla original..."));
        const onProgress = new Channel<Progress>();
        onProgress.onmessage = (msg) => setProgress({ value: msg.percent, label: tBackend(msg.message) });
        const config = uvConfig();
        const result = await invoke<{ uv: UvInfo; mesh_info: MeshInfo; rig_kept: boolean }>("unwrap_original_mesh", {
          config: {
            texture_size: config.textureSize,
            padding: config.padding,
            max_angle: config.maxAngle,
            // Proyectos viejos no guardaban la distribución
            layout: config.layout ?? "paintable",
            by_parts: config.byParts === true && autorigComplete(),
          },
          onProgress,
        });
        done(t("Desplegar UV del original"));
        setCanUndoUnwrap(true);
        // Deshacer la reparación de antes descartaría el desplegado
        setCanUndoRepair(false);
        setDiagnostics(undefined);
        setRepairResult(undefined);
        dropWeights();
        clearQuadMesh();
        setProgress({ value: 100, label: t("Cargando en el visor...") });
        setMeshData(await fetchMeshData());
        setMeshInfo({ vertices: result.mesh_info.num_vertices, faces: result.mesh_info.num_faces, format: meshInfo().format });
        if (result.rig_kept) await keepRig();
        pipeline.markCompleted("uv");
        setStatusMessage(
          (result.uv.texture_size > 0
            ? t("UV desplegadas: {charts} islas, estiramiento {stretch}, texturas de {size} px", { charts: result.uv.num_charts ?? 0, stretch: result.uv.stretch?.toFixed(3) ?? "--", size: result.uv.texture_size })
            : t("UV desplegadas: {charts} islas, estiramiento {stretch}", { charts: result.uv.num_charts ?? 0, stretch: result.uv.stretch?.toFixed(3) ?? "--" }))
        );
      } catch (e) {
        console.error("UV unwrap original error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
        setProgress(undefined);
      }
    });

  const handleUvUndoOriginal = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        const info = await busy(t("Volviendo a la malla anterior..."), () =>
          invoke<MeshInfo & { rig_kept: boolean }>("undo_unwrap_original")
        );
        done(t("Deshacer desplegado del original"));
        setCanUndoUnwrap(false);
        dropWeights();
        clearQuadMesh();
        setMeshData(await fetchMeshData());
        setMeshInfo({ vertices: info.num_vertices, faces: info.num_faces, format: meshInfo().format });
        if (info.rig_kept) await keepRig();
        setStatusMessage(t("Desplegado deshecho"));
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
      }
    });

  const handleUvRestore = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        await invoke<UvInfo>("restore_transferred_uvs");
        done(t("Volver a las UV trasladadas"));
        await refreshSkin();
        setStatusMessage(t("UV trasladadas del modelo original"));
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
      }
    });

  const handleRetopology = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setProgress({ value: 0, label: t("Preparando retopologia...") });
        setStatusMessage(t("Ejecutando QuadriFlow..."));

        const config = retopologyConfig();

        const onProgress = new Channel<Progress>();
        onProgress.onmessage = (msg) => {
          setProgress({ value: msg.percent, label: tBackend(msg.message) });
        };

        const info = await invoke<TauriQuadMeshInfo>("run_retopology", {
          config: {
            target_quads: config.targetQuads,
            preserve_sharp: config.preserveSharp,
            sharp_angle: config.sharpAngle,
            smooth_iterations: config.smoothIterations,
            rebuild: config.rebuild,
            curvature_alignment: config.curvatureAlignment,
            adaptive_density: config.adaptiveDensity,
            symmetry: config.symmetry,
            follow_seams: config.followSeams,
            per_object: config.perObject !== false,
          },
          onProgress,
        });
        done(t("Retopología"));

        setQuadMeshInfo({ vertices: info.num_vertices, quads: info.num_quads });
        setQuadQuality(info.quality);
        setQuadObjects(info.objects ?? []);
        setHiddenQuadObjects([]);

        setProgress({ value: 100, label: t("Cargando en el visor...") });
        const quadData = decodeMesh(await invoke<ArrayBuffer>("get_quad_mesh_data"));
        setQuadMeshData(quadData);
        // Las etapas siguientes usan la malla nueva; el rig la sigue con los
        // pesos trasladados (el esqueleto y las animaciones no cambian)
        if (info.rig_kept) await reloadWeights();
        else dropWeights();
        setActiveQuad(true);
        await refreshSkin();
        setQuadMeshLoaded(true);
        setShowQuadMesh(true);
        // Lo último que se ve en el visor es lo que se exporta
        setExportUseRetopology(true);

        setIsProcessing(false);
        setProgress(undefined);
        const uvNote =
          info.uv_seam_faces === null
            ? ""
            : t(" · UV trasladadas ({n} caras cruzan costuras)", { n: info.uv_seam_faces.toLocaleString() });
        const rigNote = info.rig_kept ? t(" · esqueleto y pesos trasladados") : "";
        setStatusMessage(
          t("Retopologia completada: {vertices} vertices, {quads} quads{uv}{rig}", {
            vertices: info.num_vertices.toLocaleString(),
            quads: info.num_quads.toLocaleString(),
            uv: uvNote,
            rig: rigNote,
          })
        );

        // Pipeline: mark retopology as completed
        pipeline.markCompleted("remesh");
      } catch (e) {
        console.error("Retopology error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        setIsProcessing(false);
        setProgress(undefined);
      }
    });

  // ═══════════════════════════════════════════════════════════════════════════
  // REPAIR HANDLERS
  // ═══════════════════════════════════════════════════════════════════════════

  const handleAnalyzeMesh = async () => {
    try {
      setIsProcessing(true);
      setStatusMessage(t("Analizando malla..."));
      const config = repairAnalysisConfig();
      const result = await busy(t("Analizando malla..."), () =>
        invoke<MeshDiagnostics>("analyze_mesh", {
          config: {
            check_self_intersections: config.checkSelfIntersections,
          },
        })
      );
      setDiagnostics(result);
      setIsProcessing(false);
      setStatusMessage(
        result.is_healthy
          ? t("Malla saludable - no requiere reparación")
          : t("Análisis completado - se encontraron problemas")
      );
    } catch (e) {
      console.error("Analyze error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      setIsProcessing(false);
    }
  };

  const handleRepairMesh = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setStatusMessage(t("Reparando malla..."));
        const opts = repairOptions();
        const result = await busy(t("Reparando malla..."), () => invoke<TauriRepairResult>("repair_mesh", {
          onProgress: progressChannel(),
          config: {
            merge_duplicates: opts.mergeDuplicates,
            remove_degenerates: opts.removeDegenerates,
            fix_normals: opts.fixNormals,
            fix_non_manifold: opts.fixNonManifold,
            orient_outward: opts.orientOutward,
            remove_small_components: opts.removeSmallComponents,
            fill_holes: opts.fillHoles,
            max_hole_edges: opts.maxHoleEdges,
            refine_fill: opts.refineFill,
            resolve_intersections: opts.resolveIntersections,
            // El resultado se revisa igual que «Analizar»
            check_self_intersections: repairAnalysisConfig().checkSelfIntersections,
          },
        }));
        setRepairResult(result);
        setDiagnostics(result.new_diagnostics);
        if (!result.changed) {
          // Sin `done`: no queda un paso «Reparar» vacío en el historial ni en el outliner
          setIsProcessing(false);
          setStatusMessage(t("No había nada que reparar con estas opciones"));
          return;
        }
        done(t("Reparar malla"));

        setCanUndoRepair(true);
        // Deshacer el desplegado de antes descartaría la reparación
        setCanUndoUnwrap(false);
        // La retopología se descarta; el rig pasa a la malla reparada
        dropWeights();
        clearQuadMesh();

        // Refrescar meshData y meshInfo
        const data = await fetchMeshData();
        setMeshData(data);
        setMeshInfo({
          vertices: result.new_mesh_info.num_vertices,
          faces: result.new_mesh_info.num_faces,
          format: meshInfo().format,
        });
        if (result.rig_kept) await keepRig();

        setIsProcessing(false);
        setStatusMessage(
          result.new_diagnostics.is_healthy
            ? t("Reparación completada: malla sana")
            : t("Reparación completada (revisa el diagnóstico)")
        );
        pipeline.markCompleted("repair");
      } catch (e) {
        console.error("Repair error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        setIsProcessing(false);
      }
    });

  const handleUndoRepair = () =>
    undoable(async (done) => {
      try {
        setStatusMessage(t("Deshaciendo reparación..."));
        const info = await busy(t("Deshaciendo reparación..."), () =>
          invoke<MeshInfo & { rig_kept: boolean }>("undo_repair")
        );
        done(t("Deshacer reparación"));

        const data = await fetchMeshData();
        setMeshData(data);
        setMeshInfo({ vertices: info.num_vertices, faces: info.num_faces, format: meshInfo().format });
        setCanUndoRepair(false);
        setDiagnostics(undefined);
        setRepairResult(undefined);
        dropWeights();
        clearQuadMesh();
        if (info.rig_kept) await keepRig();
        setStatusMessage(t("Reparación deshecha"));
      } catch (e) {
        console.error("Undo repair error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      }
    });

  // ═══════════════════════════════════════════════════════════════════════════
  // REMALLAR (los modos que no son la retopología)
  // ═══════════════════════════════════════════════════════════════════════════

  /** Descarta la vista previa (lo aplicado se sigue mostrando) */
  const discardRemeshPreview = () => {
    if (!remeshPreviewData() && remeshStats()?.kind !== "preview") return;
    setRemeshPreviewData(undefined);
    setRemeshStats((s) => (s?.kind === "preview" ? undefined : s));
    rawInvoke("remesh_discard").catch(() => {});
  };
  // La vista previa deja de valer si cambia la malla, las opciones o el modo
  createEffect(
    on(
      meshData,
      () => {
        discardRemeshPreview();
        setRemeshStats(undefined);
      },
      { defer: true }
    )
  );
  createEffect(on([simplifyConfig, smoothConfig, isotropicConfig, voxelConfig, quadsConfig, remeshMode], discardRemeshPreview, { defer: true }));
  // Isótropo y Vóxeles proponen tamaños según el modelo
  const needsRemeshInfo = () =>
    pipeline.activeStep() === "remesh" && (remeshMode() === "isotropic" || remeshMode() === "voxel") && meshLoaded();
  createEffect(
    on([meshData, needsRemeshInfo], ([, needed]) => {
      setRemeshInfo(undefined);
      if (!needed) return;
      rawInvoke<RemeshInfo>("remesh_info")
        .then(setRemeshInfo)
        .catch((e) => console.error("Remesh info error:", e));
    })
  );
  // La grilla de Vóxeles, al dejar de mover el control
  let voxelGridTimer: ReturnType<typeof setTimeout> | undefined;
  createEffect(
    on([remeshInfo, () => voxelConfig().resolution, remeshMode], ([info, , mode]) => {
      clearTimeout(voxelGridTimer);
      if (!info || mode !== "voxel") return setVoxelGrid(undefined);
      voxelGridTimer = setTimeout(() => {
        rawInvoke<VoxelGridInfo>("remesh_voxel_grid", { voxelMm: voxelSize(voxelConfig(), info) })
          .then(setVoxelGrid)
          .catch((e) => console.error("Voxel grid error:", e));
      }, 150);
    })
  );
  /** Vóxeles con una grilla grande: preguntar antes */
  const confirmHeavyRemesh = async () => {
    const info = remeshInfo();
    if (remeshMode() !== "voxel" || !info) return true;
    // La de ahora: la guardada se recalcula un momento después de mover el control
    const grid = await rawInvoke<VoxelGridInfo>("remesh_voxel_grid", { voxelMm: voxelSize(voxelConfig(), info) }).catch(() => voxelGrid());
    if (grid) setVoxelGrid(grid);
    if (!grid || !isHeavyGrid(grid)) return true;
    const memory = grid.memory_mb >= 1000 ? `${(grid.memory_mb / 1000).toLocaleString(locale(), { maximumFractionDigits: 1 })} GB` : `${Math.ceil(grid.memory_mb)} MB`;
    return confirmAction({
      title: t("Vóxeles muy finos"),
      message: t("Con vóxeles de {size} la grilla es de {dims}: necesita unos {memory} de memoria, deja cerca de {triangles} triángulos y puede tardar más de un minuto. ¿Seguir?", {
        size: formatMm(grid.voxel_mm),
        dims: grid.dims.join(" × "),
        memory,
        triangles: grid.triangles.toLocaleString(locale()),
      }),
      confirmLabel: tx("confirmar", "Seguir"),
    });
  };
  createEffect(
    on(
      () => pipeline.activeStep(),
      (step) => {
        if (step !== "remesh") discardRemeshPreview();
      }
    )
  );
  // "Los dos": el resultado en alambre sobre el modelo
  createEffect(() => viewer()?.setPreviewOverlay(previewView() === "both" ? remeshPreviewData() : undefined));
  /** El visor muestra el resultado en lugar del modelo */
  const showsPreview = () => previewView() === "result" && !!remeshPreviewData();

  /** Desviación en % del tamaño, sin cifras de más */
  const deviationText = (percent: number) =>
    percent < 0.001 ? t("menos de 0,001 %") : `${percent.toLocaleString(locale(), { maximumSignificantDigits: 2 })} %`;

  /** Parámetros, mensaje y paso del historial del modo elegido */
  const remeshJob = () => {
    const mode = remeshMode();
    if (mode === "isotropic") {
      const config = isotropicConfig();
      const edge = formatMm(isotropicEdge(config, remeshInfo()));
      return {
        mode,
        params: isotropicParams(config),
        busy: t("Remallando con triángulos parejos..."),
        step: t("Remallado isótropo ({edge})", { edge: config.edgeMm == null ? t("automático") : edge }),
        done: (stats: RemeshStats) => t("Malla isótropa: {n} triángulos de {edge}", { n: stats.after.triangles.toLocaleString(locale()), edge }),
      };
    }
    if (mode === "quads") {
      const config = quadsConfig();
      return {
        mode,
        params: quadsParams(config),
        busy: t("Juntando triángulos en quads..."),
        step: config.allQuads ? t("Triángulos a quads (todo quads)") : t("Triángulos a quads"),
        done: (stats: RemeshStats) => {
          const quads = stats.after.quads ?? 0;
          const loose = stats.after.triangles - 2 * quads;
          return loose > 0 ? t("{quads} quads y {loose} triángulos sueltos", { quads: quads.toLocaleString(locale()), loose: loose.toLocaleString(locale()) }) : t("{quads} quads", { quads: quads.toLocaleString(locale()) });
        },
      };
    }
    if (mode === "voxel") {
      const config = voxelConfig();
      return {
        mode,
        params: voxelParams(config),
        busy: t("Rehaciendo la superficie desde el volumen..."),
        step: t("Rehacer con vóxeles ({n} en el lado largo)", { n: config.resolution }),
        done: (stats: RemeshStats) => t("Superficie rehecha: {n} triángulos, cerrada", { n: stats.after.triangles.toLocaleString(locale()) }),
      };
    }
    if (mode === "smooth") {
      const config = smoothConfig();
      const passes = Math.round(config.iterations);
      return {
        mode,
        params: smoothParams(config),
        busy: t("Suavizando..."),
        step: t("Suavizar malla ({passes})", { passes: tn(passes, "{n} pasada", "{n} pasadas") }),
        done: (stats: RemeshStats) => t("Malla suavizada: se movió hasta {dev} del tamaño", { dev: deviationText(stats.deviation.max_percent) }),
      };
    }
    const config = simplifyConfig();
    return {
      mode,
      params: simplifyParams(config),
      busy: t("Simplificando..."),
      step: t("Simplificar malla ({pct} %)", { pct: config.percent.toLocaleString(locale()) }),
      done: (stats: RemeshStats) => t("Malla simplificada: {n} triángulos", { n: stats.after.triangles.toLocaleString(locale()) }),
    };
  };

  const handleRemeshPreview = async () => {
    if (!(await confirmHeavyRemesh())) return;
    try {
      setIsProcessing(true);
      const { mode, params } = remeshJob();
      const stats = await busy(t("Calculando la vista previa..."), async () => {
        const stats = await invoke<RemeshStats>("remesh_preview", { params, onProgress: progressChannel() });
        setRemeshPreviewData(decodeMesh(await invoke<ArrayBuffer>("get_remesh_preview_data")));
        return stats;
      });
      setRemeshStats({ mode, kind: "preview", stats });
      const quads = stats.after.quads ?? 0;
      const faces =
        quads > 0
          ? t("{quads} quads y {loose} triángulos sueltos", { quads: quads.toLocaleString(locale()), loose: (stats.after.triangles - 2 * quads).toLocaleString(locale()) })
          : t("{n} triángulos", { n: stats.after.triangles.toLocaleString(locale()) });
      setStatusMessage(
        t("Vista previa: {faces} (antes {before} triángulos), se aleja hasta {dev}", {
          faces,
          before: stats.before.triangles.toLocaleString(locale()),
          dev: deviationText(stats.deviation.max_percent),
        })
      );
    } catch (e) {
      console.error("Remesh preview error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    } finally {
      setIsProcessing(false);
    }
  };

  const handleRemeshApply = async () => {
    // Si la vista previa ya está, el cálculo pesado ya se aceptó
    if (remeshStats()?.kind !== "preview" && !(await confirmHeavyRemesh())) return;
    const options = await askWhatToKeep();
    if (!options) return;
    await applyRemesh(options);
  };

  /** Isótropo y Vóxeles hacen una malla nueva: qué se lleva de la de ahora */
  const askWhatToKeep = async (): Promise<{ keep_texture: boolean; keep_rig: boolean } | null> => {
    const keepAll = { keep_texture: true, keep_rig: true };
    const mode = remeshMode();
    const info = remeshInfo();
    if ((mode !== "isotropic" && mode !== "voxel") || !info || (!info.has_skin && !info.has_rig)) return keepAll;
    const choices: ConfirmChoice[] = [];
    if (info.has_skin)
      choices.push({
        id: "texture",
        label: t("Trasladar la textura"),
        description:
          t("Se despliega la malla nueva y se hornea sobre su mapa la apariencia de ahora: textura, colores y relieve. Tarda unos segundos más."),
        checked: true,
      });
    if (info.has_rig)
      choices.push({
        id: "rig",
        label: t("Trasladar los pesos"),
        description: t("Cada vértice nuevo toma los pesos del punto más cercano de la malla de ahora."),
        checked: true,
      });
    const name = mode === "voxel" ? t("Vóxeles") : t("Isótropo");
    const answer = await confirmChoices({
      title: t("Es una malla nueva"),
      message: t("{name} rehace la malla: sus vértices no son los de ahora, así que no traen {what}. Lo que no se traslade se descarta.", {
        name,
        what: info.has_skin && info.has_rig ? t("UV ni pesos") : info.has_skin ? t("UV") : t("pesos"),
      }),
      confirmLabel: t("Aplicar"),
      choices,
    });
    if (!answer) return null;
    return { keep_texture: answer.texture ?? true, keep_rig: answer.rig ?? true };
  };

  const applyRemesh = (options: { keep_texture: boolean; keep_rig: boolean }) =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        const job = remeshJob();
        const result = await busy(job.busy, () =>
          invoke<{ mesh_info: MeshInfo; stats: RemeshStats; rig_kept: boolean }>("remesh_apply", {
            params: job.params,
            options,
            onProgress: progressChannel(),
          })
        );
        done(job.step);

        // La retopología, los respaldos de reparar/desplegar/escalar y el
        // diagnóstico eran de la malla anterior; el rig pasa a la nueva
        dropWeights();
        clearQuadMesh();
        setCanUndoRepair(false);
        setCanUndoUnwrap(false);
        setCanUndoPrintScale(false);
        setDiagnostics(undefined);
        setRepairResult(undefined);
        setMeshData(await fetchMeshData());
        setMeshInfo({
          vertices: result.mesh_info.num_vertices,
          faces: result.mesh_info.num_faces,
          format: meshInfo().format,
        });
        if (result.rig_kept) await keepRig();
        // Isótropo y Vóxeles dejan una malla sin UV: el material sin texturas
        if (job.mode === "isotropic" || job.mode === "voxel") await loadSceneAppearance();
        setRemeshStats({ mode: job.mode, kind: "applied", stats: result.stats });
        pipeline.markCompleted("remesh");
        setStatusMessage(`${job.done(result.stats)}${result.rig_kept ? t(" (los pesos pasaron a la malla nueva)") : ""}`);
      } catch (e) {
        console.error("Remesh apply error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
      }
    });

  // ═══════════════════════════════════════════════════════════════════════════
  // PRINT3D HANDLERS
  // ═══════════════════════════════════════════════════════════════════════════

  const handleAnalyzePrint3d = async () => {
    try {
      setIsProcessing(true);
      setStatusMessage(t("Analizando el modelo para fabricar..."));
      const result = await busy(t("Analizando el modelo para fabricar..."), () => invoke<TauriPrint3dAnalysis>("analyze_print3d"));
      setMeshAnalysis(result);
      setIsProcessing(false);
      setStatusMessage(
        t("Análisis 3D: {x} x {y} x {z} mm", {
          x: result.dimensions[0].toFixed(1),
          y: result.dimensions[1].toFixed(1),
          z: result.dimensions[2].toFixed(1),
        })
      );
    } catch (e) {
      console.error("Print3D analyze error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      setIsProcessing(false);
    }
  };

  const handleUndoPrintScale = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        const result = await busy(t("Deshaciendo escala..."), () => invoke<TauriPrint3dAnalysis>("undo_print_scale"));
        setMeshAnalysis(result);
        setSubdivideResult(undefined);
        setAutorigComplete(false);
        setWeightsData(undefined);
        clearQuadMesh();
        const data = await fetchMeshData();
        setMeshData(data);
        setCanUndoPrintScale(false);
        done(t("Deshacer escala"));
        setStatusMessage(t("Escala deshecha"));
      } catch (e) {
        console.error("Undo scale error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
      }
    });

  const handleScaleForPrint = (params: ScaleParams) =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setStatusMessage(t("Escalando malla..."));
        const result = await busy(t("Escalando malla..."), () => invoke<TauriPrint3dAnalysis>("scale_mesh_for_print", { params }));
        setMeshAnalysis(result);
        setCanUndoPrintScale(true);
        done(t("Escalar para fabricar"));
        // El backend descarta el rig al cambiar la geometría
        setAutorigComplete(false);
        setWeightsData(undefined);
        clearQuadMesh();

        // Refrescar meshData
        const data = await fetchMeshData();
        setMeshData(data);

        setIsProcessing(false);
        setStatusMessage(
          t("Escalado completado: {x} x {y} x {z} mm", {
            x: result.dimensions[0].toFixed(1),
            y: result.dimensions[1].toFixed(1),
            z: result.dimensions[2].toFixed(1),
          })
        );
      } catch (e) {
        console.error("Scale error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        setIsProcessing(false);
      }
    });

  const handleSubdivide = (config: SubdivideConfig) =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setStatusMessage(t("Subdividiendo malla..."));
        const result = await busy(t("Subdividiendo malla..."), () => invoke<TauriSubdivideResult>("subdivide_mesh", { config }));
        done(t("Dividir en piezas"));
        setSubdivideResult(result);
        setJointsReport(undefined);
        setPlateResult(undefined);
        setPlatePreview(undefined);
        setIsProcessing(false);
        setStatusMessage(t("Subdivisión completada: {n} piezas", { n: result.piece_count }));
        pipeline.markCompleted("print3d");
      } catch (e) {
        console.error("Subdivide error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        setIsProcessing(false);
      }
    });

  /** Los objetos elegidos juntos en un archivo (acomodados en la cama con `spacing`) */
  const handleExportObjects = async (format: string, spacing: number | null) => {
    const list = selectedObjects();
    try {
      const path = await save({ title: t("Exportar los objetos juntos"), filters: [{ name: format.toUpperCase(), extensions: [format] }] });
      if (!path) return;
      const bytes = await busy(t("Exportando {n} objetos...", { n: list.length }), () =>
        invoke<number>("export_objects", { ids: list.map((o) => o.id), names: list.map((o) => o.name), path, format, spacing }),
      );
      setStatusMessage(t("{n} objetos exportados ({kb} KB)", { n: list.length, kb: (bytes / 1024).toLocaleString(locale(), { maximumFractionDigits: 0 }) }));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  const handleExportPiece = async (index: number) => {
    try {
      const selected = await save({
        title: t("Exportar pieza STL"),
        filters: [{ name: "STL", extensions: ["stl"] }],
      });
      if (!selected) return;

      setStatusMessage(t("Exportando pieza {n}...", { n: index + 1 }));
      const result = await busy(t("Exportando pieza {n}...", { n: index + 1 }), () =>
        invoke<ExportResult>("export_print3d_piece", {
          pieceIndex: index,
          path: selected,
        })
      );
      setStatusMessage(tBackend(result.message));
    } catch (e) {
      console.error("Export piece error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  /** Impresoras y materiales de fábrica (una vez, al abrir el panel de Fabricar) */
  const loadPrintPresets = async () => {
    if (printPresets()) return;
    try {
      setPrintPresets(await invoke<PrintPresets>("get_print_presets"));
    } catch (e) {
      console.error("Print presets error:", e);
    }
  };
  createEffect(() => {
    if (meshLoaded()) void loadPrintPresets();
  });

  const printTask = async <T,>(label: string, run: () => Promise<T>): Promise<T | undefined> => {
    try {
      setIsProcessing(true);
      setStatusMessage(label);
      return await busy(label, run);
    } catch (e) {
      console.error("Print prep error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      return undefined;
    } finally {
      setIsProcessing(false);
    }
  };

  const handleCheckPrint = async (printer: PrinterProfile, material: MaterialProfile) => {
    const result = await printTask(t("Revisando si se puede imprimir..."), () => invoke<Readiness>("check_print_readiness", { printer, material }));
    if (!result) return;
    setPrintReadiness(result);
    setStatusMessage(result.printable ? t("Se puede imprimir") : t("Hay que arreglar el modelo antes de imprimir"));
  };

  const handleSuggestOrientation = async (printer: PrinterProfile, material: MaterialProfile) => {
    const result = await printTask(t("Buscando cómo apoyarlo..."), () => invoke<OrientationOption[]>("suggest_print_orientation", { printer, material }));
    if (result) setPrintOrientations(result);
  };

  const handleApplyOrientation = async (down: [number, number, number]) => {
    const data = meshData();
    if (!data) return;
    const ok = await applyPlacement(floorMatrix(data.positions, new THREE.Vector3(...down)), t("Orientado para imprimir: apoyado en la cara elegida"));
    if (ok) {
      // Lo calculado era de la posición anterior
      setPrintOrientations(undefined);
      setPrintReadiness(undefined);
    }
  };

  /** Las últimas uniones puestas: se rehacen cuando el diseño cambia y se regeneran las piezas */
  let lastJointConfig: { config: object; fit: object | null } | undefined;

  // ── Impresora y material: los mismos en Fabricar y en Diseñar ──
  // Fabricar manda; al abrir un diseño con impresora propia, esa pasa a Fabricar
  let lastFab = "";
  const fabricationFromPrep = (): Fabrication | null => {
    const prep = printPrep();
    if (!prep.printer && !prep.material) return null;
    const printer = prep.printer ?? printPresets()?.printers[0];
    const material = prep.material ?? printPresets()?.materials[0];
    if (!printer || !material) return null;
    const fit = prep.joint.fit && prep.joint.fit !== "manual" ? prep.joint.fit : "normal";
    return { printer, material, fit, ...(prep.compensateAll ? { compensate_all: true } : {}) };
  };
  createEffect(() => {
    const fab = fabricationFromPrep();
    const doc = cad.committed();
    // Un diseño vacío sin impresora no se ensucia
    if (!fab || !doc || (doc.features.length === 0 && !doc.fabrication)) return;
    const json = JSON.stringify(fab);
    if (JSON.stringify(doc.fabrication ?? null) === json) {
      lastFab = json;
      return;
    }
    if (json === lastFab) return;
    lastFab = json;
    void cad.commit((d) => (d.fabrication = fab));
  });
  createEffect(() => {
    const fab = cad.committed()?.fabrication;
    if (!fab) return;
    const json = JSON.stringify(fab);
    if (json === lastFab) return;
    lastFab = json;
    untrack(() => setPrintPrep({ ...printPrep(), printer: fab.printer, material: fab.material, joint: { ...printPrep().joint, fit: fab.fit ?? "normal" }, compensateAll: !!fab.compensate_all }));
  });

  // ── Pieles imprimibles ──
  const loadSkin = async () => {
    try {
      setSkinLibrary((await invoke<SkinPattern[] | null>("skin_library")) ?? []);
      await applySkinZone(await invoke<SkinZone>("skin_zone_get"));
    } catch (e) {
      setSkinZone(undefined);
      setSkinZoneFaces(undefined);
      console.error("Skin load error:", e);
    }
  };
  /** Guarda el resumen de la zona y, si cambiaron, pide las caras en binario */
  let skinFacesRevision: number | undefined;
  const applySkinZone = async (zone: SkinZone) => {
    setSkinZone(zone);
    if (zone.revision === skinFacesRevision && skinZoneFaces()) return;
    skinFacesRevision = zone.revision;
    const buf = await invoke<ArrayBuffer>("skin_zone_faces");
    // Llegó otra zona mientras tanto: esa pide las suyas
    if (skinFacesRevision !== zone.revision) return;
    const [faces, prot] = buf.byteLength >= 8 ? new Uint32Array(buf, 0, 2) : [0, 0];
    setSkinZoneFaces({ faces: new Uint32Array(buf, 8, faces), protected: new Uint32Array(buf, 8 + faces * 4, prot) });
  };
  // Otra malla: la zona de antes ya no vale, se vuelve a pedir
  createEffect(
    on(
      meshData,
      (data) => {
        skinFacesRevision = undefined;
        setSkinZoneFaces(undefined);
        if (data) void loadSkin();
        else setSkinZone(undefined);
      },
      { defer: false },
    ),
  );
  // La elección de caras solo vale mientras se está en Fabricar
  createEffect(() => {
    if (pipeline.activeStep() !== "print3d" || animating()) setSkinPicking(false);
  });
  const skinCall = async <T,>(label: string, run: () => Promise<T>): Promise<T | undefined> => {
    try {
      return await run();
    } catch (e) {
      console.error(label, e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      return undefined;
    }
  };
  const pickSkinFaces = async (faces: number[], mode: "set" | "add" | "remove" | "toggle") => {
    const command = skinPickTarget() === "protected" ? "skin_protect_edit" : "skin_zone_edit";
    const zone = await skinCall("Skin zone", () => invoke<SkinZone>(command, { faces, mode }));
    if (zone) await applySkinZone(zone);
  };
  const protectSkinHoles = async (minMm: number, maxMm: number, kinds: string[]) => {
    type Found = { zone: SkinZone; found: number; holes: number; pins: number; threads: number; cones: number };
    const r = await skinCall("Skin protect", () => busy(t("Buscando agujeros, pernos y roscas..."), () => invoke<Found>("skin_protect_holes", { minMm, maxMm, kinds })));
    if (!r) return;
    await applySkinZone(r.zone);
    if (r.found === 0) return setStatusMessage(t("No se encontró nada que proteger en ese rango de diámetros"));
    const parts = [
      r.holes > 0 ? t("{n} agujeros", { n: r.holes }) : "",
      r.pins > 0 ? t("{n} pernos", { n: r.pins }) : "",
      r.threads > 0 ? t("{n} roscas", { n: r.threads }) : "",
      r.cones > 0 ? t("{n} avellanados", { n: r.cones }) : "",
    ].filter(Boolean);
    setStatusMessage(t("Protegido: {list}", { list: parts.join(", ") }));
  };
  // ── Pincel de intensidad ──
  const loadSkinMask = async () => {
    const bytes = await skinCall("Skin mask", () => invoke<ArrayBuffer>("skin_mask_get"));
    setSkinMask(bytes && bytes.byteLength > 0 ? new Float32Array(bytes) : null);
  };
  const toggleSkinMaskPainting = () => {
    const on = !skinMaskPainting();
    if (on) {
      setSkinPicking(false);
      setSkinPreviewOn(false);
      void loadSkinMask();
    }
    setSkinMaskPainting(on);
  };
  const paintSkinMask = async (stroke: MaskStroke) => {
    // Se guarda también aquí: el visor la vuelve a leer al redibujar
    const n = meshData() ? meshData()!.positions.length / 3 : 0;
    const next = skinMask()?.length === n ? Float32Array.from(skinMask()!) : new Float32Array(n).fill(1);
    stroke.vertices.forEach((v, i) => (next[v] = stroke.values[i]));
    setSkinMask(next);
    const zone = await skinCall("Skin mask edit", () => invoke<SkinZone>("skin_mask_edit", { vertices: Array.from(stroke.vertices), values: Array.from(stroke.values) }));
    if (zone) await applySkinZone(zone);
  };
  const clearSkinMask = async () => {
    const zone = await skinCall("Skin mask clear", () => invoke<SkinZone>("skin_mask_clear"));
    if (!zone) return;
    await applySkinZone(zone);
    setSkinMask(null);
  };
  // Elegir caras, ver el relieve y pintar la intensidad no van juntos
  createEffect(() => {
    if (skinPicking() || skinPreviewOn()) setSkinMaskPainting(false);
  });
  createEffect(() => {
    if (pipeline.activeStep() !== "print3d" || animating() || plateViewIndex() !== null || piecesViewOn()) setSkinMaskPainting(false);
  });
  createEffect(on(meshData, () => {
    setSkinMaskPainting(false);
    setSkinMask(null);
  }, { defer: true }));
  const clearSkinProtected = async () => {
    const zone = await skinCall("Skin protect clear", () => invoke<SkinZone>("skin_protect_clear"));
    if (zone) await applySkinZone(zone);
  };
  const growSkinZone = async (angle: number) => {
    const zone = await skinCall("Skin grow", () => busy(t("Ampliando la zona..."), () => invoke<SkinZone>("skin_zone_grow", { angle })));
    if (zone) await applySkinZone(zone);
  };
  const invertSkinZone = async () => {
    const zone = await skinCall("Skin invert", () => invoke<SkinZone>("skin_zone_invert"));
    if (zone) await applySkinZone(zone);
  };
  const clearSkinZone = async () => {
    const zone = await skinCall("Skin clear", () => invoke<SkinZone>("skin_zone_clear"));
    if (zone) await applySkinZone(zone);
  };
  const importSkinImage = async () => {
    const path = await open({ multiple: false, filters: [{ name: t("Imágenes"), extensions: ["png", "jpg", "jpeg", "webp", "bmp"] }] });
    if (!path || Array.isArray(path)) return;
    const added = await skinCall("Skin import", () => busy(t("Importando la imagen..."), () => invoke<SkinPattern>("skin_import_image", { path })));
    if (!added) return;
    setSkinLibrary((await invoke<SkinPattern[] | null>("skin_library")) ?? []);
    setSkinImage({ ...skinImage(), image: added.id });
    setStatusMessage(t("Imagen importada: {name}", { name: added.name }));
  };
  /** Lo que se manda al backend para estimar y aplicar la piel */
  const skinParams = () => {
    const s = skinImage();
    return {
      image: s.image,
      ops: { invert: s.invert, contrast: s.contrast, blur: s.blur },
      tile_mm: s.tile_mm,
      amplitude: s.amplitude,
      offset: s.offset,
      rotation_deg: s.rotation_deg,
      edge_mm: null,
      feather_mm: s.feather_mm && s.feather_mm > 0 ? s.feather_mm : null,
      mapping: s.mapping ?? "uv",
      margin_mm: s.margin_mm ?? 0,
      decimate_mm: s.decimate ? s.decimate_mm : null,
    };
  };
  // La estimación sigue a la zona y a los valores (con una pausa mientras se escribe)
  let skinEstimateRequest = 0;
  createEffect(() => {
    const params = skinParams();
    const faces = skinZone()?.count ?? 0;
    const loaded = meshLoaded();
    const mine = ++skinEstimateRequest;
    if (!loaded || faces === 0) {
      setSkinEstimate(undefined);
      return;
    }
    const timer = setTimeout(async () => {
      try {
        const e = await invoke<SkinEstimate>("skin_estimate", { params });
        if (mine === skinEstimateRequest) setSkinEstimate(e);
      } catch {
        if (mine === skinEstimateRequest) setSkinEstimate(undefined);
      }
    }, 250);
    onCleanup(() => clearTimeout(timer));
  });
  let skinPreviewRequest = 0;
  createEffect(() => {
    const params = skinParams();
    const faces = skinZone()?.count ?? 0;
    const on = skinPreviewOn();
    const mine = ++skinPreviewRequest;
    if (!on || faces === 0) {
      setSkinPreviewData(undefined);
      return;
    }
    const timer = setTimeout(async () => {
      setSkinPreviewBusy(true);
      try {
        const data = decodeMesh(await invoke<ArrayBuffer>("skin_preview_mesh", { params }));
        if (mine === skinPreviewRequest) setSkinPreviewData(data);
      } catch (e) {
        if (mine === skinPreviewRequest) {
          setSkinPreviewOn(false);
          setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        }
      } finally {
        if (mine === skinPreviewRequest) setSkinPreviewBusy(false);
      }
    }, 400);
    onCleanup(() => clearTimeout(timer));
  });
  // La vista previa y la elección de caras no van juntas (los números de cara son los del modelo)
  createEffect(() => {
    if (skinPicking()) setSkinPreviewOn(false);
  });
  createEffect(() => {
    if (pipeline.activeStep() !== "print3d") setSkinPreviewOn(false);
  });
  createEffect(on(meshData, () => setSkinPreviewOn(false), { defer: true }));
  let plateViewRequest = 0;
  const plateInput = () => {
    const prep = printPrep();
    const presets = printPresets();
    const printer = prep.printer ?? presets?.printers[0];
    const material = prep.material ?? presets?.materials[0];
    if (!printer || !material) return undefined;
    const settings = prep.plate;
    return { printer, material, format: settings.format, spacing: settings.spacing, orient: settings.orient, contour: settings.contour !== false, hollow_wall: null, compensate: settings.compensate !== false, path: "", objects: plateObjects() };
  };
  createEffect(() => {
    const index = plateViewIndex();
    const input = plateInput();
    const mine = ++plateViewRequest;
    if (index === null || !input) {
      setPlateViewData(undefined);
      return;
    }
    void (async () => {
      setPlateViewBusy(true);
      try {
        const data = decodeMesh(await invoke<ArrayBuffer>("preview_print_plate_view", { input, plate: index }));
        if (mine === plateViewRequest) setPlateViewData(data);
      } catch (e) {
        if (mine === plateViewRequest) {
          setPlateViewIndex(null);
          setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        }
      } finally {
        if (mine === plateViewRequest) setPlateViewBusy(false);
      }
    })();
  });
  createEffect(() => {
    if (pipeline.activeStep() !== "print3d") setPlateViewIndex(null);
  });
  createEffect(() => {
    if (plateViewIndex() !== null) {
      setSkinPicking(false);
      setSkinPreviewOn(false);
      setPiecesViewOn(false);
    }
  });
  createEffect(on(meshData, () => setPlateViewIndex(null), { defer: true }));
  let piecesViewRequest = 0;
  createEffect(() => {
    const on = piecesViewOn();
    const explode = piecesExplode();
    const hasPieces = !!subdivideResult();
    const mine = ++piecesViewRequest;
    if (!on || !hasPieces) {
      setPiecesViewData(undefined);
      return;
    }
    const timer = setTimeout(async () => {
      setPiecesViewBusy(true);
      try {
        const data = decodeMesh(await invoke<ArrayBuffer>("print_pieces_view", { explode }));
        if (mine === piecesViewRequest) setPiecesViewData(data);
      } catch (e) {
        if (mine === piecesViewRequest) {
          setPiecesViewOn(false);
          setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        }
      } finally {
        if (mine === piecesViewRequest) setPiecesViewBusy(false);
      }
    }, 150);
    onCleanup(() => clearTimeout(timer));
  });
  createEffect(() => {
    if (pipeline.activeStep() !== "print3d" || !subdivideResult()) setPiecesViewOn(false);
  });
  createEffect(() => {
    if (piecesViewOn()) {
      setSkinPicking(false);
      setSkinPreviewOn(false);
    }
  });
  const applySkin = async () => {
    // Cambiar la geometría borra los cortes y las uniones: se avisa antes
    if (
      subdivideResult() &&
      !(await confirmAction({
        title: t("Aplicar la piel"),
        message: t("El modelo ya está cortado en piezas. Al aplicar la piel se borran los cortes y las uniones: vas a tener que volver a dividirlo."),
        confirmLabel: t("Aplicar y borrar los cortes"),
        danger: true,
      }))
    )
      return;
    await applySkinNow();
  };
  const applySkinNow = () =>
    undoable(async (done) => {
      try {
        setIsProcessing(true);
        setStatusMessage(t("Aplicando la piel..."));
        // La zona guardada por lugar va con el paso: si el diseño cambia, la piel se rehace sobre la malla nueva
        const region = await invoke<unknown>("skin_zone_region");
        const r = await busy(t("Aplicando la piel..."), () =>
          invoke<{ triangles_after: number; max_displacement_mm: number; warnings: string[] }>("apply_print_skin", { params: skinParams(), region })
        );
        done(t("Piel imprimible"));
        // La geometría cambió: el rig, la retopología y lo calculado sobre la malla de antes ya no valen
        setAutorigComplete(false);
        setWeightsData(undefined);
        clearQuadMesh();
        setSubdivideResult(undefined);
        setPrintReadiness(undefined);
        setPrintOrientations(undefined);
        setJointsReport(undefined);
        setSkinPicking(false);
        setSkinPreviewOn(false);
        setSkinMaskPainting(false);
        setMeshData(await fetchMeshData());
        if (meshAnalysis()) setMeshAnalysis(await invoke<TauriPrint3dAnalysis>("analyze_print3d").catch(() => undefined));
        setStatusMessage(t("Piel aplicada: {n} triángulos, relieve de hasta {h} mm", { n: r.triangles_after.toLocaleString(locale()), h: r.max_displacement_mm.toFixed(2) }));
        // Con el relieve puesto puede haber voladizos o paredes finas nuevas: se revisa de una vez
        const prep = printPrep();
        const printer = prep.printer ?? printPresets()?.printers[0];
        const material = prep.material ?? printPresets()?.materials[0];
        if (printer && material) {
          try {
            const report = await busy(t("Revisando si se puede imprimir..."), () => invoke<Readiness>("check_print_readiness", { printer, material }));
            setPrintReadiness(report);
            const problems = report.issues.filter((i) => i.severity !== "info").length;
            if (problems > 0) setStatusMessage(t("Piel aplicada, pero la revisión encontró {n} avisos: míralos en «¿Se puede imprimir?»", { n: problems }));
          } catch (e) {
            console.error("Skin check error:", e);
          }
        }
      } catch (e) {
        console.error("Skin error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      } finally {
        setIsProcessing(false);
      }
    });
  const removeSkinImage = async (id: string) => {
    const library = await skinCall("Skin remove", () => invoke<SkinPattern[]>("skin_remove_image", { id }));
    if (!library) return;
    setSkinLibrary(library);
    if (skinImage().image === id) setSkinImage({ ...skinImage(), image: defaultSkinImage.image });
  };

  /** Las holguras de la impresora y el material elegidos (se piden al cambiarlos) */
  let fabRequest = 0;
  const handleFabNeeded = async (printer: PrinterProfile, material: MaterialProfile) => {
    const request = ++fabRequest;
    try {
      const info = await invoke<FabInfo>("get_fab_tolerances", { printer, material });
      if (request === fabRequest) setFabInfo(info);
    } catch (e) {
      console.error("Fab tolerances error:", e);
    }
  };

  /** La configuración de uniones que entiende el backend, a partir de lo elegido en el panel */
  const jointConfigFor = (s: JointSettings) => ({
    shape: jointShapeConfig(s),
    depth: s.depth,
    tolerance: s.tolerance,
    count: s.count,
    edge_margin: 2,
    min_depth: 3,
    min_contact_area: 50,
    rotation_deg: s.angle ?? 0,
    rail_stop: s.shape === "rail" && (s.railStop ?? false),
  });
  const handleAddJoints = async (s: JointSettings, printer: PrinterProfile, material: MaterialProfile) => {
    const config = jointConfigFor(s);
    const fit = s.fit && s.fit !== "manual" ? { printer, material, fit: s.fit } : null;
    const result = await printTask(t("Poniendo uniones..."), () => invoke<JointsReport>("add_print_joints", { config, fit }));
    if (!result) return;
    lastJointConfig = { config, fit };
    setJointsReport(result);
    setStatusMessage(result.joints_placed === 1 ? t("1 unión puesta") : t("{n} uniones puestas", { n: result.joints_placed }));
  };

  const handleEstimateMaterial = async (material: MaterialProfile, infill: number, hollowWall: number | null) => {
    const result = await printTask(hollowWall ? t("Vaciando para estimar...") : t("Estimando el material..."), () =>
      invoke<MaterialEstimate>("estimate_print_material", { material, infill, hollowWall }),
    );
    if (result) setMaterialEstimate(result);
  };

  const handlePreviewPlates = async (printer: PrinterProfile, material: MaterialProfile, settings: PlateSettings) => {
    const input = { printer, material, format: settings.format, spacing: settings.spacing, orient: settings.orient, contour: settings.contour !== false, hollow_wall: null, compensate: settings.compensate !== false, path: "", objects: plateObjects() };
    const result = await printTask(t("Acomodando las piezas..."), () => invoke<PlatePreview>("preview_print_plates", { input }));
    if (result) setPlatePreview(result);
  };

  const handleExportPlates = async (printer: PrinterProfile, material: MaterialProfile, settings: PlateSettings) => {
    try {
      const path = await save({
        title: t("Exportar para imprimir"),
        filters: [{ name: settings.format.toUpperCase(), extensions: [settings.format] }],
      });
      if (!path) return;
      const input = { printer, material, format: settings.format, spacing: settings.spacing, orient: settings.orient, contour: settings.contour !== false, hollow_wall: settings.hollowWall, drain: settings.drain, vent: settings.vent ?? false, compensate: settings.compensate !== false, path, objects: plateObjects() };
      const result = await printTask(t("Preparando las placas..."), () => invoke<PlateResult>("export_print_plates", { input }));
      if (!result) return;
      setPlateResult(result);
      setStatusMessage(
        result.plates === 1
          ? t("Placa exportada ({kb} KB)", { kb: (result.total_bytes / 1024).toLocaleString(locale(), { maximumFractionDigits: 0 }) })
          : t("{n} placas exportadas ({kb} KB)", { n: result.plates, kb: (result.total_bytes / 1024).toLocaleString(locale(), { maximumFractionDigits: 0 }) }),
      );
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  /** Verificar, dividir si no cabe, uniones, vaciar y exportar las placas, de una vez */
  const handlePrepareAll = async (args: { printer: PrinterProfile; material: MaterialProfile; subdivide: SubdivideConfig; joint: JointSettings | null; plate: PlateSettings }) => {
    try {
      const path = await save({
        title: t("Exportar para imprimir"),
        filters: [{ name: args.plate.format.toUpperCase(), extensions: [args.plate.format] }],
      });
      if (!path) return;
      const { printer, material, plate: settings, joint } = args;
      const plate = { printer, material, format: settings.format, spacing: settings.spacing, orient: settings.orient, contour: settings.contour !== false, hollow_wall: settings.hollowWall, drain: settings.drain, vent: settings.vent ?? false, compensate: settings.compensate !== false, path };
      const input = {
        plate,
        strategy: args.subdivide.strategy,
        margin: args.subdivide.margin,
        planes: args.subdivide.planes ?? [],
        joints: joint ? jointConfigFor(joint) : null,
        fit: joint?.fit && joint.fit !== "manual" ? { printer, material, fit: joint.fit } : null,
      };
      const report = await printTask(t("Preparando todo para imprimir..."), () => invoke<PrepareReport>("prepare_for_printing", { input }));
      if (!report) return;
      setPrepareReport(report);
      // Lo que cambió en el modelo: las piezas, las uniones y las placas
      if (report.split) {
        setSubdivideResult(report.split);
        setPlatePreview(undefined);
        pipeline.markCompleted("print3d");
      }
      if (report.joints) setJointsReport(report.joints);
      if (report.plates) setPlateResult(report.plates);
      setStatusMessage(report.ok ? t("Todo listo para imprimir") : t("Se detuvo: hay algo que arreglar"));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  // ═══════════════════════════════════════════════════════════════════════════
  // SKELETON TRANSFORM HANDLERS
  // ═══════════════════════════════════════════════════════════════════════════

  /** Cuenta las transformaciones: la respuesta de una vieja no pisa a la última */
  let transformRequest = 0;
  const applyTransform = async (transform: SkeletonTransform) => {
    const request = ++transformRequest;
    setSkeletonTransform(transform);
    const data = await invoke<TauriSkeletonData>("transform_skeleton", {
      scale: transform.scale,
      translation: transform.translation,
      rotation: transform.rotation,
    });
    if (request !== transformRequest) return;
    setSkeletonData(tauriSkeletonToViewer(data));
    // El backend descartó los pesos (eran del esqueleto anterior): la interfaz también
    if (autorigComplete()) dropWeights(t("Transformaste el esqueleto entero"));
  };

  /** Texto del paso en el historial: qué cambió y a cuánto */
  const describeTransform = (before: SkeletonTransform, after: SkeletonTransform) => {
    const same = (a: number[], b: number[]) => a.every((v, i) => v === b[i]);
    const parts: string[] = [];
    if (after.scale !== before.scale) parts.push(t("escala {n}x", { n: after.scale.toFixed(2) }));
    if (!same(after.translation, before.translation)) parts.push(t("posición"));
    if (!same(after.rotation, before.rotation)) parts.push(t("giro {deg}", { deg: after.rotation.map((r) => `${Math.round(r)}°`).join(" ") }));
    return parts.length > 0 ? t("Esqueleto: {parts}", { parts: parts.join(" · ") }) : t("Transformar esqueleto");
  };

  const handleTransformChange = async (transform: SkeletonTransform) => {
    const prevTransform = { ...skeletonTransform() };
    try {
      await history.execute(describeTransform(prevTransform, transform), {
        kind: "skeletonTransform",
        data: { before: prevTransform, after: transform },
      });
    } catch (e) {
      console.error("Transform error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  /**
   * Se soltó el gizmo del esqueleto entero: se compone con la transformación
   * del panel (la escala multiplica, el giro se aplica antes del que había)
   */
  const handleSkeletonGizmo = (change: { scale: number } | { rotation: [number, number, number, number] }) => {
    const current = skeletonTransform();
    if ("scale" in change) {
      const scale = Math.round(THREE.MathUtils.clamp(current.scale * change.scale, 0.1, 5) * 1000) / 1000;
      void handleTransformChange({ ...current, scale });
      return;
    }
    // El backend gira X, luego Y, luego Z: la matriz es Rz·Ry·Rx (orden "ZYX" de three)
    const toRad = THREE.MathUtils.degToRad;
    const before = new THREE.Quaternion().setFromEuler(
      new THREE.Euler(toRad(current.rotation[0]), toRad(current.rotation[1]), toRad(current.rotation[2]), "ZYX")
    );
    const after = new THREE.Quaternion(...change.rotation).multiply(before);
    const euler = new THREE.Euler().setFromQuaternion(after, "ZYX");
    // Cada giro tiene dos juegos de ángulos: el más parecido a los de antes
    // (girar 100° en Y da 0, 100, 0 y no 180, 80, 180)
    const wrap = (a: number) => Math.atan2(Math.sin(a), Math.cos(a));
    const alt = [wrap(euler.x + Math.PI), wrap(Math.PI - euler.y), wrap(euler.z + Math.PI)];
    const prev = current.rotation.map(toRad);
    const distance = (angles: number[]) => angles.reduce((sum, a, k) => sum + Math.abs(wrap(a - prev[k])), 0);
    const best = distance(alt) < distance([euler.x, euler.y, euler.z]) ? alt : [euler.x, euler.y, euler.z];
    const deg = (r: number) => Math.round(THREE.MathUtils.radToDeg(r) * 100) / 100;
    void handleTransformChange({ ...current, rotation: [deg(best[0]), deg(best[1]), deg(best[2])] });
  };

  /** Cambió un apéndice: se rehace la plantilla. Con `presetId`, además
   * cambia la plantilla elegida (cuerpo armado desde una forma base) */
  const handleBodyPlanChange = (plan: BodyPlan, presetId?: string) =>
    undoable(async (done) => {
      const request = ++skeletonRequest;
      const previous = bodyPlan();
      const previousPreset = selectedSkeleton();
      setBodyPlan(plan);
      if (presetId) setSelectedSkeleton(presetId);
      try {
        const data = await invoke<TauriSkeletonData>("select_body_plan", { plan });
        if (request !== skeletonRequest) return;
        done(presetId ? t("Cuerpo desde cero") : t("Esqueleto por forma de cuerpo"));
        if (presetId) {
          setSkeletonLoaded(true);
          setAutorigComplete(false);
          setBoneEditMode(false);
        }
        setSkeletonData(tauriSkeletonToViewer(data));
        setSkeletonTransform({ ...defaultTransform });
        setFitInfo(undefined);
        dropWeights(t("Cambiaste la forma del cuerpo"));
        setStatusMessage(t("Plantilla con {n} huesos: ajústala al modelo", { n: data.bones.length }));
      } catch (e) {
        console.error("Body plan error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        // El panel vuelve a mostrar la forma que sigue puesta
        if (request === skeletonRequest) {
          setBodyPlan(previous);
          setSelectedSkeleton(previousPreset);
        }
      }
    });

  /** Cuerpo desde cero: la forma base sin apéndices */
  const handleBodyShape = async (shape: BodyShape) => {
    try {
      const plan = await invoke<BodyPlan>("new_body_plan", { shape });
      // Sin plantilla de la lista: el id dice de qué forma salió
      await handleBodyPlanChange(plan, `plan:${shape}`);
    } catch (e) {
      console.error("Body shape error:", e);
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    }
  };

  const handleAutoFit = () =>
    undoable(async (done) => {
      try {
        const fit = await busy(t("Detectando extremidades y ajustando el esqueleto..."), () =>
          invoke<TauriAutoFitResult>("auto_fit_skeleton")
        );
        done(t("Ajustar esqueleto al modelo"));
        setSkeletonData(tauriSkeletonToViewer(fit.skeleton));
        setSkeletonTransform({ ...defaultTransform });
        dropWeights(t("Volviste a ajustar el esqueleto al modelo"));
        setFitInfo({
          quality: fit.quality,
          extremities: fit.extremities,
          unusedExtremities: fit.unused_extremities.length,
        });
        setStatusMessage(
          t("Esqueleto ajustado: {limbs} extremidades, proporciones {pct} %", { limbs: fit.extremities, pct: Math.round(fit.quality * 100) })
        );
      } catch (e) {
        console.error("Auto-fit error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      }
    });

  const handleResetTransform = () =>
    undoable(async (done) => {
      const presetId = selectedSkeleton();
      if (presetId) {
        try {
          // Un cuerpo armado vuelve a su plan, no a la variante de la que partió
          const plan = bodyPlan();
          const data = plan
            ? await invoke<TauriSkeletonData>("select_body_plan", { plan })
            : await invoke<TauriSkeletonData>("select_skeleton", { presetId });
          done(t("Resetear esqueleto"));
          setSkeletonData(tauriSkeletonToViewer(data));
          setSkeletonTransform({ ...defaultTransform });
          setStatusMessage(t("Esqueleto reseteado"));
        } catch (e) {
          console.error("Reset error:", e);
        }
      }
    });

  // Movimientos de articulaciones en orden, uno a la vez: mientras uno va al
  // backend solo se guarda el último pedido (el arrastre manda muchos)
  let pendingBoneMove: { index: number; position: [number, number, number] } | null = null;
  let boneMoveRunning: Promise<void> | null = null;

  const handleBoneMoved = (index: number, position: [number, number, number]): Promise<void> => {
    pendingBoneMove = { index, position };
    if (!boneMoveRunning) {
      boneMoveRunning = (async () => {
        while (pendingBoneMove) {
          const move = pendingBoneMove;
          pendingBoneMove = null;
          try {
            const data = await invoke<TauriSkeletonData>("move_bone", {
              boneIndex: move.index,
              position: move.position,
              mirror: symmetricEdit(),
            });
            // Si llegó otro pedido, esta respuesta ya está vieja
            if (!pendingBoneMove) setSkeletonData(tauriSkeletonToViewer(data));
          } catch (e) {
            console.error("Move bone error:", e);
          }
        }
        boneMoveRunning = null;
      })();
    }
    return boneMoveRunning;
  };

  /** Fin de un movimiento con G: queda en el historial */
  const handleBoneMoveCommitted = async (
    index: number,
    from: [number, number, number],
    to: [number, number, number]
  ) => {
    dropWeights(t("Moviste una articulación"));
    // Ya está aplicado: el visor lo fue mandando durante el arrastre
    await history.execute(t("Mover articulación"), { kind: "moveJoint", data: { index, from, to } }, { applied: true });
  };

  /** Centra en el volumen la articulación seleccionada, o todas */
  const handleCenterBones = (onlySelected: boolean) =>
    undoable(async (done) => {
      const selected = viewSettings().selectedBone;
      try {
        const data = await busy(t("Centrando articulaciones..."), () =>
          invoke<TauriSkeletonData>("center_bones", { bones: onlySelected && selected >= 0 ? [selected] : null })
        );
        done(onlySelected ? t("Centrar articulación") : t("Centrar articulaciones"));
        setSkeletonData(tauriSkeletonToViewer(data));
        setSkeletonTransform({ ...defaultTransform });
        dropWeights(t("Centraste articulaciones"));
        setStatusMessage(onlySelected ? t("Articulación centrada en el miembro") : t("Articulaciones centradas"));
      } catch (e) {
        console.error("Center bones error:", e);
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      }
    });

  /** Herramientas de la sección abierta: modelo, esqueleto o animación */
  const toolCtx = createMemo(() => toolContext(pipeline.activeStep(), animating()));
  const tools = () => TOOLSETS[toolCtx()];

  const useTool = (tool: ToolId) => {
    if (!tools().some((t) => t.id === tool)) return;
    setActiveTool(tool);
    setBoneEditMode(toolCtx() !== "object" && (tool === "move" || tool === "rotate" || tool === "scale"));
    if (tool === "paint") void startPainting();
  };

  // Al cambiar de contexto, la herramienta sigue si existe en el nuevo
  createEffect(() => {
    const ctx = toolCtx();
    untrack(() => useTool(TOOLSETS[ctx].some((t) => t.id === activeTool()) ? activeTool() : "select"));
  });

  const toolDisabledReason = (tool: ToolId) => {
    // Sin modelo se trabaja sobre el esqueleto solo
    if (!meshLoaded() && (toolCtx() === "object" || tool === "paint")) return t("importa un modelo");
    if (toolCtx() !== "object" && tool !== "select" && tool !== "measure" && !skeletonData()) return t("primero elige un esqueleto");
    if (tool === "paint" && !autorigComplete()) return t("primero calcula los pesos");
    return undefined;
  };

  /** Se soltó el gizmo del modelo: se aplica como las demás transformaciones del modelo */
  const handleObjectGizmo = async (matrix: number[], mode: "translate" | "rotate" | "scale") => {
    const m = new THREE.Matrix4().fromArray(matrix);
    const factor = Number(new THREE.Vector3().setFromMatrixScale(m).x.toPrecision(4));
    const description =
      mode === "translate" ? t("Mover el modelo") : mode === "rotate" ? t("Rotar el modelo") : t("Escalar el modelo ×{factor}", { factor: factor.toLocaleString() });
    if (!(await applyPlacement(m, description))) viewerRef?.clearObjectPreview();
  };

  /** Elige la malla de las etapas siguientes (quads u original): el rig la sigue */
  const handleActiveMesh = (useRetopology: boolean) =>
    undoable(async (done) => {
      try {
        const { retopology: active, rig_kept } = await invoke<{ retopology: boolean; rig_kept: boolean }>(
          "set_active_mesh",
          { retopology: useRetopology }
        );
        done(useRetopology ? t("Usar la malla de quads") : t("Usar la malla original"));
        setActiveQuad(active);
        // El rig pasa a la malla elegida con los pesos trasladados
        if (rig_kept) await reloadWeights();
        else dropWeights();
        setStatusMessage(
          active
            ? t("UV, esqueleto y pesos usan la malla retopologizada")
            : t("UV y piel siguen en la retopología; esqueleto y pesos usan la malla original")
        );
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      }
    });

  /** Pincel: mapa de calor del hueso activo y simetría de vértices */
  const startPainting = async () => {
    if (!autorigComplete()) {
      setStatusMessage(t("Primero calcula los pesos"));
      return;
    }
    setViewSettings((prev) => ({
      ...prev,
      showWeights: true,
      selectedBone: prev.selectedBone >= 0 ? prev.selectedBone : 1,
    }));
    if (!paintMirrorLoaded()) {
      try {
        const buffer = await invoke<ArrayBuffer>("get_weight_mirror");
        const [numVertices, numBones] = new Uint32Array(buffer, 0, 2);
        const vertex = new Uint32Array(buffer, 8, numVertices);
        const bone = new Uint32Array(buffer, 8 + numVertices * 4, numBones);
        viewerRef?.setPaintMirror(vertex, bone);
        setPaintMirrorLoaded(true);
      } catch (e) {
        console.error("Mirror map error:", e);
      }
    }
  };

  /** Pincel activo con el hueso seleccionado (o `undefined`) */
  const paintSettings = (): PaintSettings | undefined => {
    const bone = viewSettings().selectedBone;
    if (activeTool() !== "paint" || !autorigComplete() || bone < 0) return undefined;
    return { ...paintConfig(), bone };
  };

  /** Guarda un trazo del pincel (ya aplicado en el visor) con deshacer */
  const handleWeightsPainted = async (stroke: PaintStroke) => {
    const data = { vertices: Array.from(stroke.vertices), before: Array.from(stroke.before), after: Array.from(stroke.after) };
    try {
      // El visor ya lo tiene aplicado; falta mandarlo al backend
      await sendWeights(data.vertices, data.after);
      await history.execute(t("Pintar pesos"), { kind: "paintWeights", data }, { applied: true });
    } catch (e) {
      console.error("Paint error:", e);
      setStatusMessage(t("Error al guardar los pesos: {e}", { e: tBackend(String(e)) }));
    }
  };

  const handleBoneSelected = (index: number) => {
    setViewSettings((prev) => ({ ...prev, selectedBone: index }));
  };

  const skeletonBoneNames = createMemo(() => skeletonData()?.bones.map((b) => b.name) ?? []);

  /** Hueso cuyos pesos se ven (−1: todos), elegido desde la barra del visor */
  const selectWeightsBone = (index: number) => {
    setViewSettings((prev) => ({ ...prev, selectedBone: index }));
    viewerRef?.selectBone(index);
  };

  // ═══════════════════════════════════════════════════════════════════════════
  // OUTLINER HANDLERS
  // ═══════════════════════════════════════════════════════════════════════════

  /** Pieza del ensamble translúcida o sólida (se guarda con el ensamble; deshacible) */
  /** Muestra de color en el Outliner: la instancia del ensamble o la pieza del diseño */
  const handleColorNode = (nodeId: string, color: string) => {
    const instance = instanceOfNode(nodeId);
    if (instance !== undefined) {
      void cad.editAssembly((a) => {
        const inst = a.instances.find((i) => i.id === instance);
        if (inst) inst.color = color;
      });
      return;
    }
    const view = partView(objectOfNode(nodeId));
    if (view) void cad.setPartProps(view.id, { color });
  };
  const handleToggleGhost = (nodeId: string) => {
    const instance = instanceOfNode(nodeId);
    if (instance === undefined) return;
    void cad.editAssembly((a) => {
      const inst = a.instances.find((i) => i.id === instance);
      if (inst) inst.ghost = !inst.ghost || undefined;
    });
  };

  const handleToggleVisibility = (nodeId: string) => {
    const instance = instanceOfNode(nodeId);
    if (instance !== undefined) {
      void cad.editAssembly((a) => {
        const inst = a.instances.find((i) => i.id === instance);
        if (inst) inst.hidden = !inst.hidden || undefined;
      });
      return;
    }
    const dn = drawingNode(nodeId);
    if (dn) {
      const el = dn.element;
      if (el) void cad.commit((d) => void updateDrawing(d, dn.drawing, (s) => toggleElement(s, el)));
      return;
    }
    if (nodeId.startsWith("plane-")) {
      cadUi.togglePlane(nodeId.slice(6) as "xy" | "xz" | "yz");
      return;
    }
    const feature = cadFeatureOfNode(nodeId);
    if (feature !== undefined) {
      cadUi.toggleSketchVisible(feature);
      return;
    }
    const object = objectOfNode(nodeId);
    if (object) {
      // Modelo importado en Diseñar: el ojo del modelo de referencia; otro modelo pasa a serlo
      if (inDesign() && !isCadObject(object)) {
        if (object.id === scanObjectId()) cadUi.setScanVisible(!cadUi.scanVisible());
        else if (cad.doc()) {
          void cad.commit((d) => { d.scan_object = object.id; });
          cadUi.setScanVisible(true);
        }
        return;
      }
      const view = partView(object);
      // Pieza del diseño: el ojo es la marca de la pieza (la misma en todos los espacios)
      if (view) {
        const hidden = partObjectHidden(object);
        const active = object.id === activeObjectId();
        const shownHere = active ? viewSettings().showMesh : !hiddenGhosts().includes(object.id);
        // Fuera de Diseñar, al mostrarla se quita también lo oculto solo en este visor
        const unhideHere = () => {
          if (active) setViewSettings((prev) => ({ ...prev, showMesh: true }));
          else setHiddenGhosts((list) => list.filter((x) => x !== object.id));
        };
        if (!inDesign() && !hidden && !shownHere) return unhideHere();
        void cad.setPartProps(view.id, { hidden: !hidden });
        if (hidden && !inDesign()) unhideHere();
        return;
      }
      if (object.id === activeObjectId()) setViewSettings((prev) => ({ ...prev, showMesh: !prev.showMesh }));
      else setHiddenGhosts((list) => (list.includes(object.id) ? list.filter((x) => x !== object.id) : [...list, object.id]));
      return;
    }
    if (nodeId.startsWith("node-")) {
      toggleFileNode(Number(nodeId.slice(5)));
      return;
    }
    if (nodeId.startsWith("qobj-")) {
      const index = Number(nodeId.slice(5));
      setHiddenQuadObjects((list) => (list.includes(index) ? list.filter((n) => n !== index) : [...list, index]));
      return;
    }
    switch (nodeId) {
      case "mesh":
        setViewSettings((prev) => ({ ...prev, showMesh: !prev.showMesh }));
        break;
      case "wireframe":
        setViewSettings((prev) => ({ ...prev, showWireframe: !prev.showWireframe }));
        break;
      case "skeleton":
        setViewSettings((prev) => ({ ...prev, showSkeleton: !prev.showSkeleton }));
        break;
      case "weights":
        setViewSettings((prev) => ({ ...prev, showWeights: !prev.showWeights }));
        break;
      case "grid": {
        const newVal = !showGrid();
        setShowGrid(newVal);
        viewerRef?.setGridVisible(newVal);
        break;
      }
      case "quadmesh":
        setShowQuadMesh(!showQuadMesh());
        break;
    }
  };

  /** Sin esqueleto: ni pesos, ni ajuste, ni animaciones */
  const clearSkeletonUi = () => {
    dropWeights();
    setSkeletonData(undefined);
    setSkeletonLoaded(false);
    setSelectedSkeleton(undefined);
    setFitInfo(undefined);
    setBodyPlan(undefined);
    setSkeletonTransform({ ...defaultTransform });
    setBoneEditMode(false);
    setClips([]);
    setActiveClipId(undefined);
    setFrame(0);
    setRigSettings(emptyRigSettings());
    setPoseLibrary([]);
    setMixer(emptyMixer());
    setSelectedJoints([]);
    setSelectedControl(undefined);
    setViewSettings((prev) => ({ ...prev, selectedBone: -1 }));
  };

  /**
   * Borra un objeto desde el Outliner (o el menú del visor). No se puede
   * deshacer: queda como hito en el historial.
   */
  const handleDeleteNode = (nodeId: string) => {
    const dn = drawingNode(nodeId);
    if (dn) {
      const el = dn.element;
      if (el) void cad.commit((d) => void updateDrawing(d, dn.drawing, (s) => removeElement(s, el)));
      else {
        void cad.commit((d) => removeDrawing(d, dn.drawing));
        if (cadUi.activeDrawing() === dn.drawing) {
          cadUi.setDrawingOpen(false);
          cadUi.setActiveDrawing(undefined);
        }
      }
      return;
    }
    // Instancia comprada del ensamble: sale con sus relaciones (deshacible)
    const instance = instanceOfNode(nodeId);
    if (instance !== undefined) {
      const name = cad.doc()?.assembly?.instances.find((i) => i.id === instance)?.name ?? "";
      void cad.editAssembly((a) => {
        a.instances = a.instances.filter((i) => i.id !== instance);
        a.mates = a.mates.filter((m) => m.a.instance !== instance && m.b.instance !== instance);
      });
      setStatusMessage(t("{name} borrado", { name }));
      return;
    }
    // Lo del diseño se deshace con el historial del propio diseño
    const feature = cadFeatureOfNode(nodeId);
    if (feature !== undefined) {
      const name = cad.doc()?.features.find((f) => f.id === feature)?.name ?? t("La operación");
      if (!cad.removeFeature(feature)) setStatusMessage(t("{name}: otras operaciones dependen de ella", { name }));
      else setStatusMessage(t("{name} borrada", { name }));
      return;
    }
    const object = objectOfNode(nodeId);
    if (object) {
      void (async () => {
        const view = partView(object);
        if (view) {
          await cad.addFeature({ type: "delete_parts", parts: [view.id] });
          await cad.acceptDraft();
        }
        if (!isCadObject(object) || materialized(object, activeObjectId()) || !view) await removeObject(object.id);
        setStatusMessage(t("{name} borrado", { name: object.name }));
      })();
      return;
    }
    return deleteSceneNode(nodeId);
  };
  const deleteSceneNode = (nodeId: string) =>
    undoable(async (done) => {
      if (nodeId.startsWith("node-")) {
        await deleteFileNode(Number(nodeId.slice(5)));
        return;
      }
      const kind = nodeId.startsWith("bone-") ? "skeleton" : nodeId;
      if (!["skeleton", "weights", "quadmesh"].includes(kind)) return;
      try {
        await invoke("remove_object", { kind });
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
        return;
      }
      if (kind === "skeleton") {
        clearSkeletonUi();
        setStatusMessage(t("Esqueleto borrado"));
      } else if (kind === "weights") {
        dropWeights();
        setStatusMessage(t("Pesos borrados"));
      } else {
        // Un rig calculado sobre los quads se queda sin malla
        if (usesQuad()) dropWeights();
        clearQuadMesh();
        setStatusMessage(t("Retopología borrada"));
      }
      // Lo anterior apuntaba a lo borrado: deshacer no pasa de acá
      done({ skeleton: t("Borrar esqueleto"), weights: t("Borrar pesos"), quadmesh: t("Borrar retopología") }[kind]!);
    });

  // ═══════════════════════════════════════════════════════════════════════════
  // PROYECTO (.pinocchio)
  // El backend guarda su estado (modelo original, malla, esqueleto, pesos,
  // quads, UV, respaldos para deshacer reparación y escala); acá se suma el de
  // la interfaz como JSON, con el árbol del historial (sus pasos son datos)
  // ═══════════════════════════════════════════════════════════════════════════

  const PROJECT_UI_VERSION = 1;
  const [projectPath, setProjectPath] = createSignal<string | undefined>();
  const [autosave, setAutosave] = createPersisted<AutosaveSettings>("settings.autosave", { enabled: IS_ANDROID, minutes: IS_ANDROID ? 2 : 5 });
  const [settingsOpen, setSettingsOpen] = createSignal(false);
  /** Pregunta pendiente del diálogo de confirmación */
  const [confirmation, setConfirmation] = createSignal<
    (ConfirmRequest & { resolve: (answer: Record<string, boolean> | null, text?: string) => void }) | undefined
  >();
  /** Pregunta con el diálogo de la app; con casillas, su estado por `id`
   * (`null` si se cancela) */
  const confirmChoices = (request: ConfirmRequest) =>
    new Promise<Record<string, boolean> | null>((resolve) => {
      // Una pregunta nueva reemplaza a la que estaba abierta: esa queda como "no"
      confirmation()?.resolve(null);
      setConfirmation({ ...request, resolve });
    });
  /** Pregunta con el diálogo de la app; `true` si se confirma */
  const confirmAction = async (request: ConfirmRequest) => (await confirmChoices(request)) !== null;
  const answerConfirmation = (answer: Record<string, boolean> | null, text?: string) => {
    const pending = confirmation();
    setConfirmation(undefined);
    pending?.resolve(answer, text);
  };
  /** Pide un texto con el diálogo de la app (p. ej. un nombre); `null` si se cancela */
  const askText = (request: ConfirmRequest & { input: NonNullable<ConfirmRequest["input"]> }) =>
    new Promise<string | null>((resolve) => {
      confirmation()?.resolve(null);
      setConfirmation({ ...request, resolve: (answer, text) => resolve(answer === null ? null : (text ?? null)) });
    });

  /** Hay trabajo que se perdería: sin archivo propio, o con cambios desde que se guardó o abrió */
  const hasUnsavedWork = async () => {
    if (!hasProjectWork()) return false;
    if (!projectPath()) return true;
    try {
      return await invoke<boolean>("project_changed", { ui: projectUi(), design: cadUi.documentWithSketch() ?? null });
    } catch {
      return true;
    }
  };

  // Indicador de "cambios sin guardar" en la cabecera. La comparación
  // serializa todo el proyecto, así que no corre en cada cambio: después de
  // cada paso del historial (con un respiro), al guardar o abrir, y cada
  // minuto por los ajustes que no pasan por el historial
  const [unsaved, setUnsaved] = createSignal(false);
  let unsavedTimer: number | undefined;
  let unsavedRequest = 0;
  const checkUnsaved = async () => {
    unsavedTimer = undefined;
    // Con una tarea larga el estado está a medias: se vuelve a mirar al terminar
    if (isProcessing() || switching()) return scheduleUnsavedCheck(2000);
    const request = ++unsavedRequest;
    const result = await hasUnsavedWork();
    if (request === unsavedRequest) setUnsaved(result);
  };
  const scheduleUnsavedCheck = (delay = 800) => {
    if (unsavedTimer !== undefined) clearTimeout(unsavedTimer);
    unsavedTimer = window.setTimeout(checkUnsaved, delay);
  };
  createEffect(on([history.current, history.nodes, projectPath, hasWork, isProcessing, cadUi.sketchHistory, chatRevision, planRevision], () => scheduleUnsavedCheck()));
  const unsavedInterval = setInterval(() => unsavedTimer === undefined && checkUnsaved(), 60_000);
  onCleanup(() => {
    clearInterval(unsavedInterval);
    if (unsavedTimer !== undefined) clearTimeout(unsavedTimer);
  });

  /**
   * Hay cambios sin guardar: Guardar (y seguir si se guardó), descartar o cancelar. `true` si se puede
   * seguir. `handleSaveProject` está más abajo; se usa ya en la llamada, no al definir esto.
   */
  const askUnsaved = async (title: string, message: string, discardLabel: string) => {
    const answer = await confirmChoices({ title, message, confirmLabel: discardLabel, altLabel: t("Guardar"), danger: true });
    if (answer === null) return false;
    if (!answer.__alt) return true;
    await handleSaveProject();
    // Si se canceló el diálogo de guardar o falló, todavía hay cambios: no se sigue
    return !(await hasUnsavedWork());
  };
  /** Pregunta antes de descartar el trabajo actual, solo si hay algo sin guardar */
  const confirmDiscard = async (title: string, message: string, confirmLabel: string) =>
    !(await hasUnsavedWork()) || askUnsaved(title, t("{message} Hay cambios sin guardar.", { message }), confirmLabel);
  const [gridSettings, setGridSettings] = createPersisted<GridSettings>("settings.grid", { unit: "auto", modelUnit: "auto" });
  const [themeSetting, setThemeSetting] = createPersisted<ThemeSetting>("settings.theme", "dark");
  createEffect(() => applyTheme(themeSetting()));
  followUiScale();
  onCleanup(followSystemTheme(themeSetting));

  // La grilla (y las medidas del panel Orientación) se miden en unidades
  // reales: las del archivo, o las que elija el usuario
  const gridUnits = createMemo((): GridUnits => {
    const grid = gridSettings();
    const metersPerUnit =
      grid.modelUnit === "auto" ? (sceneStructure()?.meters_per_unit ?? 1) : UNIT_METERS[grid.modelUnit];
    // Automática: la unidad conocida más cercana a la del modelo
    const unit: LengthUnit =
      grid.unit !== "auto"
        ? grid.unit
        : (Object.keys(UNIT_METERS) as LengthUnit[]).reduce((best, u) =>
            Math.abs(Math.log(UNIT_METERS[u] / metersPerUnit)) < Math.abs(Math.log(UNIT_METERS[best] / metersPerUnit)) ? u : best
          );
    return { metersPerUnit, unitMeters: UNIT_METERS[unit], unitLabel: unit === "in" ? t("pulg") : unit };
  });
  createEffect(() => viewer()?.setGridUnits(gridUnits()));

  /** Medidas de la caja del modelo (unidades de la escena) */
  const modelSize = createMemo((): [number, number, number] | undefined => {
    const data = meshData();
    if (!data) return undefined;
    const s = boundsAfter(data.positions).getSize(new THREE.Vector3());
    return [s.x, s.y, s.z];
  });
  const [recovery, setRecovery] = createSignal<RecoveryInfo | undefined>();

  const baseName = (path: string) => path.split(/[\\/]/).pop() ?? path;
  // Título de la ventana: archivo y un punto si hay cambios sin guardar
  const baseTitle = document.title;
  createEffect(() => {
    const name = projectPath() ? baseName(projectPath()!) : fileName();
    document.title = name ? `${unsaved() ? "• " : ""}${name} — Pinocchio` : baseTitle;
  });

  /** Estado de la interfaz que va al proyecto (`withHistory` = false: para
   *  las copias de deshacer, que no llevan el historial dentro) */
  const projectUi = (withHistory = true): string => {
    const { trackpadNavigation: _, ...view } = viewSettings();
    return JSON.stringify({
      version: PROJECT_UI_VERSION,
      comments: commentsForProject(),
      // Número del proyecto y cómo estaba cada pestaña en la última sala (para juntar copias)
      collab: collabProjectUi(),
      fileName: fileName(),
      // false: proyecto de solo esqueleto
      model: meshLoaded(),
      meshInfo: meshInfo(),
      pipeline: { active: pipeline.activeStep(), completed: [...pipeline.completedSteps()] },
      lights: lights(),
      view,
      showGrid: showGrid(),
      showQuadMesh: showQuadMesh(),
      activeQuad: activeQuad(),
      skeleton: {
        loaded: skeletonLoaded(),
        preset: selectedSkeleton(),
        transform: skeletonTransform(),
        symmetricEdit: symmetricEdit(),
        fitInfo: fitInfo(),
        bodyPlan: bodyPlan(),
      },
      autorig: { config: autorigConfig(), complete: autorigComplete() },
      paintConfig: paintConfig(),
      retopology: { config: retopologyConfig(), loaded: quadMeshLoaded(), info: quadMeshInfo(), quality: quadQuality() },
      remesh: { mode: remeshMode(), simplify: simplifyConfig(), smooth: smoothConfig(), isotropic: isotropicConfig(), voxel: voxelConfig(), quads: quadsConfig() },
      uv: { config: uvConfig(), preview: uvPreview(), canUndoOriginal: canUndoUnwrap() },
      repair: {
        analysisConfig: repairAnalysisConfig(),
        options: repairOptions(),
        diagnostics: diagnostics(),
        result: repairResult(),
        canUndo: canUndoRepair(),
      },
      print3d: {
        analysis: meshAnalysis(),
        subdivide: subdivideResult(),
        canUndoScale: canUndoPrintScale(),
        prep: printPrep(),
        skin: skinImage(),
        articulated: { bands: bands().map(({ bend: _, ...b }) => b), applied: articApplied(), links: articLinks(), inPlace: articInPlace() },
        bricks: bricksProject(),
      },
      export: { includeRig: exportIncludeRig(), useRetopology: exportUseRetopology(), options: exportOptions() },
      animation: { clips: clips(), activeClipId: activeClipId(), frame: frame(), autoKey: autoKey(), interpolation: keyInterpolation() },
      rig: rigSettings(),
      poseLibrary: poseLibrary(),
      mixer: mixer(),
      history: withHistory ? packHistory(history.save()) : undefined,
      // La conversación con la IA es de este proyecto (no va en las copias de deshacer)
      chat: withHistory ? chatForProject() : undefined,
      // El plan de la IA (objetivo y pasos) también es de este proyecto
      aiPlan: withHistory ? planForProject() : undefined,
      // Los objetos van solo al proyecto (no a las copias de deshacer ni al casillero de cada uno)
      objects: withHistory ? objects() : undefined,
      activeObject: withHistory ? activeObjectId() : undefined,
    });
  };

  // Valores por defecto de las configuraciones (los del arranque): un proyecto
  // viejo o editado a mano puede no traer todos los campos
  const configDefaults = {
    lights: lights(),
    autorig: autorigConfig(),
    paint: paintConfig(),
    retopology: retopologyConfig(),
    simplify: simplifyConfig(),
    smooth: smoothConfig(),
    isotropic: isotropicConfig(),
    voxel: voxelConfig(),
    quads: quadsConfig(),
    uv: uvConfig(),
    repairAnalysis: repairAnalysisConfig(),
    repair: repairOptions(),
    export: exportOptions(),
  };
  /** Lo guardado encima de los valores por defecto (solo si es un objeto) */
  const withDefaults = <T extends object>(defaults: T, saved: unknown): T =>
    saved && typeof saved === "object" && !Array.isArray(saved) ? { ...defaults, ...saved } : defaults;
  /** Clips con la forma esperada (los demás se descartan) */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const validClips = (raw: any): AnimationClip[] =>
    Array.isArray(raw)
      ? raw.filter((c) => c && typeof c.id === "string" && Array.isArray(c.tracks) && Number.isFinite(c.start) && Number.isFinite(c.end))
      : [];

  /** Pone la interfaz como estaba y relee del backend lo que ve el visor.
   *  `undoing`: viene de deshacer o rehacer; quedan el historial, la etapa,
   *  la vista y las luces de ahora */
  const restoreProjectUi = async (json: string, undoing = false) => {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const ui: any = JSON.parse(json || "{}");
    if (!undoing) {
      // Las copias del backend para deshacer operaciones y ediciones de nodos
      // no se guardan en el proyecto: esos pasos quedan como hitos
      snapshotUi.clear();
      history.load(ui.history, ["snapshot", "sceneEdit"]);
      // Otro proyecto (o uno nuevo): su conversación con la IA, o ninguna
      restoreChat(ui.chat);
      restorePlan(ui.aiPlan);
      // Otro proyecto: las mallas en gris y lo elegido eran del anterior (los
      // números de objeto se repiten entre proyectos)
      ghostCache.clear();
      setHiddenGhosts([]);
      setExtraObjects([]);
      setJointsReport(undefined);
      lastJointConfig = undefined;
      setTextureEditor(undefined);
      setObjects(Array.isArray(ui.objects) ? ui.objects : []);
      setActiveObjectId(typeof ui.activeObject === "number" ? ui.activeObject : undefined);
      loadComments(ui.comments);
      loadCollabProject(ui.collab);
    }
    setPlacementMode(undefined);
    setBoneEditMode(false);
    setPlaying(false);
    setKeySelection(new Set<string>());
    setLastExport(undefined);
    setPaintMirrorLoaded(false);
    setSkinMaterials([]);
    setUvInfo(undefined);

    setFileName(ui.fileName);
    if (ui.meshInfo) setMeshInfo(ui.meshInfo);
    if (undoing) {
      setViewSettings((prev) => ({ ...prev, selectedBone: ui.view?.selectedBone ?? -1 }));
    } else {
      if (ui.lights) setLights(withDefaults(configDefaults.lights, ui.lights));
      setViewSettings((prev) => ({ ...prev, ...ui.view, trackpadNavigation: prev.trackpadNavigation }));
      if (typeof ui.showGrid === "boolean") {
        setShowGrid(ui.showGrid);
        viewerRef?.setGridVisible(ui.showGrid);
      }
    }
    setActiveQuad(ui.activeQuad === true);
    setSelectedSkeleton(ui.skeleton?.preset);
    setSkeletonTransform(ui.skeleton?.transform ?? { ...defaultTransform });
    if (typeof ui.skeleton?.symmetricEdit === "boolean") setSymmetricEdit(ui.skeleton.symmetricEdit);
    setFitInfo(ui.skeleton?.fitInfo);
    setBodyPlan(ui.skeleton?.bodyPlan);
    if (ui.autorig?.config) setAutorigConfig(withDefaults(configDefaults.autorig, ui.autorig.config));
    if (ui.paintConfig) setPaintConfig(withDefaults(configDefaults.paint, ui.paintConfig));
    if (ui.retopology?.config) setRetopologyConfig(withDefaults(configDefaults.retopology, ui.retopology.config));
    setQuadMeshInfo(ui.retopology?.info ?? { vertices: 0, quads: 0 });
    setQuadQuality(ui.retopology?.quality);
    if (REMESH_MODES.some((m) => m.id === ui.remesh?.mode)) setRemeshMode(ui.remesh.mode);
    if (ui.remesh?.simplify) setSimplifyConfig(withDefaults(configDefaults.simplify, ui.remesh.simplify));
    if (ui.remesh?.smooth) setSmoothConfig(withDefaults(configDefaults.smooth, ui.remesh.smooth));
    if (ui.remesh?.isotropic) setIsotropicConfig(withDefaults(configDefaults.isotropic, ui.remesh.isotropic));
    if (ui.remesh?.voxel) setVoxelConfig(withDefaults(configDefaults.voxel, ui.remesh.voxel));
    if (ui.remesh?.quads) setQuadsConfig(withDefaults(configDefaults.quads, ui.remesh.quads));
    if (ui.uv?.config) setUvConfig(withDefaults(configDefaults.uv, ui.uv.config));
    if (ui.uv?.preview) setUvPreview(ui.uv.preview);
    if (ui.repair?.analysisConfig) setRepairAnalysisConfig(withDefaults(configDefaults.repairAnalysis, ui.repair.analysisConfig));
    if (ui.repair?.options) setRepairOptions(withDefaults(configDefaults.repair, ui.repair.options));
    setDiagnostics(ui.repair?.diagnostics);
    setRepairResult(ui.repair?.result);
    setCanUndoRepair(ui.repair?.canUndo === true);
    setCanUndoUnwrap(ui.uv?.canUndoOriginal === true);
    setMeshAnalysis(ui.print3d?.analysis);
    setSubdivideResult(ui.print3d?.subdivide);
    setCanUndoPrintScale(ui.print3d?.canUndoScale === true);
    setPrintPrep(ui.print3d?.prep ? { ...defaultPrep, ...ui.print3d.prep } : defaultPrep);
    setSkinImage(ui.print3d?.skin ? { ...defaultSkinImage, ...ui.print3d.skin } : defaultSkinImage);
    setArticTest(null);
    setBands((ui.print3d?.articulated?.bands ?? []).map((b: BandItem) => ({ ...b, mech: { ...DEFAULT_MECHANISM, ...b.mech } })));
    setBandSelected(null);
    setArticApplied(ui.print3d?.articulated?.applied === true);
    setArticLinks(ui.print3d?.articulated?.links ?? []);
    setArticInPlace(ui.print3d?.articulated?.inPlace === true);
    restoreBricks(ui.print3d?.bricks);
    if (ui.export) {
      setExportIncludeRig(ui.export.includeRig !== false);
      setExportUseRetopology(ui.export.useRetopology === true);
      if (ui.export.options) setExportOptions(withDefaults(configDefaults.export, ui.export.options));
    }
    const rig = loadRigSettings(ui.rig);
    setRigSettings(rig);
    setPoseLibrary(loadPoseLibrary(ui.poseLibrary));
    setMixer(loadMixer(ui.mixer));
    setSelectedJoints([]);
    setSelectedControl(undefined);
    setClips(tidyClips(validClips(ui.animation?.clips), rig));
    setActiveClipId(ui.animation?.activeClipId);
    setFrame(ui.animation?.frame ?? 0);
    if (typeof ui.animation?.autoKey === "boolean") setAutoKey(ui.animation.autoKey);
    if (ui.animation?.interpolation) setKeyInterpolation(ui.animation.interpolation);

    // Lo que dibuja el visor sale del backend
    if (ui.model === false) {
      viewerRef?.unloadMesh();
      setMeshData(undefined);
      setMeshLoaded(false);
      // Sin modelo no hay archivo de origen (con modelo, fetchMeshData los relee)
      setSceneStructure(undefined);
      setSceneMaterials([]);
    } else {
      setMeshData(await fetchMeshData());
      setMeshLoaded(true);
    }
    const hasSkeleton = ui.skeleton?.loaded === true;
    setSkeletonData(hasSkeleton ? tauriSkeletonToViewer(await invoke<TauriSkeletonData>("get_skeleton_data")) : undefined);
    setSkeletonLoaded(hasSkeleton);
    if (ui.retopology?.loaded) {
      setQuadMeshData(decodeMesh(await invoke<ArrayBuffer>("get_quad_mesh_data")));
      setQuadMeshLoaded(true);
      setShowQuadMesh(ui.showQuadMesh === true);
      await refreshSkin();
    } else {
      clearQuadMesh();
    }
    if (ui.autorig?.complete) {
      const weights = decodeWeights(await invoke<ArrayBuffer>("get_weights_data"));
      setWeightsData(weights);
      setBoneNames(weights.boneNames);
      setAutorigComplete(true);
    } else {
      dropWeights();
    }

    pipeline.setCompleted(ui.pipeline?.completed ?? ["import"]);
    if (!undoing) pipeline.setActiveStep(openingStep(ui.pipeline?.active));
  };

  /**
   * Sección con la que se abre un proyecto. Una que pide malla (o Exportar,
   * que no es de ningún espacio) sin modelo ni esqueleto dejaría el Inicio
   * encima del proyecto: con un diseño, se abre en Diseñar
   */
  const openingStep = (saved: PipelineStepId | undefined): PipelineStepId => {
    const step = legacyStep(saved ?? "structure");
    if (hasWork() || workspaceOf(step)?.withoutModel) return step;
    return saved && cad.doc() ? "design" : step;
  };

  /**
   * Invitado: dónde guardó su copia mientras está en esta sala. El proyecto
   * que llega de la sala vive en un archivo interno de la app (se reemplaza
   * con cada envío), así que el primer Guardar pregunta dónde y los envíos
   * siguientes del anfitrión siguen guardándose ahí.
   */
  let roomSavePath: string | undefined;
  onCleanup(onCollabRoom(() => (roomSavePath = undefined)));

  /** Android: el proyecto está guardado dentro de la app (carpeta Proyectos) */
  const isAppProject = (path: string) => /[\\/]Proyectos[\\/][^\\/]+\.pinocchio$/i.test(path);
  /** Android: ventana «Mis proyectos»; devuelve el elegido (o el traído del teléfono) */
  const [appProjectsChooser, setAppProjectsChooser] = createSignal<((path: string | undefined) => void) | undefined>();
  const chooseAppProject = () =>
    new Promise<string | undefined>((resolve) => {
      appProjectsChooser()?.(undefined);
      setAppProjectsChooser(() => resolve);
    });
  const answerAppProjects = (path: string | undefined) => {
    const pending = appProjectsChooser();
    setAppProjectsChooser(undefined);
    pending?.(path);
  };
  /** Android: guarda (si hace falta) y saca una copia del proyecto al teléfono o la comparte */
  const saveProjectCopyToPhone = async (share = false) => {
    if (!projectPath() || !isAppProject(projectPath()!) || (await hasUnsavedWork())) await handleSaveProject();
    const path = projectPath();
    if (!path || !isAppProject(path)) return;
    if (share) await shareFromApp(path, t("Compartir proyecto"));
    else await saveCopyToPhone(path, t("Guardar una copia en el teléfono"));
  };

  /** Guarda en el archivo del proyecto; sin archivo (o con `as`) lo pregunta */
  const handleSaveProject = async (as = false) => {
    if (!hasProjectWork()) {
      setStatusMessage(t("No hay nada que guardar: importa un modelo, elige un esqueleto o empieza un diseño"));
      return;
    }
    let path = as ? undefined : projectPath();
    // En Android, un proyecto guardado afuera de la app (o la recuperación) no se puede volver a escribir ahí
    if (IS_ANDROID && path && !isAppProject(path)) path = undefined;
    if (!path && IS_ANDROID) {
      const stem = (fileName() ?? (projectPath() ? baseName(projectPath()!) : t("Proyecto"))).replace(/\.[^.]+$/, "");
      const name = await askText({
        title: as ? t("Guardar como") : t("Guardar proyecto"),
        message: t("Nombre del proyecto (queda guardado en la app; para sacarlo, «Guardar una copia en el teléfono»)."),
        confirmLabel: t("Guardar"),
        input: { value: stem },
      });
      if (!name) return;
      path = await appProjectPath(name);
    }
    if (!path) {
      const stem = (fileName() ?? (status().on && !status().host ? t("proyecto de la sala") : "proyecto")).replace(/\.[^.]+$/, "");
      const chosen = await save({
        title: t("Guardar proyecto"),
        defaultPath: projectPath() ?? `${stem}.pinocchio`,
        filters: [{ name: t("Proyecto de Pinocchio"), extensions: ["pinocchio"] }],
      });
      if (!chosen) return;
      path = chosen.endsWith(".pinocchio") ? chosen : `${chosen}.pinocchio`;
    }
    try {
      // En una sala, lo guardado queda como «lo último que se vio en la sala»
      await captureIfInRoom();
      const saved = await busy(t("Guardando proyecto..."), () =>
        // El sketch abierto va con lo guardado (sigue abierto)
        invoke<ProjectSaved>("save_project", { path, ui: projectUi(), onlyIfChanged: false, design: cadUi.documentWithSketch() ?? null })
      );
      setProjectPath(path);
      registerPath();
      if (status().on && !status().host) roomSavePath = path;
      rememberRecent(path!);
      scheduleUnsavedCheck(0);
      setStatusMessage(t("Proyecto guardado: {name} ({mb} MB)", { name: baseName(path!), mb: (saved.bytes / 1e6).toFixed(1) }));
      // Lo guardado ya está a salvo: la recuperación vieja no debe ofrecerse al abrir la app
      invoke("clear_recovery").catch(() => {});
    } catch (e) {
      console.error("Save project error:", e);
      setStatusMessage(t("Error al guardar: {e}", { e: tBackend(String(e)) }));
    }
  };

  /** Abre un proyecto (`path`) o pregunta cuál; `recovered` = viene del archivo de recuperación */
  const handleOpenProject = async (path?: string, recovered = false, shared = false) => {
    if (blockedByTask()) return;
    // En una sala manda siempre el proyecto de la sala (se preguntó al entrar)
    if (!shared && !(await confirmDiscard(t("Abrir proyecto"), t("Se cierra el trabajo actual."), t("Abrir otro proyecto")))) return;
    if (!path && IS_ANDROID) {
      path = await chooseAppProject();
      if (!path) return;
    }
    if (!path) {
      const chosen = await open({
        title: t("Abrir proyecto"),
        filters: [{ name: t("Proyecto de Pinocchio"), extensions: ["pinocchio"] }],
      });
      if (!chosen) return;
      path = typeof chosen === "string" ? chosen : chosen[0];
    }
    let opened: ProjectOpened | undefined;
    setSwitching(true);
    setOpening(true);
    const stepBefore = pipeline.activeStep();
    try {
      opened = await busy(t("Abriendo proyecto..."), () => invoke<ProjectOpened>("open_project", { path }));
      // El diseño primero: la interfaz restaurada puede entrar a Diseñar, y
      // las piezas del recálculo anterior no deben mezclarse con los objetos nuevos
      cadUi.cancelSketch(false);
      await cad.reload();
      // Si mientras se recalculaba el diseño se eligió otro espacio, se respeta
      const chosen = pipeline.activeStep() !== stepBefore ? pipeline.activeStep() : undefined;
      await restoreProjectUi(opened.ui);
      if (chosen) pipeline.setActiveStep(chosen);
      // La lista guardada reemplazó a la sincronizada con el recálculo: las piezas que falten se suman
      untrack(syncDesignObjects);
      // Proyecto de antes de los objetos: su modelo pasa a ser uno
      await adoptCurrentModel();
      // La recuperación y la copia de la sala no son archivos del usuario: el
      // próximo Guardar pregunta dónde (en la sala, el que ya eligió ahí)
      setProjectPath(shared ? roomSavePath : recovered ? undefined : path);
      if (!recovered && !shared) {
        adoptFromRegistry(path);
        rememberRecent(path);
        // Recién abierto no hay cambios, aunque la interfaz rearmada no sea letra por letra la del archivo
        await invoke("project_mark_saved", { ui: projectUi() }).catch(() => {});
        scheduleUnsavedCheck(0);
      }
      // La copia de la sala queda sin guardar: cerrar o salir avisa
      if (shared) scheduleUnsavedCheck(0);
      setRecovery(undefined);
      setStatusMessage(shared ? t("Proyecto de la sala abierto") : recovered ? t("Sesión recuperada") : t("Proyecto abierto: {name}", { name: baseName(path) }));
    } catch (e) {
      console.error("Open project error:", e);
      if (opened) {
        // El backend ya tiene el proyecto nuevo pero la interfaz quedó a medias:
        // que el próximo Guardar pregunte dónde, así no pisa el archivo anterior
        setProjectPath(undefined);
        setStatusMessage(t("El proyecto se abrió con errores (guárdalo con otro nombre): {e}", { e: tBackend(String(e)) }));
      } else {
        setStatusMessage(t("Error al abrir: {e}", { e: tBackend(String(e)) }));
      }
    } finally {
      setSwitching(false);
      setOpening(false);
    }
  };

  /** Empieza de cero: sin modelo, esqueleto, animaciones ni historial */
  const handleNewProject = async () => {
    if (blockedByTask()) return;
    const discard = await confirmDiscard(
      t("Proyecto nuevo"),
      t("Se cierran el modelo, el esqueleto, las animaciones y el historial."),
      t("Empezar de cero")
    );
    if (!discard) return;
    setSwitching(true);
    try {
      await invoke("new_project");
      cadUi.cancelSketch(false);
      await cad.reload();
      clearSkeletonUi();
      // Un proyecto vacío y sin modelo deja la interfaz como al abrir la app
      await restoreProjectUi(JSON.stringify({ model: false }));
      setSceneStructure(undefined);
      setSceneMaterials([]);
      setMeshInfo({ vertices: 0, faces: 0, format: "" });
      setUvPreview("texture");
      setTextureEditor(undefined);
      setProjectPath(undefined);
      setStatusMessage(t("Proyecto nuevo"));
    } catch (e) {
      setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
    } finally {
      setSwitching(false);
    }
  };

  /** Descarta todo lo hecho sobre el modelo y vuelve al archivo importado */
  const handleRevertToOriginal = () =>
    undoable(async (done) => {
      const ok = await confirmAction({
        title: t("Volver al modelo original"),
        message: t("Se descarta todo lo hecho sobre el modelo: reparación, esqueleto, pesos, retopología, UV y animaciones."),
        confirmLabel: t("Descartar"),
        danger: true,
      });
      if (!ok) return;
      try {
        await invoke("revert_to_original");
        clearSkeletonUi();
        clearQuadMesh();
        setDiagnostics(undefined);
        setRepairResult(undefined);
        setCanUndoRepair(false);
        setCanUndoUnwrap(false);
        setMeshAnalysis(undefined);
        setSubdivideResult(undefined);
        setCanUndoPrintScale(false);
        setLastExport(undefined);
        done(t("Volver al modelo original"));
        setMeshData(await fetchMeshData());
        setStatusMessage(t("Modelo original restaurado"));
      } catch (e) {
        setStatusMessage(t("Error: {e}", { e: tBackend(String(e)) }));
      }
    });

  // ─── Importar animación (BVH) y retargeting ──────────────────────────────

  /** Mapeos guardados por esqueleto de origen: nombre del modelo → nombre del origen */
  const [retargetTemplates, setRetargetTemplates] = createPersisted<Record<string, Record<string, string>>>("retarget.templates", {});
  const [retargeting, setRetargeting] = createSignal<(RetargetRequest & { motion: SourceMotion }) | undefined>();
  const sourceSignature = (bones: { name: string }[]) => bones.map((b) => b.name).join("|");

  /** Elige un archivo con el diálogo del webview y devuelve su texto */
  const pickTextFile = (accept: string) =>
    new Promise<{ name: string; text: string } | null>((resolve) => {
      const input = document.createElement("input");
      input.type = "file";
      input.accept = accept;
      input.onchange = async () => {
        const file = input.files?.[0];
        resolve(file ? { name: file.name, text: await file.text() } : null);
      };
      input.oncancel = () => resolve(null);
      releaseButtonFocus();
      input.click();
    });

  /** Abre el mapeo del retargeting para un movimiento de origen (BVH o captura) */
  const openRetarget = (motion: SourceMotion, sourceName: string) => {
    const bones = rigBones();
    const { map, fromTemplate } = initialRetargetMap(motion.bones);
    setRetargeting({
      sourceName,
      source: motion.bones,
      target: bones,
      map,
      frames: motion.positions.length,
      fps: motion.fps,
      fromTemplate,
      motion,
    });
  };

  /** Mapeo del origen al esqueleto: la plantilla guardada para ese origen manda sobre el automático */
  const initialRetargetMap = (source: SkeletonBone[]): { map: RetargetMap; fromTemplate: boolean } => {
    const bones = rigBones();
    const saved = retargetTemplates()[sourceSignature(source)];
    if (!saved) return { map: autoMap(bones, source), fromTemplate: false };
    const sourceIndex = new Map(source.map((b, i) => [b.name, i]));
    const map: RetargetMap = new Map(
      bones.flatMap((b, j) => {
        const k = saved[b.name] === undefined ? undefined : sourceIndex.get(saved[b.name]);
        return k === undefined ? [] : [[j, k] as [number, number]];
      })
    );
    return { map, fromTemplate: true };
  };

  /** Cámara en vivo: el esqueleto sigue al actor (manda sobre la pose de las keys) */
  const [puppeteering, setPuppeteering] = createSignal(false);
  const togglePuppet = () => {
    if (puppeteering()) return setPuppeteering(false);
    if (rigBones().length === 0) {
      setStatusMessage(t("Primero elige o ajusta un esqueleto: la cámara mueve sus articulaciones"));
      return;
    }
    setPuppeteering(true);
  };
  createEffect(() => {
    if (!animating()) setPuppeteering(false);
  });

  const [capturing, setCapturing] = createSignal(false);
  const handleCapture = () => {
    if (rigBones().length === 0) {
      setStatusMessage(t("Primero elige o ajusta un esqueleto: la captura se pasa a sus articulaciones"));
      return;
    }
    setCapturing(true);
  };

  /**
   * Contactos de la captura → keys de fijado de las cadenas IK de las patas:
   * mientras el pie está apoyado queda quieto en el mundo (sin patinar)
   */
  const withContactPins = (clip: AnimationClip, motion: CaptureMotion, map: RetargetMap, target: SkeletonBone[], offset = 0) => {
    const chains = (rigSettings().ikChains ?? []).filter((c) => !c.disabled && ["twoBone", "fabrik", "ccd"].includes(c.solver));
    let out = clip;
    let pinned = 0;
    for (const [source, flags] of motion.contacts) {
      const joint = [...map].find(([, s]) => s === source)?.[0];
      const chain = joint === undefined ? undefined : chains.find((c) => c.joints.includes(target[joint].name));
      if (!chain) continue;
      pinned++;
      // Solo el tramo usado, desde el cuadro 0 del clip
      const used = flags.slice(offset, offset + clip.end - clip.start + 1);
      used.forEach((on, f) => {
        if (f === 0 || on !== used[f - 1]) out = insertScalarKey(out, chain.id, "pin", f, on ? 1 : 0, "step");
      });
    }
    return { clip: out, pinned };
  };

  const handleImportBvh = async () => {
    const bones = rigBones();
    if (bones.length === 0) {
      setStatusMessage(t("Primero elige o ajusta un esqueleto: la animación se pasa a sus articulaciones"));
      return;
    }
    const picked = await pickTextFile(".bvh");
    if (!picked) return;
    try {
      openRetarget(bvhMotion(parseBvh(picked.text)), picked.name);
    } catch (e) {
      setStatusMessage(t("No se pudo leer {name}: {e}", { name: picked.name, e: tBackend(e instanceof Error ? e.message : String(e)) }));
    }
  };

  const confirmRetarget = async (result: { map: RetargetMap; rootMotion: boolean; name: string; saveTemplate: boolean; range: [number, number] }) => {
    const request = retargeting();
    setRetargeting(undefined);
    if (!request) return;
    if (result.saveTemplate) {
      const byName: Record<string, string> = {};
      for (const [j, k] of result.map) byName[request.target[j].name] = request.source[k].name;
      setRetargetTemplates({ ...retargetTemplates(), [sourceSignature(request.source)]: byName });
    }
    try {
      let clip = retargetClip(request.target, request.motion, result.map, { rootMotion: result.rootMotion, name: result.name, range: result.range });
      let note = "";
      if ("contacts" in request.motion) {
        const pins = withContactPins(clip, request.motion as CaptureMotion, result.map, request.target, result.range[0]);
        clip = pins.clip;
        note = pins.pinned > 0 ? t(", pies fijados en {n} patas", { n: pins.pinned }) : t(". Crea el rig automático (IK) para que los pies no patinen");
      }
      const before = clips();
      await history.execute(t("Importar animación: {name}", { name: clip.name }), {
        kind: "clips",
        data: { before, after: [...before, clip], activeBefore: activeClipId(), activeAfter: clip.id },
      });
      setFrame(clip.start);
      pipeline.setActiveStep("animate");
      setStatusMessage(t("Animación importada: {name} ({frames} cuadros, {joints} articulaciones){note}", { name: clip.name, frames: clip.end - clip.start + 1, joints: clip.tracks.length, note }));
    } catch (e) {
      console.error("Retarget error:", e);
      setStatusMessage(t("No se pudo pasar la animación al esqueleto: {e}", { e: tBackend(e instanceof Error ? e.message : String(e)) }));
    }
  };

  /** Los últimos archivos abiertos, en el menú Archivo; los que ya no existen se descartan al fallar */
  const recentMenuItems = (): MenuEntry[] => {
    const recent = recentFiles();
    if (recent.length === 0) return [];
    return [
      { separator: true },
      { header: t("Recientes") },
      ...recent.slice(0, 5).map((path): MenuEntry => ({ label: baseName(path), onSelect: () => void openRecent(path) })),
      { separator: true },
    ];
  };
  const openRecent = async (path: string) => {
    if (/\.pinocchio$/i.test(path)) await handleOpenProject(path);
    else await handleLoad({ files: [path] });
    // Si el archivo se movió o se borró, sale de la lista
    const missing = await invoke<ModelPeek>("peek_model", { path }).then(() => false, () => true);
    if (missing) forgetRecent(path);
  };

  // Arrastrar archivos sobre la ventana: un proyecto lo abre; un modelo (con sus texturas) lo importa
  const [dropping, setDropping] = createSignal(false);
  let unlistenDrop: (() => void) | undefined;
  onCleanup(() => unlistenDrop?.());
  onMount(async () => {
    try {
      unlistenDrop = await getCurrentWebview().onDragDropEvent((event) => {
        const e = event.payload;
        if (e.type === "enter" || e.type === "over") setDropping(!blockedByTask() && !settingsOpen());
        else if (e.type === "leave") setDropping(false);
        else if (e.type === "drop") {
          const wasDropping = dropping();
          setDropping(false);
          if (wasDropping && e.paths.length > 0) void handleLoad({ projects: true, files: e.paths });
        }
      });
    } catch {
      // Sin backend (vista previa en el navegador) no hay arrastre de archivos del sistema
    }
  });

  const fileMenuItems = (): MenuEntry[] => [
    { label: t("Nuevo proyecto"), shortcut: "Ctrl+N", onSelect: () => handleNewProject() },
    { label: t("Abrir proyecto…"), shortcut: "Ctrl+O", onSelect: () => handleOpenProject() },
    ...recentMenuItems(),
    { label: t("Guardar"), shortcut: "Ctrl+S", disabled: !hasProjectWork(), onSelect: () => handleSaveProject() },
    { label: t("Guardar como…"), shortcut: "Ctrl+Shift+S", disabled: !hasProjectWork(), onSelect: () => handleSaveProject(true) },
    ...(IS_ANDROID
      ? [
          { label: t("Guardar una copia en el teléfono…"), disabled: !hasProjectWork(), onSelect: () => void saveProjectCopyToPhone() },
          { label: t("Compartir proyecto…"), disabled: !hasProjectWork(), onSelect: () => void saveProjectCopyToPhone(true) },
        ]
      : []),
    { separator: true },
    { label: t("Importar modelo…"), shortcut: "Ctrl+I", onSelect: () => handleLoad() },
    { label: t("Importar animación (BVH)…"), disabled: !skeletonData(), onSelect: () => void handleImportBvh() },
    { label: t("Capturar movimiento de un video…"), disabled: !skeletonData(), onSelect: handleCapture },
    { label: t("Exportar…"), disabled: !hasWork() && !hasDesignBody(), onSelect: openExport },
    { label: t("Volver al modelo original…"), disabled: !meshLoaded(), onSelect: () => handleRevertToOriginal() },
    { separator: true },
    { label: t("Configuración…"), onSelect: () => setSettingsOpen(true) },
  ];

  // Editar, Vista y Malla: las mismas acciones de los atajos y paneles, a la mano en la barra
  const canUndoNow = () => (inDesign() ? (cadUi.session() ? cadUi.sketchHistory().undo > 0 : cad.canUndo()) : history.canUndo());
  const canRedoNow = () => (inDesign() ? (cadUi.session() ? cadUi.sketchHistory().redo > 0 : cad.canRedo()) : history.canRedo());
  const editMenuItems = (): MenuEntry[] => [
    { label: t("Deshacer"), shortcut: "Ctrl+Z", disabled: !canUndoNow(), onSelect: undo },
    { label: t("Rehacer"), shortcut: "Ctrl+Shift+Z", disabled: !canRedoNow(), onSelect: redo },
    { separator: true },
    { label: t("Seleccionar todo"), shortcut: "A", disabled: !cloudEditing() && !rigging(), onSelect: () => (cloudEditing() ? scanCloud.select("all") : handleSelectCommand("all")) },
    { label: t("No seleccionar nada"), shortcut: "Alt+A", disabled: !cloudEditing() && !rigging(), onSelect: () => (cloudEditing() ? scanCloud.select("none") : handleSelectCommand("none")) },
    { label: t("Invertir la selección de la nube"), shortcut: "Ctrl+I", disabled: !cloudEditing(), onSelect: () => scanCloud.select("invert") },
    { separator: true },
    { label: t("Copiar pose"), shortcut: "Ctrl+C", disabled: !animating(), onSelect: handleCopyPose },
    { label: t("Pegar pose"), shortcut: "Ctrl+V", disabled: !animating(), onSelect: () => handlePastePose(false) },
    { label: t("Pegar pose espejada"), shortcut: "Ctrl+Shift+V", disabled: !animating(), onSelect: () => handlePastePose(true) },
    { separator: true },
    { label: t("Borrar la selección"), shortcut: "Supr", disabled: !cloudEditing() && !animating(), onSelect: () => (cloudEditing() ? scanCloud.deleteSelection() : handleDeleteKeys()) },
  ];
  const viewMenuItems = (): MenuEntry[] => {
    const v3d = !showCad();
    const view = (name: string) => () => viewerRef?.setView(name);
    return [
      { label: t("Ver todo"), shortcut: "Inicio", disabled: !v3d, onSelect: () => viewerRef?.resetView() },
      { label: t("Centrar en la selección"), shortcut: ".", disabled: !v3d, onSelect: () => viewerRef?.focusSelection() },
      { separator: true },
      { header: t("Vistas") },
      { label: t("Frontal"), shortcut: "1", disabled: !v3d, onSelect: view("front") },
      { label: t("Trasera"), shortcut: "Ctrl+1", disabled: !v3d, onSelect: view("back") },
      { label: t("Derecha"), shortcut: "3", disabled: !v3d, onSelect: view("right") },
      { label: t("Izquierda"), shortcut: "Ctrl+3", disabled: !v3d, onSelect: view("left") },
      { label: t("Superior"), shortcut: "7", disabled: !v3d, onSelect: view("top") },
      { label: t("Inferior"), shortcut: "Ctrl+7", disabled: !v3d, onSelect: view("bottom") },
      { label: t("Cuatro vistas"), shortcut: "Ctrl+Alt+Q", checked: quadView(), disabled: !v3d, onSelect: () => setQuadView(!quadView()) },
      { separator: true },
      { label: t("Alambre"), shortcut: "Shift+Z", checked: viewSettings().showWireframe, disabled: !v3d, onSelect: () => setViewSettings((prev) => ({ ...prev, showWireframe: !prev.showWireframe })) },
      { label: t("Rayos X"), shortcut: "Alt+Z", checked: !!viewSettings().xray, disabled: !v3d, onSelect: () => setViewSettings((prev) => ({ ...prev, xray: !prev.xray })) },
      { separator: true },
      { header: t("Ajuste al mover") },
      { label: t("Sin ajuste"), checked: gizmoSnap() === "off", disabled: !v3d, onSelect: () => setGizmoSnap("off") },
      { label: t("A la grilla"), checked: gizmoSnap() === "grid", disabled: !v3d, onSelect: () => setGizmoSnap("grid") },
      { label: t("A los vértices"), checked: gizmoSnap() === "vertex", disabled: !v3d, onSelect: () => setGizmoSnap("vertex") },
      { separator: true },
      { label: t("Mostrar el panel derecho"), shortcut: "N", checked: showContextPanel(), onSelect: () => setShowContextPanel(!showContextPanel()) },
      { label: t("Pantalla completa"), shortcut: "F11", checked: windowFullscreen(), onSelect: () => void toggleFullscreen() },
    ];
  };
  const meshMenuItems = (): MenuEntry[] => {
    const step = (id: PipelineStepId) => () => pipeline.setActiveStep(id);
    const off = !meshLoaded() || inDesign();
    return [
      { label: t("Estructura"), disabled: off, onSelect: step("structure") },
      { label: t("Reparar"), disabled: off, onSelect: step("repair") },
      { label: t("Remallar"), disabled: off, onSelect: step("remesh") },
      { label: t("UV / Piel"), disabled: off, onSelect: step("uv") },
      { label: t("Materiales"), disabled: off, onSelect: step("materials") },
    ];
  };

  // Guardado automático: al archivo del proyecto, o al de recuperación si aún
  // no tiene. Apagado, igual se deja una copia de recuperación cada 5 minutos
  // por si la app se cierra mal (se borra al guardar o al cerrar sin cambios)
  const RECOVERY_MINUTES = 5;
  let lastAutosave = Date.now();
  let autosaving = false;
  /** `now`: sin esperar los minutos (Android al pasar a segundo plano) */
  const runAutosave = async (now = false) => {
    const settings = autosave();
    if (autosaving || !hasProjectWork() || isProcessing() || progress() || switching()) return;
    const minutes = settings.enabled ? settings.minutes : RECOVERY_MINUTES;
    if (!now && Date.now() - lastAutosave < minutes * 60_000) return;
    autosaving = true;
    lastAutosave = Date.now();
    try {
      // En Android solo se reescribe un proyecto de la app (no la copia de un archivo traído)
      const toProject = settings.enabled && projectPath() && (!IS_ANDROID || isAppProject(projectPath()!));
      const path = toProject ? projectPath()! : await invoke<string>("recovery_project_path");
      const saved = await invoke<ProjectSaved>("save_project", { path, ui: projectUi(), onlyIfChanged: true, design: cadUi.documentWithSketch() ?? null });
      if (saved.written && settings.enabled) {
        const time = new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
        setStatusMessage(toProject ? t("Guardado automático a las {time}", { time }) : t("Guardado automático (recuperación) a las {time}", { time }));
      }
    } catch (e) {
      console.error("Autosave error:", e);
    } finally {
      autosaving = false;
    }
  };
  const autosaveTimer = setInterval(() => void runAutosave(), 15_000);
  onCleanup(() => clearInterval(autosaveTimer));
  // Android puede cerrar la app sin avisar cuando pasa a segundo plano: se guarda ahí mismo
  if (IS_ANDROID) {
    const onHidden = () => document.visibilityState === "hidden" && void runAutosave(true);
    document.addEventListener("visibilitychange", onHidden);
    onCleanup(() => document.removeEventListener("visibilitychange", onHidden));
    setFileNotifier(setStatusMessage);
    setExportChooser(async (name) => {
      const answer = await confirmChoices({
        title: t("Exportar {name}", { name }),
        message: t("Guardarlo en una carpeta del teléfono (Descargas, Drive…) o mandarlo a otra app (WhatsApp, correo…)."),
        confirmLabel: t("Compartir"),
        altLabel: t("Guardar en el teléfono…"),
      });
      return answer === null ? null : answer.__alt ? "save" : "share";
    });
    const stopExports = onAndroidExport();
    onCleanup(() => void stopExports.then((stop) => stop()));
    // «Abrir con Pinocchio» desde otra app (Descargas, WhatsApp, Drive…): al
    // arrancar y cada vez que la app vuelve al frente. Si hay una tarea en
    // curso, el archivo espera en el lado de Android hasta la próxima vez
    let receiving = false;
    const receiveOpened = async () => {
      const formats = supportedFormats();
      if (!formats || receiving || blockedByTask()) return;
      receiving = true;
      try {
        const allowed = ["pinocchio", ...formats.import.flatMap((f) => f.extensions), ...CAD_FILE_EXTENSIONS, ...TEXTURE_FILE_EXTENSIONS];
        const files = await takeOpenedFiles(allowed);
        if (files.length > 0) await handleLoad({ projects: true, files });
      } finally {
        receiving = false;
      }
    };
    createEffect(on(supportedFormats, (formats) => formats && void receiveOpened()));
    const onVisible = () => document.visibilityState === "visible" && void receiveOpened();
    document.addEventListener("visibilitychange", onVisible);
    onCleanup(() => document.removeEventListener("visibilitychange", onVisible));
  }

  // Cerrar la ventana con cambios sin guardar pregunta antes. Sin nada
  // pendiente, la recuperación ya no hace falta
  let unlistenClose: (() => void) | undefined;
  onCleanup(() => unlistenClose?.());
  onMount(async () => {
    try {
      unlistenClose = await getCurrentWindow().onCloseRequested(async (event) => {
        if (await hasUnsavedWork()) {
          const ok = await askUnsaved(t("Cerrar Pinocchio"), t("Hay cambios sin guardar (si cierras sin guardar, queda la última copia de recuperación)."), t("Cerrar sin guardar"));
          if (!ok) event.preventDefault();
          return;
        }
        await invoke("clear_recovery").catch(() => {});
      });
    } catch {
      // Sin backend (vista previa) no hay ventana de Tauri
    }
  });

  // Versión nueva en GitHub: se busca al rato de abrir (no en desarrollo, que
  // tiene la versión 0.1.0 de tauri.conf.json); antes de reiniciar para
  // instalarla, lo mismo que al cerrar con cambios sin guardar
  setBeforeRestart(async () =>
    !(await hasUnsavedWork()) ||
    askUnsaved(
      t("Reiniciar para actualizar"),
      t("Hay cambios sin guardar (si reinicias sin guardar, queda la última copia de recuperación, que se ofrece al volver a abrir)."),
      t("Reiniciar sin guardar"),
    ),
  );
  onMount(() => {
    if (import.meta.env.DEV || IS_ANDROID || !updateSettings().check) return;
    const timer = setTimeout(() => void checkForUpdate(), 8000);
    onCleanup(() => clearTimeout(timer));
  });

  // Ningún error asíncrono queda mudo: si nadie lo atrapó, va a la barra de estado
  const onUnhandled = (e: PromiseRejectionEvent) => {
    console.error("Unhandled rejection:", e.reason);
    setStatusMessage(t("Error: {e}", { e: tBackend(e.reason instanceof Error ? e.reason.message : String(e.reason)) }));
  };
  window.addEventListener("unhandledrejection", onUnhandled);
  onCleanup(() => window.removeEventListener("unhandledrejection", onUnhandled));

  // Al abrir la app sin modelo: ofrecer la última recuperación
  onMount(async () => {
    try {
      setRecovery((await invoke<RecoveryInfo | null>("recovery_info")) ?? undefined);
    } catch {
      // Sin backend (vista previa) no hay recuperación
    }
  });

  /** Ítems propios del menú del clic derecho en el visor */
  const viewportMenuItems = (): MenuEntry[] => {
    const view = viewSettings();
    const toggle = (key: "showMesh" | "showWireframe" | "showSkeleton" | "showWeights") =>
      setViewSettings((prev) => ({ ...prev, [key]: !prev[key] }));
    const items: MenuEntry[] = [
      { header: t("Mostrar") },
      { label: t("Malla"), checked: view.showMesh, onSelect: () => toggle("showMesh") },
      { label: t("Wireframe"), checked: view.showWireframe, onSelect: () => toggle("showWireframe") },
      { label: t("Grilla"), checked: showGrid(), onSelect: () => handleToggleVisibility("grid") },
    ];
    if (skeletonLoaded()) items.push({ label: t("Esqueleto"), checked: view.showSkeleton, onSelect: () => toggle("showSkeleton") });
    if (skeletonLoaded()) {
      items.push({ label: autorigComplete() ? t("Pesos") : t("Influencia estimada"), checked: view.showWeights, onSelect: () => toggle("showWeights") });
    }
    items.push({ label: t("Rayos X"), shortcut: "Alt+Z", checked: view.xray === true, onSelect: () => setViewSettings((prev) => ({ ...prev, xray: !prev.xray })) });
    const removable: MenuEntry[] = [];
    if (skeletonLoaded()) removable.push({ label: t("Borrar esqueleto"), danger: true, onSelect: () => handleDeleteNode("skeleton") });
    if (quadMeshLoaded()) removable.push({ label: t("Borrar retopología"), danger: true, onSelect: () => handleDeleteNode("quadmesh") });
    if (removable.length > 0) items.push({ separator: true }, ...removable);
    return items;
  };

  /** Un plano 2D o algo suyo, desde el Outliner (`drawing-<id>[:elemento]`) */
  const drawingNode = (nodeId: string) => parseElementNode(nodeId);
  /** «+» del grupo Planos 2D: un plano nuevo, abierto con su hoja */
  const handleAddNode = (groupId: string) => {
    if (groupId !== "group-drawings") return;
    if (!inDesign()) pipeline.openWorkspace("design");
    let id: number | undefined;
    void Promise.resolve(cad.commit((d) => void (id = addDrawing(d)))).then(() => id !== undefined && cadUi.openDrawing(id, { kind: "sheet" }));
  };

  /**
   * Botón de imprimir de una pieza en el Outliner: pasa a ser la activa y se
   * abre Fabricar (que le arma la malla). Si ya estaba entre las elegidas con
   * Ctrl o Mayús, las demás siguen elegidas.
   */
  const handleFabricateNode = async (nodeId: string) => {
    const object = objectOfNode(nodeId);
    if (!object) return;
    const chosen = [activeObjectId(), ...extraObjects()].filter((id): id is number => id !== undefined);
    setExtraObjects(chosen.includes(object.id) ? chosen.filter((id) => id !== object.id) : []);
    await activateObject(object.id, false);
    if (activeObjectId() !== object.id) return;
    pipeline.openWorkspace("print");
  };

  const handleSelectNode = (nodeId: string, add = false) => {
    const dn = drawingNode(nodeId);
    if (dn) {
      if (!inDesign()) pipeline.openWorkspace("design");
      cadUi.openDrawing(dn.drawing, dn.element);
      return;
    }
    // Instancia comprada del ensamble: se elige como en el visor
    const instance = instanceOfNode(nodeId);
    if (instance !== undefined) return cadUi.asmPick(instance, add);
    // Lo del diseño se elige en Diseñar
    const plane = nodeId.startsWith("plane-") ? (nodeId.slice(6) as "xy" | "xz" | "yz") : undefined;
    const feature = cadFeatureOfNode(nodeId);
    if (plane || feature !== undefined) {
      if (!inDesign()) pipeline.openWorkspace("design");
      if (plane) cadUi.pickToggle({ kind: "plane", plane }, false);
      else if (feature !== undefined) cad.select(cad.selected() === feature ? undefined : feature);
      return;
    }
    // Un objeto pasa a ser el activo: las herramientas del espacio actúan sobre él
    const object = objectOfNode(nodeId);
    // Con Ctrl o Mayús se suma (o se quita) de los elegidos sin cambiar el activo
    if (object && add && activeObjectId() !== undefined && object.id !== activeObjectId()) {
      setExtraObjects((list) => (list.includes(object.id) ? list.filter((i) => i !== object.id) : [...list, object.id]));
      return;
    }
    // Tachada: se eligen las piezas que salieron de ella
    if (isCadObject(object) && replacedObject(object)) {
      const pieces = piecesObjects(object.source.part);
      if (!pieces.length) return;
      setExtraObjects(pieces.slice(1).map((x) => x.id));
      void activateObject(pieces[0].id);
      return;
    }
    if (object) {
      setExtraObjects([]);
      if (isCadObject(object) && inDesign()) {
        // Pieza de otra pestaña: se va a esa pestaña
        const other = otherTab(object);
        if (other) {
          void changeDesignTabs(cad, cadUi, "cad_tab_activate", { id: other.id });
          return;
        }
        cadUi.setOpenPart(partKey(object.source.part));
        pipeline.setActiveStep("design_part");
      }
      void activateObject(object.id);
      return;
    }
    if (nodeId.startsWith("node-")) {
      const index = Number(nodeId.slice(5));
      setExtraFileNodes([]);
      setSelectedFileNode(selectedFileNode() === index ? undefined : index);
      return;
    }
    if (nodeId.startsWith("qobj-")) {
      const index = Number(nodeId.slice(5));
      // Los objetos son de la malla de quads: si no está a la vista, se la muestra
      if (!displayQuad()) setShowQuadMesh(true);
      setExtraFileNodes([]);
      setSelectedFileNode(selectedFileNode() === index && displayQuad() ? undefined : index);
      return;
    }
    if (nodeId.startsWith("bone-")) {
      const index = parseInt(nodeId.replace("bone-", ""));
      setViewSettings((prev) => ({ ...prev, selectedBone: index }));
      viewerRef?.selectBone(index);
    }
  };

  // ═══════════════════════════════════════════════════════════════════════════
  // RENDER
  // ═══════════════════════════════════════════════════════════════════════════

  return (
    <div class="flex flex-col h-full w-full overflow-hidden bg-bg-darker">
      <CollabOverlay />
      {/* Sin marco alrededor: maximizada o en pantalla completa ni el borde (es pantalla perdida) */}
      <div class="flex flex-col flex-1 min-h-0 overflow-hidden bg-bg" classList={{ "border border-border": !windowMaximized() && !windowFullscreen() }}>
        {/* Header */}
        <Header
          title="Pinocchio"
          onToggleChat={() => setChatOpen(!chatOpen())}
          chatOpen={chatOpen()}
          aiStatus={
            <>
              <CollabBadge />
              <LiveAiBadge cad={cad} />
            </>
          }
          fps={showFps() ? fps() : undefined}
          fileName={projectPath() ? baseName(projectPath()!) : fileName()}
          unsaved={unsaved()}
          fileMenu={fileMenuItems}
          menus={[
            { label: t("Editar"), items: editMenuItems },
            { label: t("Vista"), items: viewMenuItems },
            { label: t("Malla"), items: meshMenuItems },
          ]}
          onOpenSettings={() => setSettingsOpen(true)}
          workspace={pipeline.workspace()?.id}
          onWorkspace={pipeline.openWorkspace}
          exporting={pipeline.activeStep() === "export"}
          onExport={openExport}
          hasModel={meshLoaded() || hasDesignBody()}
          canExport={hasWork() || hasDesignBody()}
        />

        {/* Main Content */}
        <div class="flex flex-1 min-h-0 overflow-hidden">
          {/* Chat con la IA, acoplado a la izquierda */}
          <Show when={collabPanelOpen()}>
            <CollabPanel
              onClose={() => setCollabPanelOpen(false)}
              onAskAi={(text) => { setChatPrefill({ id: Date.now(), text, images: [] }); setChatOpen(true); }}
            />
          </Show>
          <Show when={chatOpen()}>
            <AiChatPanel onClose={() => setChatOpen(false)} prefill={chatPrefill()} />
          </Show>

          {/* Toolbar */}
          <Toolbar
            tools={tools()}
            disabledReason={toolDisabledReason}
            activeTool={activeTool()}
            onToolChange={(tool) => useTool(tool)}
            onResetView={showCad() ? undefined : () => viewerRef?.resetView()}
            toolsMount={showCad() ? setCadToolsMount : undefined}
            canUndo={inDesign() ? (cadUi.session() ? cadUi.sketchHistory().undo > 0 : cad.canUndo()) : history.canUndo()}
            canRedo={inDesign() ? (cadUi.session() ? cadUi.sketchHistory().redo > 0 : cad.canRedo()) : history.canRedo()}
            onUndo={undo}
            onRedo={redo}
          />

          {/* Viewport y, al animar, la línea de tiempo debajo */}
          <div class="flex flex-col flex-1 min-w-0 min-h-0">
          <div ref={splitRef} class="flex flex-1 min-w-0 min-h-0">
          {/* Biblioteca maker a la izquierda del visor (Diseñar) */}
          <Show when={inDesign() && cadUi.libraryOpen()}>
            <div class="shrink-0 min-w-0 w-72 border-r border-border">
              <MakerLibraryPanel store={cad} ui={cadUi} actions={designActions} onClose={() => cadUi.setLibraryOpen(false)} />
            </div>
          </Show>
          {/* Editor del ensamble a la izquierda del visor (Diseñar, pestaña de ensamble) */}
          <Show when={inDesign() && cadUi.assemblyMode() && cadUi.asmEditorOpen()}>
            <div class="shrink-0 min-w-0 w-80 border-r border-border">
              <AssemblyEditor store={cad} ui={cadUi} onClose={() => cadUi.setAsmEditorOpen(false)} />
            </div>
          </Show>
          {/* Editor de pose y rig a la izquierda del visor */}
          <Show when={rigEditorVisible()}>
            <div class="shrink-0 min-w-0 border-r border-border" style={{ width: `${100 * rigEditorFraction()}%` }}>
              <RigEditor tab={rigEditorTab()} onTab={setRigEditorTab} onClose={() => setRigEditorOpen(false)} panels={rigEditorPanels} />
            </div>
            <div class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-accent/50 transition-colors" onPointerDown={resizeRigEditor} />
          </Show>
          {/* Editor de esqueleto a la izquierda del visor */}
          <Show when={skeletonEditorVisible()}>
            <div class="shrink-0 min-w-0 border-r border-border" style={{ width: `${100 * skeletonEditorFraction()}%` }}>
              <SkeletonEditor
                tab={skeletonEditorTab()}
                onTab={setSkeletonEditorTab}
                onClose={() => setSkeletonEditorOpen(false)}
                panels={skeletonEditorPanels}
                bones={skeletonData()?.bones.length}
              />
            </div>
            <div class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-accent/50 transition-colors" onPointerDown={resizeSkeletonEditor} />
          </Show>
          {/* Materiales a la izquierda del visor */}
          <Show when={materialEditorVisible()}>
            <div class="shrink-0 min-w-0 border-r border-border" style={{ width: `${100 * (materialEditorTab() === "textures" ? editorFraction() : materialEditorFraction())}%` }}>
              <MaterialEditorPanel
                tab={materialEditorTab()}
                onTab={(tab) => {
                  if (tab === "textures" && !textureEditor()) {
                    const first = selectedNodePrimitives().find((p) => p.material !== null)?.material;
                    setTextureEditor({ material: first ?? 0, slot: "base" });
                  }
                  setMaterialEditorTab(tab);
                }}
                onClose={closeMaterialArea}
                textures={
                  <Show when={textureEditor()}>
                    {(selection) => (
                      <TextureEditor
                        materials={editorMaterials()}
                        mesh={displayQuad() ? quadMeshData() : meshData()}
                        selection={selection()}
                        onSelect={setTextureEditor}
                        target={quadMeshData() && !quadForced() ? (displayQuad() ? "quad" : "original") : undefined}
                        onTargetChange={(t) => setShowQuadMesh(t === "quad")}
                        onClose={closeMaterialArea}
                        onExport={handleTextureExport}
                        onImport={handleTextureImport}
                        onEditExternally={IS_ANDROID ? undefined : handleTextureEditExternally}
                        external={externalEdit()}
                        onStopExternal={stopExternalEdit}
                      />
                    )}
                  </Show>
                }
                nodeName={(() => {
                  const picked = pickedNodes();
                  if (picked.length > 1) return t("{n} partes elegidas", { n: picked.length });
                  if (displayQuad()) return picked.length === 1 ? quadObjectName(picked[0]) : undefined;
                  const node = picked.length === 1 ? sceneStructure()?.nodes[picked[0]] : undefined;
                  return node ? node.name || t("nodo {n}", { n: picked[0] }) : undefined;
                })()}
                faces={{
                  active: faceMode(),
                  count: pickedFaces().length,
                  onToggle: () => setFaceMode((on) => !on),
                  onClear: () => setPickedFaces([]),
                  onAll: allFaces,
                  onInvert: invertFaces,
                  onAssign: assignFaces,
                }}
                nodePrimitives={selectedNodePrimitives()}
                onlySelected={pickedNodes().length > 0}
                actions={materialActions()}
                skinMaterials={skinMaterialInfos()}
                onEditSkin={editSkinMaterial}
                target={displayQuad() ? "quad" : "original"}
                canChooseTarget={!!quadMeshData() && !quadForced()}
                onTarget={(target) => setShowQuadMesh(target === "quad")}
              />
            </div>
            <div class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-accent/50 transition-colors" onPointerDown={(e) => (materialEditorTab() === "textures" ? resizeEditor(e) : resizeMaterialEditor(e))} />
          </Show>
          {/* Orizon3D a la izquierda del visor */}
          <Show when={scanEditorVisible()}>
            <div class="shrink-0 min-w-0 border-r border-border" style={{ width: `${100 * scanEditorFraction()}%` }}>
              <ScanEditor
                tab={scanEditorTab()}
                onTab={setScanEditorTab}
                onClose={() => setScanEditorOpen(false)}
                cloud={scanCloud}
                onCreateModel={handleScanModel}
                onRepair={() => pipeline.setActiveStep("repair")}
                hasModel={meshLoaded()}
                isProcessing={isProcessing()}
              />
            </div>
            <div class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-accent/50 transition-colors" onPointerDown={resizeScanEditor} />
          </Show>
          {/* Opciones del render a la izquierda del visor */}
          <Show when={renderEditorVisible()}>
            <div class="shrink-0 min-w-0 border-r border-border" style={{ width: `${100 * renderEditorFraction()}%` }}>
              <RenderEditor
                settings={renderSettings()}
                onSettingsChange={setRenderSettings}
                onPreviewCamera={previewRenderCamera}
                viewSize={renderViewSize()}
                busy={renderProgress() !== undefined}
                animation={renderAnimationInfo()}
                onClose={() => setRenderEditorOpen(false)}
              />
            </div>
            <div class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-accent/50 transition-colors" onPointerDown={resizeRenderEditor} />
          </Show>
          {/* Herramientas de Fabricar a la izquierda del visor */}
          <Show when={printEditorVisible()}>
            <div class="shrink-0 min-w-0 border-r border-border" style={{ width: `${100 * printEditorFraction()}%` }}>
              <FabricarEditor
                {...fabProps()}
                tab={printEditorTab()}
                onTab={openPrintEditor}
                onClose={() => setPrintEditorOpen(false)}
                slicer={{
                  settings: printPrep().slicer ?? defaultSlicer,
                  onSettings: (slicer) => setPrintPrep({ ...printPrep(), slicer }),
                  plateInput: () => ({ ...prepPlateInput(printPrep(), printPresets()), objects: plateObjects() }),
                  plateCount: platePreview()?.plates.length,
                  disabled: isProcessing() || !meshLoaded(),
                  confirm: confirmAction,
                  orientAuto: printPrep().plate.orient,
                  onOrientAuto: (orient) => setPrintPrep({ ...printPrep(), plate: { ...printPrep().plate, orient } }),
                }}
                resin={{
                  printerId: isResinId(printPrep().slicer?.printer) ? printPrep().slicer?.printer : undefined,
                  prep: printPrep().resin ?? defaultResinPrep,
                  onPrep: (resin) => setPrintPrep({ ...printPrep(), resin }),
                }}
              />
            </div>
            <div class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-orange/50 transition-colors" onPointerDown={resizePrintEditor} />
          </Show>
          {/* Editor de texturas a la izquierda del visor */}
          <Show when={!inMaterialsWorkspace() ? textureEditor() : undefined}>
            {(selection) => (
              <>
                <div class="shrink-0 min-w-0" style={{ width: `${100 * editorFraction()}%` }}>
                  <TextureEditor
                    materials={editorMaterials()}
                    mesh={displayQuad() ? quadMeshData() : meshData()}
                    selection={selection()}
                    onSelect={setTextureEditor}
                    target={quadMeshData() && !quadForced() ? (displayQuad() ? "quad" : "original") : undefined}
                    onTargetChange={(t) => setShowQuadMesh(t === "quad")}
                    onClose={() => setTextureEditor(undefined)}
                    onExport={handleTextureExport}
                    onImport={handleTextureImport}
                    onEditExternally={IS_ANDROID ? undefined : handleTextureEditExternally}
                    external={externalEdit()}
                    onStopExternal={stopExternalEdit}
                  />
                </div>
                <div
                  class="shrink-0 w-1 cursor-col-resize bg-border hover:bg-accent/50 transition-colors"
                  onPointerDown={resizeEditor}
                />
              </>
            )}
          </Show>
          <div class="relative flex-1 min-w-0 min-h-0" ref={renderHost}>
            {/* Vista previa del render encima del visor, justo sobre el marco (como la ventana de render de Blender) */}
            <Show when={inRender() ? renderPreview() : undefined}>
              {(preview) => (
                <div
                  class="absolute z-20"
                  style={{
                    left: `${preview().x}px`,
                    top: `${preview().y}px`,
                    width: `${preview().w}px`,
                    height: `${preview().h}px`,
                    "box-shadow": "0 0 0 9999px rgba(0,0,0,0.4)",
                    "background-color": "#fff",
                    "background-image": "conic-gradient(#ccc 25%, #fff 0 50%, #ccc 0 75%, #fff 0)",
                    "background-size": "16px 16px",
                  }}
                >
                  <img src={preview().url} alt={t("Vista previa")} class="block w-full h-full" />
                  <button
                    type="button"
                    aria-label={t("Cerrar la vista previa")}
                    title={t("Cerrar")}
                    class="absolute top-2 right-2 flex items-center justify-center w-7 h-7 rounded-full bg-red-600 text-white shadow-lg hover:bg-red-500 cursor-pointer"
                    onClick={closeRenderPreview}
                  >
                    <Icons.X size={16} />
                  </button>
                </div>
              )}
            </Show>
            <Show when={inRender()}>
              <CameraPad onMove={panRenderCamera} />
            </Show>
            <Viewport
              onViewerReady={handleViewerReady}
              onFpsUpdate={setFps}
              onPlacementPick={handlePlacementPick}
              brickPicking={bricksVisible()}
              onBrickPick={(hit) => void pickBrick(hit)}
              nodePicking={["prepare", "materials"].includes(pipeline.workspace()?.id ?? "") && !animating()}
              onNodesPicked={pickNodes}
              facePicking={(faceMode() && materialEditorVisible() && materialEditorTab() === "materials" && !animating() && !displayQuad()) || (skinPicking() && !displayQuad())}
              pickedFaces={skinPicking() ? (skinPickTarget() === "protected" ? (skinZoneFaces()?.protected ?? []) : (skinZoneFaces()?.faces ?? [])) : pickedFaces()}
              onFacesPicked={skinPicking() ? pickSkinFaces : pickFaces}
              onNodePicked={(node) => {
                setExtraFileNodes([]);
                setSelectedFileNode(node);
                setStatusMessage(
                  t("Nodo del archivo: {name}", {
                    name: displayQuad() ? quadObjectName(node) : sceneStructure()?.nodes[node]?.name || t("nodo {n}", { n: node }),
                  })
                );
              }}
              onBoneSelected={handleBoneSelected}
              onBoneMoved={handleBoneMoved}
              onBoneMoveCommitted={handleBoneMoveCommitted}
              onSkeletonTransformed={handleSkeletonGizmo}
              onPoseEdited={handlePoseEdited}
              onSelectionChanged={(joints) => {
                setSelectedJoints(joints);
                if (joints.length > 0) setSelectedControl(undefined);
              }}
              onControlSelected={(id) => setSelectedControl(id ?? undefined)}
              onControlPoseEdited={handleControlPoseEdited}
              onControlsDragged={handleControlsDragged}
              onPathKeyPressed={handlePathKey}
              onPaintSettingsChanged={(change) => setPaintConfig((prev) => ({ ...prev, ...change }))}
              onWeightsPainted={handleWeightsPainted}
              paintSettings={paintSettings()}
              maskPaint={skinMaskPainting() && !displayQuad() ? skinBrush() : undefined}
              skinMask={skinMaskPainting() && !displayQuad() ? { mask: skinMask(), faces: skinZoneFaces()?.faces ?? [] } : undefined}
              onMaskPainted={(stroke) => void paintSkinMask(stroke)}
              compareMesh={compareRetopo() && pipeline.activeStep() === "remesh" ? quadMeshData() : undefined}
              meshData={bricksVisible() ? bricksView() : plateViewIndex() !== null && plateViewData() ? plateViewData() : piecesViewOn() && piecesViewData() ? piecesViewData() : skinPreviewOn() && skinPreviewData() ? skinPreviewData() : showsPreview() ? remeshPreviewData() : displayQuad() ? quadMeshData() : meshData()}
              sceneMaterials={viewerMaterials()}
              lights={lights()}
              onLightsChanged={setLights}
              textures={viewerTextures()}
              skeletonData={skeletonData()}
              weightsData={weightsData()}
              settings={activeHiddenPart() ? { ...viewSettings(), showMesh: false } : viewSettings()}
              vertices={
                showsPreview()
                  ? remeshStats()?.stats.after.vertices
                  : displayQuad()
                    ? quadMeshInfo().vertices
                    : meshLoaded()
                      ? meshInfo().vertices
                      : undefined
              }
              faces={
                showsPreview()
                  ? remeshStats()?.stats.after.triangles
                  : displayQuad()
                    ? quadMeshInfo().quads
                    : meshLoaded()
                      ? meshInfo().faces
                      : undefined
              }
              placementMode={placementMode()}
              floorCandidates={floorCandidates()}
              printMarkers={printReadiness()?.thin_points}
              cutPlanes={cutPlaneQuads()}
              bands={bandsVisible() ? bands().map((b) => bandOverlay(b.view)) : undefined}
              bandSelected={bandSelected()}
              bandMode={bandMode()}
              onBandMoved={handleBandMoved}
              articulated={articulatedView()}
              onArticulatedRotate={handleArticRotate}
              boneEditMode={boneEditMode()}
              activeTool={activeTool()}
              objectTools={toolCtx() === "object"}
              objectPivots={objectPivots()}
              toolHint={toolDisabledReason(activeTool()) ? undefined : tools().find((t) => t.id === activeTool())?.hint}
              onObjectTransformed={handleObjectGizmo}
              contextMenuItems={viewportMenuItems}
              header={
                <Show when={meshLoaded()}>
                  <ViewportHeader
                    settings={viewSettings()}
                    onChange={(change) => setViewSettings((prev) => ({ ...prev, ...change }))}
                    showGrid={showGrid()}
                    onToggleGrid={() => handleToggleVisibility("grid")}
                    hasSkeleton={skeletonLoaded()}
                    hasWeights={autorigComplete()}
                    boneNames={skeletonBoneNames()}
                    onSelectBone={selectWeightsBone}
                    preview={remeshPreviewData() ? { view: previewView(), onChange: setPreviewView } : undefined}
                  />
                </Show>
              }
            />

            {/* Espacio Diseñar: su propio visor encima del principal y, abajo, las pestañas */}
            <Show when={showCad()}>
              <div class="absolute inset-0 z-[5] flex flex-col">
                <div class="relative min-h-0 flex-1">
                  <CadView store={cad} ui={cadUi} toolsMount={cadToolsMount()} scanMesh={scanMesh()} showGrid={showGrid()} actions={designActions}
                    lights={lights()}
                    trackpad={trackpadNavigation()}
                    initialPose={meshLoaded() ? viewer()?.getCameraPose() : undefined}
                    onLeave={(pose) => viewer()?.setCameraPose(pose)}
                  />
                </div>
                <div class="h-7 shrink-0 border-t border-border">
                  <DesignTabs store={cad} ui={cadUi} confirm={confirmAction} />
                </div>
              </div>
            </Show>

            <Show when={dropping()}>
              <div class="absolute inset-2 z-40 flex items-center justify-center rounded-xl border-2 border-dashed border-accent bg-accent/10 pointer-events-none">
                <span class="px-4 py-2 rounded-lg bg-bg-darker/90 text-sm text-text">{t("Suelta el proyecto o el modelo 3D para abrirlo")}</span>
              </div>
            </Show>

            {/* Welcome Screen overlay (no con un diseño: al salir de Diseñar su pieza tarda un momento en ser malla) */}
            <Show when={!hasWork() && !hasCadWork() && !opening() && pipeline.activeStep() !== "scan" && pipeline.workspace()?.id !== "rig" && !showCad()}>
              <WelcomeScreen
                onOpen={() => (IS_ANDROID ? void handleOpenProject() : handleLoad({ projects: true }))}
                onScan={IS_ANDROID ? undefined : () => openScanEditor("capture")}
                onAnimate={() => pipeline.openWorkspace("rig")}
                onDesign={() => pipeline.openWorkspace("design")}
                onFabricate={() => handleLoad({ then: "print3d" })}
                formats={supportedFormats()?.import.flatMap((f) => f.extensions)}
                recovery={recovery()}
                onRecover={() => handleOpenProject(recovery()!.path, true)}
                recent={recentFiles().slice(0, 4).map((path) => ({ path, name: baseName(path) }))}
                onOpenRecent={(path) => void openRecent(path)}
              />
            </Show>

            <Show when={puppeteering()}>
              <LivePuppet
                target={rigBones()}
                mapFor={(source) => initialRetargetMap(source).map}
                onPose={(pose) => viewer()?.setPose(pose)}
                onRecorded={openRetarget}
                onClose={() => setPuppeteering(false)}
              />
            </Show>

            {/* Una sola barra, flotante: la del trabajo en curso o, en Diseñar, la del recálculo */}
            <ProgressOverlay progress={progress() ?? (opening() ? { label: t("Abriendo proyecto...") } : cadSlow() ? { label: t("Recalculando...") } : undefined)} />

            {/* Con el panel derecho oculto, una pestaña para traerlo de vuelta */}
            <Show when={!showContextPanel()}>
              <button
                class="absolute top-1/2 -translate-y-1/2 right-0 z-10 w-5 h-10 flex items-center justify-center rounded-l-md bg-bg-lighter border border-r-0 border-border text-text-muted hover:text-text"
                onClick={() => setShowContextPanel(true)}
                title={t("Mostrar panel (N)")}
                aria-label={t("Mostrar panel")}
              >
                <Icons.CaretRight size={12} class="rotate-180" />
              </button>
            </Show>
          </div>
          </div>
          <Show when={showPlayback()}>
            <PlaybackBar
              segments={playbackSegments()}
              time={previewTime()}
              playing={previewPlaying()}
              loop={previewLoop()}
              onTogglePlay={togglePreview}
              onStop={stopPreview}
              onLoop={setPreviewLoop}
              onSeek={(t) => {
                setPreviewPlaying(false);
                setPreviewTime(t);
              }}
            />
          </Show>
          <Show when={animating() && activeClip()}>
            {(clip) => (
              <Timeline
                clip={clipPreview() ?? clip()}
                frame={frame()}
                playing={playing()}
                rows={timelineDisplayRows()}
                mode={timelineMode()}
                onMode={setTimelineMode}
                onTool={handleTimelineTool}
                onToggleGroup={(id) => {
                  const next = new Set(collapsedGroups());
                  if (next.has(id)) next.delete(id);
                  else next.add(id);
                  setCollapsedGroups(next);
                }}
                onMute={handleMuteRows}
                onlySelection={onlySelection()}
                onOnlySelection={setOnlySelection}
                onMarker={handleMarker}
                onion={onion()}
                onOnion={setOnion}
                paths={showPaths()}
                onPaths={setShowPaths}
                curves={{
                  rows: curveRows(),
                  rotation: rigCtx().rotation,
                  selection: curveSelection(),
                  onSelection: setCurveSelection,
                  onEdit: handleCurveEdit,
                }}
                mixer={{
                  mixer: displayMixer(),
                  clips: clips(),
                  view: mixerView(),
                  selectedLayer: selectedLayer(),
                  onSelectLayer: setSelectedLayer,
                  onChange: changeMixer,
                  onAddLayer: handleAddLayer,
                  onBake: () => void handleBakeMixer(),
                  onEnabled: (enabled) => setMixer({ ...mixer(), enabled }),
                }}

                selectedJoint={viewSettings().selectedBone}
                selection={keySelection()}
                autoKey={autoKey()}
                interpolation={keyInterpolation()}
                violations={violations()}

                onFrame={(f) => {
                  setPlaying(false);
                  setFrame(f);
                }}
                onTogglePlay={() => setPlaying(!playing())}
                onRangeChange={handleClipRange}
                onSelectJoint={(joint) => selectJoints([joint], joint)}
                selectedControl={selectedControl() ?? selectedChain() ?? selectedConstraint()}
                onSelectControl={(id) =>
                  isConstraintId(id) ? setSelectedConstraint(id) : chainById(id) ? setSelectedChain(id) : handleSelectControl(id)
                }
                onSelection={setKeySelection}

                onMoveKeys={handleMoveKeys}
                onDeleteKeys={handleDeleteKeys}
                onInsertKey={handleInsertKey}
                onAutoKey={setAutoKey}
                onInterpolation={handleKeyInterpolation}
              />
            )}
          </Show>
          </div>

          {/* Context Panel (right sidebar) */}
          <Show when={showContextPanel()}>
          <ContextPanel
            activeStep={pipeline.activeStep()}
            designPanel={(section) => <DesignStep store={cad} ui={cadUi} actions={designActions} section={section()} scans={scanCandidates()} scanId={scanObjectId()} onAlignScan={alignScan} onRepairScan={() => void repairScan()} />}
            structureProps={{
              structure: sceneStructure(),
              fileName: fileName(),
              format: meshInfo().format,
            }}
            materialsProps={{
              structure: sceneStructure(),
              textureUrls: textureUrls(),
              onOpenTexture: (selection) => openTextureEditor(displayQuad() ? "quad" : "original", selection),
              panelOpen: materialEditorOpen(),
              onTogglePanel: () => (materialEditorOpen() || textureEditor() ? closeMaterialArea() : setMaterialEditorOpen(true)),
            }}
            lights={lights()}
            onLightsChange={setLights}
            onSection={pipeline.setActiveStep}
            objectProps={{
              meshInfo: meshLoaded() ? meshInfo() : undefined,
              node: (() => {
                const index = selectedFileNode();
                const node = index === undefined ? undefined : sceneStructure()?.nodes[index];
                if (index === undefined || !node) return undefined;
                const mesh = node.mesh !== null ? sceneStructure()?.meshes[node.mesh] : undefined;
                return {
                  name: node.name || t("nodo {n}", { n: index }),
                  hint: mesh ? t("malla {name}", { name: mesh.name || node.mesh || "" }) : node.skin !== null ? "skin" : t("nodo"),
                  translation: node.translation,
                  rotation: node.rotation,
                  scale: node.scale,
                  hidden: hiddenFileNodes().includes(index),
                };
              })(),
              onToggleNode: () => {
                const index = selectedFileNode();
                if (index !== undefined) toggleFileNode(index);
              },
              onDeselectNode: () => {
                setExtraFileNodes([]);
                setSelectedFileNode(undefined);
              },
              nodeMaterials: { primitives: selectedNodePrimitives(), ...materialActions() },
              onNodeTransform: (t) => {
                const index = selectedFileNode();
                if (index !== undefined) void transformFileNode(index, t);
              },
              placement: {
                mode: placementMode(),
                onPickMode: handlePlacementMode,
                onRotate: handleRotate,
                onMirror: handleMirror,
                onDrop: handleDrop,
                onOrigin: handleOrigin,
                onScale: handleScaleModel,
                onMove: handleMoveModel,
                reference: moveReference(),
                pivots: pivotChoice(),
                onPivot: (kind: "spin" | "move", choice: PivotChoice) => setPivotChoice((c) => ({ ...c, [kind]: choice })),
                size: modelSize() && viewSize(modelSize()!),
                unit: { label: gridUnits().unitLabel, perSceneUnit: gridUnits().metersPerUnit / gridUnits().unitMeters },
                disabled: isProcessing(),
              },
            }}
            repairProps={{
              onAnalyze: handleAnalyzeMesh,
              onRepair: handleRepairMesh,
              onUndo: handleUndoRepair,
              diagnostics: diagnostics(),
              repairResult: repairResult(),
              canAnalyze: meshLoaded(),
              canRepair: meshLoaded() && !!diagnostics()?.needs_repair,
              canUndo: canUndoRepair(),
              isProcessing: isProcessing(),
              analysisConfig: repairAnalysisConfig(),
              onAnalysisConfigChange: setRepairAnalysisConfig,
              repairOptions: repairOptions(),
              onRepairOptionsChange: setRepairOptions,
            }}
            remeshProps={{
              mode: remeshMode(),
              onModeChange: setRemeshMode,
              mesh: { vertices: meshInfo().vertices, faces: meshInfo().faces },
              retopology: {
              result: quadMeshInfo(),
              config: retopologyConfig(),
              onChange: setRetopologyConfig,
              onExecute: handleRetopology,
              canExecute: meshLoaded(),
              isProcessing: isProcessing(),
              hasResult: quadMeshLoaded(),
              showQuadMesh: showQuadMesh(),
              onShowQuadMeshChange: setShowQuadMesh,
              compare: compareRetopo() && !!quadMeshData(),
              onCompareChange: setCompareRetopo,
              useForNextSteps: activeQuad(),
              onUseForNextStepsChange: handleActiveMesh,
              quality: quadQuality(),
              objects: quadObjects(),
              },
              remeshStats: remeshStats(),
              simplify: {
                config: simplifyConfig(),
                onChange: setSimplifyConfig,
                onPreview: handleRemeshPreview,
                onApply: handleRemeshApply,
                onDiscard: discardRemeshPreview,
                canExecute: meshLoaded(),
                isProcessing: isProcessing(),
              },
              isotropic: {
                config: isotropicConfig(),
                onChange: setIsotropicConfig,
                info: remeshInfo(),
                onUseVoxels: () => setRemeshMode("voxel"),
                onPreview: handleRemeshPreview,
                onApply: handleRemeshApply,
                onDiscard: discardRemeshPreview,
                canExecute: meshLoaded() && !!remeshInfo(),
                isProcessing: isProcessing(),
              },
              voxel: {
                config: voxelConfig(),
                onChange: setVoxelConfig,
                info: remeshInfo(),
                grid: voxelGrid(),
                onPreview: handleRemeshPreview,
                onApply: handleRemeshApply,
                onDiscard: discardRemeshPreview,
                canExecute: meshLoaded() && !!remeshInfo(),
                isProcessing: isProcessing(),
              },
              quads: {
                config: quadsConfig(),
                onChange: setQuadsConfig,
                onPreview: handleRemeshPreview,
                onApply: handleRemeshApply,
                onDiscard: discardRemeshPreview,
                canExecute: meshLoaded(),
                isProcessing: isProcessing(),
              },
              smooth: {
                config: smoothConfig(),
                onChange: setSmoothConfig,
                onPreview: handleRemeshPreview,
                onApply: handleRemeshApply,
                onDiscard: discardRemeshPreview,
                canExecute: meshLoaded(),
                isProcessing: isProcessing(),
              },
            }}
            uvProps={{
              config: uvConfig(),
              onChange: setUvConfig,
              hasRetopology: quadMeshLoaded(),
              info: uvInfo(),
              isProcessing: isProcessing(),
              onUnwrap: handleUvUnwrap,
              onRestore: handleUvRestore,
              hasModel: !!meshData(),
              modelHasUvs: meshData()?.uvs !== undefined,
              onUnwrapOriginal: handleUvUnwrapOriginal,
              canUndoOriginal: canUndoUnwrap(),
              onUndoOriginal: handleUvUndoOriginal,
              hasRig: autorigComplete(),
              preview: uvPreview(),
              onPreviewChange: handleUvPreview,
              onOpenEditor: () =>
                openTextureEditor("quad", { material: Math.max(0, skinMaterials().findIndex((m) => m.maps.base)), slot: "base" }),
            }}
            skeletonProps={skeletonStepProps()}
            scanProps={{
              editorOpen: scanEditorVisible(),
              onOpenEditor: () => {
                setTextureEditor(undefined);
                setScanEditorOpen(true);
              },
              cloud: scanCloud.info(),
            }}
            print3dProps={fabProps()}
            animateProps={{
              ready: animationReady(),
              blocker: animationBlocker(),
              hasWeights: meshLoaded() && autorigComplete(),
              onGoSkeleton: () => pipeline.setActiveStep("skeleton"),
              // Con malla y esqueleto, los pesos se calculan desde Animar mismo
              onComputeWeights: meshLoaded() && skeletonLoaded() && !autorigComplete() ? () => void handleAutorig() : undefined,
              computing: isProcessing(),
              onPaintWeights: () => {
                pipeline.setActiveStep("skeleton");
                useTool("paint");
              },
              clips: clips(),
              activeClipId: activeClipId(),
              onSelectClip: (id: string) => {
                setActiveClipId(id);
                setKeySelection(new Set<string>());
              },
              onNewClip: handleNewClip,
              onDuplicateClip: handleDuplicateClip,
              onDeleteClip: handleDeleteClip,
              onRenameClip: (name: string) => {
                const clip = activeClip();
                if (clip) replaceClip({ ...clip, name });
              },
              onOpenLibrary: openLibrary,
              editorOpen: rigEditorOpen(),
              onToggleEditor: toggleRigEditor,
              puppeteering: puppeteering(),
              onTogglePuppet: IS_ANDROID ? undefined : togglePuppet,
              onCaptureVideo: handleCapture,
              onImportBvh: () => void handleImportBvh(),
            }}
            exportProps={{

              onExport: () => void (exportDesign() ? handleExportDesign() : handleExport()),
              canExport: exportDesign() ? hasDesignBody() : hasWork(),
              design: exportDesign(),
              designParts: designParts(),
              designPart: exportPart(),
              onDesignPartChange: setExportPart,
              skeletonOnly: !meshLoaded(),
              hasSkeleton: !!skeletonData(),
              boneShapes: exportBoneShapes(),
              onBoneShapesChange: setExportBoneShapes,
              autorigComplete: autorigComplete(),
              hasQuadMesh: quadMeshLoaded(),
              includeRig: exportIncludeRig(),
              onIncludeRigChange: setExportIncludeRig,
              useRetopology: exportUseRetopology(),
              onUseRetopologyChange: setExportUseRetopology,
              compactUv: compactUv(),
              onCompactUvChange: setExportCompactUv,
              options: exportOptions(),
              onOptionsChange: setExportOptions,
              hasFabrication: !!cad.doc()?.fabrication,
              lastExport: lastExport(),
            }}
            renderProps={{
              settings: renderSettings(),
              viewSize: renderViewSize(),
              panelOpen: renderEditorOpen(),
              onTogglePanel: () => setRenderEditorOpen(!renderEditorOpen()),
              progress: renderProgress(),
              progressDetail: renderDetail(),
              canRender: hasWork() && !inDesign(),
              onRender: () => void handleRender(),
              canAnimate: renderAnimationInfo().ready,
              onRenderAnimation: () => void handleRenderAnimation(),
              onPreview: () => void handleRenderPreview(),
              onStop: () => renderAbort?.abort(),
            }}
            viewSettings={viewSettings()}
            onViewSettingsChange={(settings) => {
              setViewSettings(settings);
              setTrackpadNavigation(settings.trackpadNavigation === true);
            }}
            boneNames={skeletonBoneNames()}
            hasWeights={skeletonLoaded()}
            sceneTree={meshLoaded() || cad.doc() ? sceneTree() : undefined}
            onToggleVisibility={handleToggleVisibility}
            onSelectNode={handleSelectNode}
            onDeleteNode={handleDeleteNode}
            onHoverNode={(id) => {
              // Solo las partes del archivo ("node-N") se destacan en el visor
              const hovered = animating()
                ? []
                : id?.startsWith("node-")
                  ? nodeSubtree(Number(id.slice(5)))
                  : id?.startsWith("qobj-") && displayQuad()
                    ? [Number(id.slice(5))]
                    : [];
              viewer()?.setHoveredNodes(hovered);
            }}
            onAddNode={handleAddNode}
            onFabricateNode={(id) => void handleFabricateNode(id)}
            onToggleGhost={handleToggleGhost}
            onColorNode={handleColorNode}
            history={history}
            stats={{
              fileName: fileName(),
              format: meshInfo().format,
              vertices: meshLoaded() ? meshInfo().vertices : undefined,
              faces: meshLoaded() ? meshInfo().faces : undefined,
              quads: quadMeshLoaded() ? quadMeshInfo().quads : undefined,
              bones: skeletonData()?.bones.length,
            }}
            shortcuts={shortcutHints()}
            onHide={() => setShowContextPanel(false)}
          />
          </Show>
        </div>


        {/* Status Bar */}
        <StatusBar
          message={showCad() && !freshStatus() ? undefined : statusMessage()}
          info={animating() ? poseInfo() : undefined}
          hints={showCad() ? designHints(cad, cadUi) : undefined}
        />
      </div>

      <Show when={settingsOpen()}>
        <SettingsDialog
          autosave={autosave()}
          onAutosaveChange={setAutosave}
          grid={gridSettings()}
          onGridChange={setGridSettings}
          theme={themeSetting()}
          onThemeChange={setThemeSetting}
          trackpad={trackpadNavigation()}
          onTrackpadChange={(on) => {
            setTrackpadNavigation(on);
            setViewSettings((prev) => ({ ...prev, trackpadNavigation: on }));
          }}
          fileMetersPerUnit={sceneStructure()?.meters_per_unit}
          projectPath={projectPath()}
          onClose={() => setSettingsOpen(false)}
        />
      </Show>

      <Show when={capturing()}>
        <CaptureDialog
          onMotion={(motion, name) => {
            setCapturing(false);
            openRetarget(motion, name);
          }}
          onCancel={() => setCapturing(false)}
        />
      </Show>

      <Show when={retargeting()}>
        {(request) => <RetargetDialog {...request()} onConfirm={(r) => void confirmRetarget(r)} onCancel={() => setRetargeting(undefined)} />}
      </Show>

      <Show when={updateState()?.shown}>
        <UpdateDialog />
      </Show>

      <Show when={tuneOpen()}>
        <TuneWizard
          machine={printPrep().slicer?.printer}
          filament={printPrep().slicer?.filament}
          confirm={confirmAction}
          onAskAi={(text, images) => {
            setChatPrefill({ id: Date.now(), text, images });
            setChatOpen(true);
            setTuneOpen(false);
          }
          }
          onApplyProfiles={(r) => {
            // Lo medido también va a los perfiles de Fabricar (holguras de uniones y compensación al exportar)
            const prep = printPrep();
            const printer = prep.printer ?? printPresets()?.printers[0];
            const material = prep.material ?? printPresets()?.materials[0];
            if (!printer || !material) return;
            const factor = material.clearance_factor ?? 1;
            setPrintPrep({
              ...prep,
              printer: {
                ...printer,
                ...(r.fit_clearance !== undefined ? { fit_clearance: Math.round((r.fit_clearance / factor) * 1000) / 1000 } : {}),
                ...(r.hole_comp !== undefined ? { hole_comp: r.hole_comp } : {}),
              },
              material: { ...material, ...(r.shrink ? { shrink: r.shrink } : {}) },
            });
          }}
          onClose={() => setTuneOpen(false)}
        />
      </Show>
      <Show when={appProjectsChooser()}>
        <AppProjectsDialog
          onOpen={(path) => answerAppProjects(path)}
          onFromPhone={() => {
            answerAppProjects(undefined);
            // Un proyecto traído del teléfono queda en Mis proyectos; un modelo se importa
            void handleLoad({ projects: true });
          }}
          onClose={() => answerAppProjects(undefined)}
          confirmDelete={(name) =>
            confirmAction({
              title: t("Borrar proyecto"),
              message: t("Se borra «{name}» de la app. No se puede deshacer.", { name }),
              confirmLabel: t("Borrar"),
              danger: true,
            })
          }
        />
      </Show>
      {/* Con clave: cada pregunta nueva arma el diálogo de cero (sus casillas) */}
      <Show when={confirmation()} keyed>
        {(request) => (
          <ConfirmDialog
            {...request}
            onConfirm={(choices, text) => answerConfirmation(choices, text)}
            onCancel={() => answerConfirmation(null)}
          />
        )}
      </Show>
    </div>
  );
};
