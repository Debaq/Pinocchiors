/**
 * Ladrillos (PLAN_LADRILLOS L7): convertir el objeto en un modelo armable con ladrillos de encaje.
 * Tipos espejo de `libs/pinocchio/print3d/src/bricks` y `apps/desktop/src/bricks.rs`. El backend
 * trabaja en milímetros con Y arriba (interno); las capas son placas desde abajo.
 */
import { invoke } from "@tauri-apps/api/core";
import { createSignal } from "solid-js";
import { decodeMesh } from "./buffers";
import { t } from "./i18n";
import type { MeshData } from "./Viewer3D";
import type { CalTarget } from "./calibration";

export type V3 = [number, number, number];
export type Rgb = [number, number, number];

// ── Sistema de medidas ──

export type BrickScaleKind = "standard" | "double" | "custom";
export type BrickScaleValue = "standard" | "double" | { custom: number };

/** Las medidas del sistema; todo escala con el paso (igual que `BrickSystem` del backend) */
export interface BrickSystem {
  scale: BrickScaleValue;
  pitch: number;
  plate_height: number;
  stud_diameter: number;
  stud_height: number;
  wall: number;
  side_gap: number;
  tube_outer: number;
  tube_inner: number;
  bar_diameter: number;
}

export const systemFor = (kind: BrickScaleKind, pitch = 8): BrickSystem => {
  const p = kind === "standard" ? 8 : kind === "double" ? 16 : Math.min(80, Math.max(4, pitch));
  const f = p / 8;
  return {
    scale: kind === "custom" ? { custom: p } : kind,
    pitch: p,
    plate_height: 3.2 * f,
    stud_diameter: 4.8 * f,
    stud_height: 1.7 * f,
    wall: 1.5 * f,
    side_gap: 0.1 * f,
    tube_outer: 6.5 * f,
    tube_inner: 4.8 * f,
    bar_diameter: 3.2 * f,
  };
};

export const scaleKind = (s: BrickSystem): BrickScaleKind => (s.scale === "standard" ? "standard" : s.scale === "double" ? "double" : "custom");
export const isCompatible = (s: BrickSystem) => s.scale === "standard" || s.scale === "double";

// ── Ajustes ──

export interface BrickShape {
  kind: "block" | "tile" | "slope" | "slope_inverted" | "round" | "corner";
  studs: [number, number];
  plates: number;
}

/** Un ladrillo estándar puesto en la rejilla (`BrickPiece` del backend) */
export interface BrickPiece {
  id: number;
  shape: BrickShape;
  cell: V3;
  turns: number;
  color: Rgb | null;
  locked: boolean;
}

/** Una pieza de la cáscara fijada a mano: sus celdas, botones y huecos tal como quedaron */
export interface LockedShell {
  id: number;
  cells: V3[];
  slivers: V3[];
  studs: V3[];
  sockets: V3[];
}

/** Pieza retocada: `source` es la pestaña de Diseñar donde vive su malla */
export interface Retouched {
  id: number;
  source: number;
}

export interface Hollow {
  wall_studs: number;
  floor_plates: number;
  column_every: number;
  /** Un nivel de vigas cada tantos ladrillos de alto (0 = sin vigas) */
  beam_every?: number;
  beam_plates?: number;
}

export type BrickGrip = "soft" | "normal" | "firm";

export interface BrickFit {
  stud_clearance: number;
  hole_comp: number;
  contour_comp: number;
  base_chamfer: number;
  forgiving: boolean;
  grip: BrickGrip;
  /** Holgura de más de los huecos redondos de la cáscara */
  round_extra?: number;
}

export interface PaletteColor {
  name: string;
  rgb: Rgb;
}

/** De bloques: todo con piezas de catálogo. Forma exacta: interior de ladrillos y cáscara a medida */
export type BrickMode = "blocks" | "exact";

export interface BlocksQuality {
  pieces: number;
  loose_groups: number;
  weak: number;
  seams: number;
  tiny_share: number;
  volume_ratio: number;
  stable: boolean;
  ok: boolean;
}

