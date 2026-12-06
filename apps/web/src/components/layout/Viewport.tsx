import { Component, JSX, onMount, onCleanup, Show, createEffect, createSignal, on } from "solid-js";
import { clsx } from "clsx";
import {
  Viewer3D,
  ViewerSettings,
  MeshData,
  MeshTextures,
  PaintSettings,
  PaintStroke,
  MaskPaintSettings,
  MaskStroke,
  SceneMaterial,
  LightSettings,
  SkeletonData,
  WeightsData,
  PlacementMode,
  PlacementPick,
  ViewerCallbacks,
  BandOverlay,
} from "../../lib/Viewer3D";
import type { FloorCandidate } from "../../lib/placement";
import { ContextMenu, type MenuEntry } from "../ui/ContextMenu";
import { fmtNumber, t } from "../../lib/i18n";
import { adaptiveQuality } from "../../lib/settings";
import { gcodePreview } from "../../lib/gcodePreview";
import { resinPreview } from "../../lib/resinPreview";

export interface ViewportProps {
  /** Malla que se muestra al lado de la actual para compararlas (retopología) */
  compareMesh?: MeshData;
  // Callbacks
  onViewerReady?: (viewer: Viewer3D) => void;
  onFpsUpdate?: (fps: number) => void;
  /** Clic al orientar (plano candidato o punto de la superficie) */
  onPlacementPick?: (pick: PlacementPick) => void;
  /** Vista previa de ladrillos: el clic elige una pieza (`null` = el vacío) */
  onBrickPick?: (hit: { point: [number, number, number]; normal: [number, number, number] } | null) => void;
  /** Elegir piezas de la vista previa de ladrillos con el clic */
  brickPicking?: boolean;
  /** Doble clic sobre la malla: su nodo del archivo */
  onNodePicked?: (node: number) => void;
  onNodesPicked?: (nodes: number[], mode: "set" | "add" | "remove" | "toggle") => void;
  /** Elegir partes del archivo con clic y recuadro */
  nodePicking?: boolean;
  /** Elegir triángulos sueltos (clic y recuadro) y cuáles están elegidos */
  onFacesPicked?: (faces: number[], mode: "set" | "add" | "remove" | "toggle") => void;
  facePicking?: boolean;
  pickedFaces?: ArrayLike<number>;
  onBoneSelected?: (index: number) => void;
  onBoneMoved?: (index: number, position: [number, number, number]) => void;
  /** Modo animación: se confirmó un giro o desplazamiento de estas articulaciones */
  onPoseEdited?: (joints: number[]) => void;
  /** Selección múltiple de articulaciones y controles del rig */
  onSelectionChanged?: ViewerCallbacks["onSelectionChanged"];
  onControlSelected?: ViewerCallbacks["onControlSelected"];
  onControlPoseEdited?: ViewerCallbacks["onControlPoseEdited"];
  onControlsDragged?: ViewerCallbacks["onControlsDragged"];
  onPathKeyPressed?: ViewerCallbacks["onPathKeyPressed"];
  /** Fin de un movimiento con G (para deshacer) */
  onBoneMoveCommitted?: (index: number, from: [number, number, number], to: [number, number, number]) => void;
  /** Se soltó el gizmo del modelo (herramientas Mover, Rotar y Escalar del modelo) */
  onObjectTransformed?: ViewerCallbacks["onObjectTransformed"];
  /** Se soltó el gizmo del esqueleto entero (herramienta Escalar, o Rotar sin pesos) */
  onSkeletonTransformed?: ViewerCallbacks["onSkeletonTransformed"];
  /** Radio o intensidad del pincel cambiados con F / Shift+F */
  onPaintSettingsChanged?: (change: Partial<PaintSettings>) => void;
  /** La luz principal se movió arrastrando con L */
  onLightsChanged?: (lights: LightSettings) => void;

  /** Materiales del archivo de origen */
  sceneMaterials?: SceneMaterial[];
  /** Luces del visor */
  lights?: LightSettings;
  onWeightsPainted?: (stroke: PaintStroke) => void;

  // Data
  meshData?: MeshData;
  /** Texturas de la piel de `meshData` (vista previa del paso UV) */
  textures?: MeshTextures;
  skeletonData?: SkeletonData;
  weightsData?: WeightsData;

  // Settings
  settings?: ViewerSettings;

  // Stats
  vertices?: number;
  faces?: number;
  showStats?: boolean;