export interface BrickJob {
  mode: BrickMode;
  blocks: { min_fill: number; thin_fill: number; min_group: number; slopes: boolean; bricks_only: boolean; core: boolean; fuse_studs: number; side_look: boolean };
  grid: { system: BrickSystem; offset: [number, number]; border_min_fill: number };
  layout: { allowed: BrickShape[]; hollow: Hollow | null; locked: BrickPiece[]; apply_reinforcements?: boolean };
  shell: { band_plates: number; max_studs: number; min_grip: number; joint_gap: number; round_socket_extra: number; stud_margin: number };
  fit: BrickFit;
  palette: { colors: PaletteColor[] };
  overrides: { pieces: Record<string, number>; cells: [number, number, number, number][] };
  interior_color: Rgb;
  /** Piezas de la cáscara fijadas a mano */
  shell_locked: LockedShell[];
  /** Piezas retocadas en Diseñar (fijadas) y su pestaña */
  retouched: Retouched[];
}

/** Tamaños de ladrillo que se pueden usar: ancho × largo en botones */
export const BRICK_SIZES: [number, number][] = [
  [1, 1], [1, 2], [1, 3], [1, 4], [1, 6], [1, 8], [2, 2], [2, 3], [2, 4], [2, 6], [2, 8],
];

export const shapesFor = (sizes: [number, number][]): BrickShape[] =>
  sizes.flatMap(([a, b]) => [1, 3].map((plates): BrickShape => ({ kind: "block", studs: [a, b], plates })));

export const FIT_FDM: BrickFit = { stud_clearance: 0.1, hole_comp: 0.1, contour_comp: 0, base_chamfer: 0.3, forgiving: false, grip: "normal", round_extra: 0.05 };
export const FIT_RESIN: BrickFit = { stud_clearance: 0.05, hole_comp: 0, contour_comp: 0, base_chamfer: 0, forgiving: false, grip: "normal", round_extra: 0.03 };

/** Colores de la paleta de partida (nombres en español, se muestran con `t`) */
export const BASIC_PALETTE: PaletteColor[] = [
  { name: "blanco", rgb: [245, 245, 245] },
  { name: "negro", rgb: [25, 25, 25] },
  { name: "gris", rgb: [128, 128, 128] },
  { name: "rojo", rgb: [200, 30, 30] },
  { name: "azul", rgb: [30, 70, 190] },
  { name: "amarillo", rgb: [240, 210, 40] },
  { name: "verde", rgb: [40, 150, 60] },
  { name: "naranja", rgb: [240, 120, 20] },
  { name: "café", rgb: [110, 70, 40] },
  { name: "rosa", rgb: [240, 150, 180] },
  { name: "celeste", rgb: [120, 200, 240] },
  { name: "beige", rgb: [220, 200, 160] },
];

export const defaultJob = (): BrickJob => ({
  mode: "blocks",
  blocks: { min_fill: 0.5, thin_fill: 0.18, min_group: 6, slopes: true, bricks_only: true, core: true, fuse_studs: 16, side_look: true },
  grid: { system: systemFor("standard"), offset: [0, 0], border_min_fill: 0.05 },
  layout: { allowed: shapesFor(BRICK_SIZES), hollow: null, locked: [] },
  shell: { band_plates: 3, max_studs: 4, min_grip: 1, joint_gap: 0.1, round_socket_extra: 0.05, stud_margin: 0.6 },
  fit: { ...FIT_FDM },
  palette: { colors: [] },
  overrides: { pieces: {}, cells: [] },
  interior_color: [160, 160, 160],
  shell_locked: [],
  retouched: [],
});

/** Es uno de los tamaños de la lista fija (ladrillo o placa) */
export const isListedShape = (s: BrickShape) =>
  s.kind === "block" && (s.plates === 1 || s.plates === 3) && BRICK_SIZES.some(([a, b]) => (a === s.studs[0] && b === s.studs[1]) || (a === s.studs[1] && b === s.studs[0]));

/** Qué tamaño final debe tener el modelo (el alto en ladrillos vale tres placas cada uno) */
export type TargetMode = "original" | "height_plates" | "height_mm" | "width_studs";
export interface BrickTarget {
  mode: TargetMode;
  value: number;
}

export const gridTarget = (target: BrickTarget) =>
  target.mode === "height_plates"
    ? { height_plates: Math.max(1, Math.round(target.value * 3)) }
    : target.mode === "height_mm"
      ? { height_mm: Math.max(1, target.value) }
      : target.mode === "width_studs"
        ? { width_studs: Math.max(1, Math.round(target.value)) }
        : undefined;

// ── Lo que devuelve el backend ──

export interface GridStats {
  size: V3;
  inside: number;
  border: number;
  outside: number;
  size_mm: V3;
  studs: [number, number];
  plates: number;
}

export interface LayoutReport {
  pieces: number;
  islands: number;
  loose_groups: number;
  seams: number;
  weak: number[];
  beams?: number;
  reinforcements?: { piece: number; kind: "fill_hollow" | "thin_model" | "glue"; cells: V3[]; studs: number }[];
  hollowed_cells: number;
  center_of_mass: V3;
  stable: boolean;
  counts: [BrickShape, number][];
}

export interface ColorCount {
  name: string;
  rgb: Rgb;
  pieces: number;
}

export interface PlanSummary {
  grid: GridStats;
  layout: LayoutReport;
  interior_pieces: number;
  shell_pieces: number;
  loose: number[];
  blocked: number[];
  splits: number;
  compatible: boolean;
  /** Piezas fijadas que esta vez no se usaron: la rejilla cambió */
  stale: number[];
  scale: number;
  colors: ColorCount[];
  notes: string[];
  mode?: BrickMode;
  quality?: BlocksQuality | null;
  blocks?: { filled: number; thin_kept: number; crumbs: number; slopes?: number; slope_spots?: number; cores?: number; fused?: number; fused_bricks?: number };
}

export interface ShellReport {
  pieces: number;
  studs: number;
  loose: number[];
  blocked: number[];
  fragmented: number[];
  empty: number;
  volume: number;
}

export interface ColorUsage {
  color: number | null;
  name: string;
  rgb: Rgb;
  pieces: number;
  volume_mm3: number;
}

export interface PieceList {
  piece_count: number;
  pieces: { index: number; label: string; vertex_count: number; face_count: number; dimensions: V3 }[];
}

export interface BuildResult extends PieceList {
  report: ShellReport;
  colors: ColorUsage[];
  notes: string[];
}

export interface PartLine {
  standard: boolean;
  shape: BrickShape | null;
  label: string;
  color: Rgb | null;
  count: number;
  ids: number[];
}

export interface PartsSummary {
  standard: number;
  custom: number;
  shapes: number;
  colors: number;
}

export interface PartsView {
  lines: PartLine[];
  summary: PartsSummary;
  colors: ColorUsage[];
}

export interface StepView {
  number: number;
  layer: number;
  pieces: number[];
  so_far: number;
  min: V3;
  max: V3;
}

export interface StripView {
  positions: [number, number][];
  pieces: PieceList | null;
}

export interface SolvedFit {
  fit: BrickFit;
  saved: boolean;
}

export interface ViewOptions {
  interior: boolean;
  shell: boolean;
  max_layer?: number | null;
  highlight: number[];
  /** Separación de las piezas desde el centro (0 = armado) */
  explode?: number;
}

/** La pieza que se tocó en el visor y sus datos (`PickedPiece` del backend) */
export interface PickedPiece {
  id: number;
  standard: boolean;
  studs: [number, number] | null;
  plates: number | null;
  cells: number;
  layer: number;
  color: Rgb | null;
  locked: boolean;
  loose: boolean;
  blocked: boolean;
  retouched: boolean;
}

// ── Comandos ──