  /** Orientación en curso: qué se elige con el clic */
  placementMode?: PlacementMode;
  /** Planos candidatos a piso (modo "floor") */
  floorCandidates?: FloorCandidate[];
  /** Puntos de la malla a marcar (paredes finas de la verificación de impresión) */
  printMarkers?: [number, number, number][];
  /** Planos de corte de Fabricar (esquinas en coordenadas de la malla) */
  cutPlanes?: { corners: [number, number, number][] }[];
  /** Franjas de las articulaciones (Fabricar → Articular), la elegida y qué hace su manija */
  bands?: BandOverlay[];
  bandSelected?: number | null;
  bandMode?: "translate" | "rotate";
  onBandMoved?: (index: number, center: [number, number, number], normal: [number, number, number]) => void;
  /** Articulados: piezas sueltas en lugar del modelo, su pose y la manija de la articulación elegida */
  articulated?: {
    pieces: { positions: Float32Array; indices: Uint32Array }[];
    matrices: ArrayLike<number>[];
    colliding: ReadonlySet<number>;
    gizmo: { joint: number; position: [number, number, number]; quaternion: [number, number, number, number]; kind: string } | null;
  };
  onArticulatedRotate?: (joint: number, quaternion: [number, number, number, number], done: boolean) => void;

  // Bone editing
  boneEditMode?: boolean;

  // Active tool
  activeTool?: string;
  /** Las herramientas actúan sobre el modelo entero en vez del esqueleto */
  objectTools?: boolean;
  /** Centro del gizmo del modelo: para girar/escalar y para mover (`null`: automático) */
  objectPivots?: { spin: [number, number, number] | null; move: [number, number, number] | null };
  /** Ayuda de la herramienta activa (cuando no hay otra operación en curso) */
  toolHint?: string;

  /** Pincel de pesos activo (`undefined` = apagado) */
  paintSettings?: PaintSettings;
  /** Pincel de intensidad de las pieles (`undefined` = apagado) */
  maskPaint?: MaskPaintSettings;
  /** Intensidad por vértice que se ve con el pincel (`null` = todo al 100 %) y las caras de la zona */
  skinMask?: { mask: Float32Array | null; faces: ArrayLike<number> };
  /** Terminó un trazo del pincel de intensidad */
  onMaskPainted?: (stroke: MaskStroke) => void;

  /** Ítems del menú del clic derecho que agrega la app (después de los de vista) */
  contextMenuItems?: () => MenuEntry[];
  /** Barra encima del visor (sombreado, superposiciones) */
  header?: JSX.Element;
}

const PLACEMENT_HINTS: Record<PlacementMode, string> = {
  floor: "Clic en un plano: pasa a ser el piso (verde = estable) · Shift+clic: la superficie bajo el cursor",
  front: "Clic en la cara que debe mirar al frente (hacia −Y, la vista frontal)",
  point: "Clic en el punto que será el origen",
  pivotSpin: "Clic en el punto sobre el que gira y se escala el modelo",
  pivotMove: "Clic en el punto de referencia para mover el modelo",
  band: "Clic en la parte donde va la articulación (pata, brazo, cola…)",
};