export const fitScale = (system: BrickSystem, target: NonNullable<ReturnType<typeof gridTarget>>) => invoke<number>("bricks_fit_scale", { system, target });
export const bestOffset = (system: BrickSystem, scale: number) => invoke<[number, number]>("bricks_best_offset", { system, scale });
export interface SizeOption {
  width_studs: number;
  scale: number;
  studs: [number, number];
  plates: number;
  size_mm: [number, number, number];
  cells: number;
  pieces: number;
  likeness: number;
  thin_kept: number;
  recommended: boolean;
}

/** Tamaños posibles para un armado de bloques (rápido: no reparte las piezas) */
export const brickSizes = (job: BrickJob, widths?: number[]) => invoke<SizeOption[]>("bricks_sizes", { job, widths: widths ?? null });

export const planBricks = (job: BrickJob, scale: number) => invoke<PlanSummary>("bricks_plan", { job, scale });
export const buildBricks = () => invoke<BuildResult>("bricks_build");
export const partsList = () => invoke<PartsView>("bricks_parts");
/** Guarda el instructivo de armado en PDF; devuelve las páginas */
export const saveBooklet = (path: string, text: { title: string; step: string; parts: string; pieces: string; custom: string }) =>
  invoke<number>("bricks_booklet", { path, text, maxPieces: null });

export const partsCsv = (path: string) => invoke<number>("bricks_parts_csv", { path });
export const buildSteps = (maxPieces: number) => invoke<StepView[]>("bricks_steps", { maxPieces });
export const makePlates = (includeStandard: boolean, byColor = false) => invoke<PieceList>("bricks_plates", { includeStandard, byColor });
export const fitStrip = (system: BrickSystem, resin: boolean, add: boolean, contour: number | null = null) => invoke<StripView>("bricks_fit_strip", { system, resin, add, contour });
export const solveContour = (system: BrickSystem, measured: number, printedWith: number, target: CalTarget | null) =>
  invoke<{ contour_comp: number; saved: boolean }>("bricks_solve_contour", { system, measured, printedWith, target });
export const fitCheck = (system: BrickSystem, fit: BrickFit) => invoke<PieceList>("bricks_fit_check", { system, fit });
export const solveFit = (system: BrickSystem, resin: boolean, chosen: number, holeComp: number | null, target: CalTarget | null) =>
  invoke<SolvedFit>("bricks_solve_fit", { system, resin, chosen, holeComp, target });
export const solveFitRound = (system: BrickSystem, resin: boolean, fit: BrickFit, chosen: number, target: CalTarget | null) =>
  invoke<SolvedFit>("bricks_solve_fit_round", { system, resin, fit, chosen, target });
export interface OpenedPiece {
  tab: number;
  name: string;
  interior: BrickPiece | null;
  shell: LockedShell | null;
}
export interface ReturnedPiece {
  check: { overlaps: [number, number][]; missing_studs: V3[]; blocked_sockets: V3[] };
  warnings: string[];
}
/** Abre la pieza `id` en una pestaña de Diseñar (la que ya tiene, si se pasa `known` y sigue) */
export const openPiece = (id: number, known: number | null) => invoke<OpenedPiece>("bricks_open_piece", { id, known });
/** Revisa cómo calza la pieza retocada en la pestaña `tab` (no cambia nada) */
export const returnPiece = (tab: number, interior: BrickPiece | null, shell: LockedShell | null) => invoke<ReturnedPiece>("bricks_return_piece", { tab, interior, shell });
export const pieceInfo = (id: number) => invoke<PickedPiece | null>("bricks_piece_info", { id });
export const pickPieceAt = (point: V3, normal: V3 | null, options: ViewOptions) => invoke<PickedPiece | null>("bricks_pick", { point, normal, options });
export const viewBricks = async (options: ViewOptions): Promise<MeshData> => decodeMesh(await invoke<ArrayBuffer>("bricks_view", { options }));

// ── Estado de la sesión (lo comparten el panel y el visor) ──

export type BricksTab = "grid" | "interior" | "shell" | "colors" | "fit" | "output";

export const [bricksJob, setBricksJob] = createSignal<BrickJob>(defaultJob());
export const [bricksTarget, setBricksTarget] = createSignal<BrickTarget>({ mode: "original", value: 12 });
export const [bricksSummary, setBricksSummary] = createSignal<PlanSummary | undefined>();
export const [bricksBuilt, setBricksBuilt] = createSignal<BuildResult | undefined>();
/** La vista previa que se dibuja en el visor (con la pestaña de ladrillos abierta) */
export const [bricksView, setBricksView] = createSignal<MeshData | undefined>();
/** Piezas abiertas en Diseñar que todavía no se devuelven al modelo */
export interface BricksEditing {
  id: number;
  tab: number;
  interior: BrickPiece | null;
  shell: LockedShell | null;
}
export const [bricksEditing, setBricksEditing] = createSignal<BricksEditing[]>([]);
export const [bricksViewOpts, setBricksViewOpts] = createSignal<{ interior: boolean; shell: boolean; layer: number | null; highlight: number[]; explode: number }>({ interior: true, shell: true, layer: null, highlight: [], explode: 0 });
/** La pieza elegida con un clic en el visor */
export const [bricksPicked, setBricksPicked] = createSignal<PickedPiece | undefined>();
/** Clic en el visor sobre la vista previa: elige la pieza que está ahí (`null` = el vacío: se deselecciona) y la resalta */
export const pickBrick = async (hit: { point: V3; normal: V3 } | null) => {
  const o = bricksViewOpts();
  const set = (p: PickedPiece | undefined) => {
    setBricksPicked(p);
    setBricksViewOpts({ ...bricksViewOpts(), highlight: p ? [p.id] : [] });
  };
  if (!hit) return set(undefined);
  try {
    const p = await pickPieceAt(hit.point, hit.normal, { interior: o.interior, shell: o.shell, max_layer: o.layer, highlight: [], explode: o.explode });
    set(p ?? undefined);
  } catch {
    set(undefined);
  }
};
/** Pinta la pieza `id` con el color `color` (índice de la paleta) o le quita el color a mano (`null`); el panel recalcula solo */
export const paintPiece = (id: number, color: number | null): void => {
  const job = bricksJob();
  const pieces = { ...job.overrides.pieces };
  if (color === null) delete pieces[String(id)];
  else pieces[String(id)] = color;
  setBricksJob({ ...job, overrides: { ...job.overrides, pieces } });
};
/** Resumen para el panel derecho */
export const bricksLine = () => {
  const s = bricksSummary();
  if (!s) return undefined;
  return t("{a} piezas estándar · {b} de cáscara", { a: s.interior_pieces, b: s.shell_pieces });
};

/** Se restauró un reparto guardado y falta recalcular la vista previa (el panel lo hace solo y baja la marca) */
export const [bricksNeedsPlan, setBricksNeedsPlan] = createSignal(false);

/** Lo que se guarda en el proyecto */
export const bricksProject = () => ({ job: bricksJob(), target: bricksTarget(), editing: bricksEditing() });
export const restoreBricks = (saved: { job?: Partial<BrickJob>; target?: BrickTarget; editing?: BricksEditing[] } | undefined) => {
  setBricksEditing(saved?.editing ?? []);
  const base = defaultJob();
  const job = saved?.job ?? {};
  const next: BrickJob = {
    ...base,
    ...job,
    blocks: { ...base.blocks, ...job.blocks },
    grid: { ...base.grid, ...job.grid },
    layout: { ...base.layout, ...job.layout },
    shell: { ...base.shell, ...job.shell },
    fit: { ...base.fit, ...job.fit },
    palette: { ...base.palette, ...job.palette },
    overrides: { ...base.overrides, ...job.overrides },
  };
  // Al deshacer o rehacer con los mismos ajustes, lo calculado sigue valiendo
  if (JSON.stringify(next) === JSON.stringify(bricksJob())) return;
  setBricksJob(next);
  setBricksTarget(saved?.target ?? { mode: "original", value: 12 });
  setBricksSummary(undefined);
  setBricksBuilt(undefined);
  setBricksView(undefined);  setBricksNeedsPlan(!!saved?.job);
};