export const Viewport: Component<ViewportProps> = (props) => {
  let canvasRef: HTMLCanvasElement | undefined;
  let viewer: Viewer3D | undefined;
  /** Ayuda de la operación modal en curso (G, R, F…) */
  const [hint, setHint] = createSignal<string | null>(null);
  /** Resultado de la herramienta Medir */
  const [measure, setMeasure] = createSignal<string | null>(null);
  /** Tamaño de celda de la grilla */
  const [gridLabel, setGridLabel] = createSignal<string | null>(null);
  /** Menú del clic derecho abierto, con sus ítems */
  const [menu, setMenu] = createSignal<{ x: number; y: number; items: MenuEntry[] } | null>(null);

  const openMenu = (x: number, y: number) => {
    if (!viewer) return;
    const v = viewer;
    const items: MenuEntry[] = [
      { header: t("Vista") },
      { label: t("Ver todo"), shortcut: "Inicio", onSelect: () => v.resetView(), disabled: !props.meshData && !props.skeletonData },
      { label: t("Frente"), shortcut: "1", onSelect: () => v.setView("front") },
      { label: t("Derecha"), shortcut: "3", onSelect: () => v.setView("right") },
      { label: t("Arriba"), shortcut: "7", onSelect: () => v.setView("top") },
      { label: t("Atrás"), shortcut: "Ctrl+1", onSelect: () => v.setView("back") },
    ];
    const extra = props.contextMenuItems?.() ?? [];
    if (extra.length > 0) items.push({ separator: true }, ...extra);
    setMenu({ x, y, items });
  };

  onMount(() => {
    if (canvasRef) {
      viewer = new Viewer3D(canvasRef);
      viewer.setNodePicking(!!props.nodePicking);

      viewer.setCallbacks({
        onFpsUpdate: props.onFpsUpdate,
        onPlacementPick: (pick) => props.onPlacementPick?.(pick),
        onBrickPick: (hit) => props.onBrickPick?.(hit),
        onBandMoved: (index, center, normal) => props.onBandMoved?.(index, center, normal),
        onArticulatedRotate: (joint, q, done) => props.onArticulatedRotate?.(joint, q, done),
        onNodePicked: (node) => props.onNodePicked?.(node),
        onNodesPicked: (nodes, mode) => props.onNodesPicked?.(nodes, mode),
        onFacesPicked: (faces, mode) => props.onFacesPicked?.(faces, mode),
        onBoneSelected: props.onBoneSelected,
        onBoneMoved: props.onBoneMoved,
        onBoneMoveCommitted: (index, from, to) => props.onBoneMoveCommitted?.(index, from, to),
        onPaintSettingsChanged: (change) => props.onPaintSettingsChanged?.(change),
        onHint: setHint,
        onWeightsPainted: (stroke) => props.onWeightsPainted?.(stroke),
        onMaskPainted: (stroke) => props.onMaskPainted?.(stroke),
        onLightsChanged: (lights) => props.onLightsChanged?.(lights),
        onPoseEdited: (joints) => props.onPoseEdited?.(joints),
        onSelectionChanged: (joints, active) => props.onSelectionChanged?.(joints, active),
        onControlSelected: (id) => props.onControlSelected?.(id),
        onControlPoseEdited: (id) => props.onControlPoseEdited?.(id),
        onControlsDragged: () => props.onControlsDragged?.(),
        onPathKeyPressed: (id, frame) => props.onPathKeyPressed?.(id, frame),

        onSkeletonTransformed: (change) => props.onSkeletonTransformed?.(change),
        onObjectTransformed: (matrix, mode) => props.onObjectTransformed?.(matrix, mode),
        onMeasure: setMeasure,
        onContextMenu: openMenu,
        onGridChanged: setGridLabel,
      });

      props.onViewerReady?.(viewer);
    }
  });

  onCleanup(() => {
    viewer?.dispose();
  });

  createEffect(() => viewer?.setAdaptiveQuality(adaptiveQuality()));

  // React to mesh data changes
  createEffect(() => {
    if (viewer && props.meshData) {
      viewer.loadMesh(props.meshData);
    }
  });

  // Comparar con otra malla, al lado (la de arriba ya cargó: depende de las dos)
  createEffect(() => {
    const compare = props.compareMesh;
    props.meshData;
    viewer?.setCompareMesh(compare ?? null);
  });

  // React to skeleton data changes
  // Después de cargar la malla: sus texturas dependen de que tenga UV
  createEffect(() => {
    props.meshData;
    if (viewer) {
      viewer.setTextures(props.textures ?? {});
    }
  });

  createEffect(() => viewer?.setNodePicking(!!props.nodePicking));
  createEffect(() => viewer?.setFacePicking(!!props.facePicking));
  createEffect(() => {
    props.meshData;
    viewer?.setFaceSelection(props.facePicking ? (props.pickedFaces ?? []) : []);
  });

  createEffect(() => {
    const materials = props.sceneMaterials ?? [];
    viewer?.setSceneMaterials(materials);
  });

  createEffect(() => {
    if (viewer && props.lights) viewer.setLights(props.lights);
  });

  createEffect(() => {
    if (!viewer) return;
    if (props.skeletonData) viewer.loadSkeleton(props.skeletonData);
    else viewer.unloadSkeleton();
  });

  // React to weights data changes
  createEffect(() => {
    if (!viewer) return;
    if (props.weightsData) viewer.loadWeights(props.weightsData);
    else viewer.unloadWeights();
  });

  // React to settings changes
  createEffect(() => {
    if (viewer && props.settings) {
      viewer.updateSettings(props.settings);
    }
  });

  // Orientación: planos candidatos o clic en la superficie
  createEffect(() => {
    viewer?.setPlacementMode(props.placementMode ?? null, props.floorCandidates ?? []);
  });

  createEffect(() => {
    viewer?.setBrickPicking(!!props.brickPicking);
  });

  // Planos de corte que se están eligiendo
  createEffect(() => {
    viewer?.setCutPlanes(props.cutPlanes ?? null);
  });

  // Articulados: las piezas (solo cuando cambian), su pose y la manija
  createEffect(on(() => props.articulated?.pieces, (pieces) => viewer?.setArticulatedPreview(pieces ?? null)));
  createEffect(() => {
    const a = props.articulated;
    if (!a) return;
    viewer?.setArticulatedPose(a.matrices, a.colliding);
    viewer?.setArticulatedGizmo(a.gizmo);
  });

  // Franjas de las articulaciones
  createEffect(() => {
    viewer?.setBands(props.bands ?? null, props.bandSelected ?? null, props.bandMode ?? "translate");
  });

  // Verificación de impresión: paredes finas
  createEffect(() => {
    viewer?.setPrintMarkers(props.printMarkers ?? null);
  });

  // Resina: la pieza con soportes en lugar del modelo mientras se la mira
  createEffect(() => {
    const data = resinPreview.visible() ? resinPreview.data() : undefined;
    viewer?.setResinPreview(data ?? null, { layer: resinPreview.layer(), supports: resinPreview.showSupports() });
  });
  createEffect(() => {
    viewer?.setResinPoints(
      resinPreview.points(),
      resinPreview.skipped(),
      resinPreview.editor() ?? null,
      resinPreview.zones(),
      resinPreview.tool(),
      resinPreview.drains(),
      resinPreview.drainRadius(),
    );
  });

  // Laminado: el gcode en lugar del modelo mientras se lo mira
  createEffect(() => {
    const data = gcodePreview.visible() ? gcodePreview.preview() : undefined;
    viewer?.setGcodePreview(data ?? null, { layer: gcodePreview.layer(), travels: gcodePreview.travels(), hidden: gcodePreview.hidden() });
  });

  // React to bone edit mode
  createEffect(() => {
    if (viewer) {
      viewer.setBoneEditMode(props.boneEditMode ?? false);
    }
  });

  // React to active tool
  createEffect(() => {
    viewer?.setPaintMode(props.paintSettings ?? null);
  });

  // Intensidad de las pieles: después de cargar la malla (es por vértice)
  createEffect(() => {
    void props.meshData;
    const mask = props.skinMask;
    viewer?.setSkinMask(mask?.mask ?? null, mask?.faces ?? []);
  });
  createEffect(() => {
    viewer?.setMaskPaint(props.maskPaint ?? null);
  });

  createEffect(() => {
    viewer?.setObjectTools(props.objectTools ?? false);
  });

  createEffect(() => {
    const pivots = props.objectPivots;
    viewer?.setObjectPivots(pivots?.spin ?? null, pivots?.move ?? null);
  });

  createEffect(() => {
    if (viewer && props.activeTool) {
      viewer.setActiveTool(props.activeTool);
    }
  });

  return (
    <main class="flex flex-col w-full h-full bg-bg overflow-hidden">
      {props.header}
      <div class="relative flex-1 min-h-0" data-collab-view="viewport">
      {/* Canvas */}
      <canvas
        ref={canvasRef}
        class="w-full h-full block"
      />

      {/* Overlay */}
      <div class="absolute inset-0 pointer-events-none">
        {/* Ayuda de la orientación */}
        <Show when={props.placementMode}>
          <div class="absolute top-3 left-1/2 -translate-x-1/2 px-3 py-1.5 rounded-md bg-purple/90 text-bg text-xs font-medium">
            {t(PLACEMENT_HINTS[props.placementMode!])}
          </div>
        </Show>

        {/* Ayuda de la operación en curso, o de la herramienta activa */}
        <Show
          when={hint()}
          fallback={
            <Show when={(props.meshData || props.skeletonData) && props.toolHint && !props.placementMode && !props.paintSettings}>
              <div class="absolute top-3 left-1/2 -translate-x-1/2 px-3 py-1.5 rounded-md bg-bg-darker/80 text-text-muted text-xs">
                {t(props.toolHint!)}
              </div>
            </Show>
          }
        >
          <div class="absolute top-3 left-1/2 -translate-x-1/2 px-3 py-1.5 rounded-md bg-orange/90 text-bg text-xs font-medium">
            {t(hint()!)}
          </div>
        </Show>

        {/* Medida de la herramienta Medir */}
        <Show when={measure()}>
          <div class="absolute top-12 left-1/2 -translate-x-1/2 px-3 py-1.5 rounded-md bg-bg-darker/90 border border-yellow/60 text-text text-xs font-mono">
            {measure()}
          </div>
        </Show>

        {/* Stats */}
        <Show when={props.showStats !== false}>
          <div
            class={clsx(
              "absolute bottom-3 left-3",
              "flex gap-4 px-2.5 py-1.5 rounded-md",
              "bg-bg-darker/90 backdrop-blur-sm border border-border/50"
            )}
          >
            <span class="text-xs text-text-muted">
              {t("Vértices:")} <span class="text-text font-mono">{props.vertices !== undefined ? fmtNumber(props.vertices) : "--"}</span>
            </span>
            <span class="text-xs text-text-muted">
              {t("Caras:")} <span class="text-text font-mono">{props.faces !== undefined ? fmtNumber(props.faces) : "--"}</span>
            </span>
            <Show when={props.meshData && gridLabel()}>
              <span class="text-xs text-text-muted">{gridLabel()}</span>
            </Show>
          </div>
        </Show>
      </div>
      </div>
      <Show when={menu()}>
        {(m) => <ContextMenu x={m().x} y={m().y} items={m().items} onClose={() => setMenu(null)} />}
      </Show>
    </main>
  );
};
