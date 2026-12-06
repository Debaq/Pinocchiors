import { Component, Show, For, Match, Switch, createEffect, createSignal } from "solid-js";
import { Button, Select, NumberInput } from "../ui";
import * as Icons from "../icons";
import { fmtNumber, t, tx } from "../../lib/i18n";
import { CalibrationWizard, type CalibrationApply } from "../layout/CalibrationWizard";
import { SkinPanel, type SkinPanelProps } from "./SkinPanel";
import { ArticulatePanel, type ArticulatePanelProps } from "./ArticulatePanel";
import { BricksPanel, type BricksPanelProps } from "./BricksPanel";
import { MachinePanel } from "./MachinePanel";
import { defaultSlicer } from "./SlicerSection";
import { bricksLine } from "../../lib/bricks";
import { PrinterPicture } from "./PrinterSection";
import type { CutPlane } from "../../lib/printCuts.ts";
import { saveCustomMaterial, saveCustomPrinter } from "../../lib/settings.ts";
import {
  JointsSection,
  defaultPrep,
  type PrepSettings,
  MaterialSection,
  OrientationSection,
  PlatesSection,
  PrepareAllSection,
  ReadinessSection,
  type FabInfo,
  type JointSettings,
  type JointsReport,
  type MaterialEstimate,
  type MaterialProfile,
  type OrientationOption,
  type PlateResult,
  type PlatePreview,
  type PlateSettings,
  type PrepareReport,
  type PrintPresets,
  type PrinterProfile,
  type Readiness,
} from "./PrintPrepPanel";

export type {
  FabInfo,
  PlatePreview,
  PrepSettings,
  JointSettings,
  JointsReport,
  MaterialEstimate,
  MaterialProfile,
  OrientationOption,
  PlateResult,
  PlateSettings,
  PrepareReport,
  PrepareStep,
  PrintPresets,
  PrinterProfile,
  Readiness,
} from "./PrintPrepPanel";

// ═══════════════════════════════════════════════════════════════════════════
// TYPES
// ═══════════════════════════════════════════════════════════════════════════

export interface MeshAnalysis {
  volume: number;
  surface_area: number;
  center_of_mass: [number, number, number];
  dimensions: [number, number, number];
  is_closed: boolean;
  vertex_count: number;
  triangle_count: number;
  estimated_weight: number | null;
}

export interface SubdivideResult {
  piece_count: number;
  pieces: PieceInfo[];
}

export interface PieceInfo {
  index: number;
  label: string;
  vertex_count: number;
  face_count: number;
  dimensions: [number, number, number];
}

/** Pestañas del panel izquierdo de Fabricar: preparar el modelo e imprimir (laminar, ver, enviar) */
export type FabTab = "printer" | "review" | "size" | "pieces" | "joints" | "articulate" | "bricks" | "infill" | "plates" | "skin" | "slice" | "preview" | "send";

/** Las de imprimir (el laminador) */
export const PRINT_TABS: { id: FabTab; label: string; icon: Component<{ size?: number }> }[] = [
  { id: "slice", label: "Laminar", icon: Icons.Stack },
  { id: "preview", label: "Vista previa", icon: Icons.Eye },
  { id: "send", label: "Mis impresoras", icon: Icons.Printer },
];
export const isPrintTab = (tab: FabTab | undefined) => tab === "slice" || tab === "preview" || tab === "send";

export const FAB_TABS: { id: FabTab; label: string; icon: Component<{ size?: number }> }[] = [
  { id: "printer", label: "Máquina", icon: Icons.Printer },
  { id: "review", label: "Revisar", icon: Icons.MagnifyingGlass },
  { id: "size", label: "Tamaño", icon: Icons.ArrowsOut },
  { id: "pieces", label: "Piezas", icon: Icons.Scissors },
  { id: "joints", label: "Uniones", icon: Icons.Paperclip },
  { id: "articulate", label: "Articular", icon: Icons.Bone },
  { id: "bricks", label: "Ladrillos", icon: Icons.CubeFocus },
  { id: "infill", label: "Relleno", icon: Icons.Cube },
  { id: "plates", label: "Placas", icon: Icons.GridFour },
  { id: "skin", label: "Pieles", icon: Icons.PaintBrush },
];

export interface Print3DPanelProps {
  /** Abre el asistente «Poner a punto» (calibrar impresora y filamento) */
  onTune?: () => void;
  /** «summary»: panel derecho (datos, impresora, accesos y acciones básicas); «editor»: una pestaña del panel izquierdo */
  mode?: "summary" | "editor";
  /** Con `mode="editor"`: qué pestaña mostrar */
  tab?: FabTab;
  /** Abre el panel izquierdo de Fabricar en esa pestaña */
  onOpenEditor?: (tab: FabTab) => void;
  /** Pestaña abierta en el panel izquierdo (para marcarla en el derecho) */
  editorTab?: FabTab;
  onAnalyze?: () => void;
  onScale?: (params: ScaleParams) => void;
  onUndoScale?: () => void;
  canUndoScale?: boolean;
  onSubdivide?: (config: SubdivideConfig) => void;
  onExportPiece?: (index: number) => void;
  analysis?: MeshAnalysis;
  subdivideResult?: SubdivideResult;
  canAnalyze?: boolean;
  isProcessing?: boolean;
  /** Impresoras y materiales de fábrica */
  presets?: PrintPresets;
  /** Holguras derivadas de la impresora y el material */
  fab?: FabInfo;
  onFabNeeded?: (printer: PrinterProfile, material: MaterialProfile) => void;
  /** Lo elegido (impresora, material, uniones...): si falta, el panel lo guarda él */
  /** Pieles y texturas imprimibles (zona e imagen) */
  skin?: SkinPanelProps;
  /** Articulaciones: franjas donde van (PLAN_ARTICULADOS) */
  articulate?: ArticulatePanelProps;
  /** Ladrillos: el objeto como modelo armable (PLAN_LADRILLOS) */
  bricks?: BricksPanelProps;
  /** Ver las piezas separadas y de colores en el visor */
  piecesView?: { on: boolean; explode: number; busy?: boolean; onToggle: () => void; onExplode: (v: number) => void };
  prep?: PrepSettings;
  onPrep?: (s: PrepSettings) => void;
  readiness?: Readiness;
  onCheck?: (printer: PrinterProfile, material: MaterialProfile) => void;
  orientations?: OrientationOption[];
  onSuggestOrientation?: (printer: PrinterProfile, material: MaterialProfile) => void;
  onApplyOrientation?: (down: [number, number, number]) => void;
  jointsReport?: JointsReport;
  onAddJoints?: (settings: JointSettings, printer: PrinterProfile, material: MaterialProfile) => void;
  materialEstimate?: MaterialEstimate;
  onEstimate?: (material: MaterialProfile, infill: number, hollowWall: number | null) => void;
  plateResult?: PlateResult;
  platePreview?: PlatePreview;
  /** Placa vista en 3D en el visor */
  plateView?: { plate: number | null; busy?: boolean; onView: (plate: number | null) => void };
  onPreviewPlates?: (printer: PrinterProfile, material: MaterialProfile, settings: PlateSettings) => void;
  onExportPlates?: (printer: PrinterProfile, material: MaterialProfile, settings: PlateSettings) => void;
  /** Todo de una vez: verificar, dividir, uniones, vaciar y exportar */
  prepareReport?: PrepareReport;
  onPrepareAll?: (args: {
    printer: PrinterProfile;
    material: MaterialProfile;
    subdivide: SubdivideConfig;
    joint: JointSettings | null;
    plate: PlateSettings;
  }) => void;
}

export interface ScaleParams {
  mode: string;
  factor?: number;
  /** Con el modo `axes`: factor por eje (X, Y, Z con Z arriba) */
  factors?: [number, number, number];
  target_size?: [number, number, number];
  target_volume?: number;
}

export interface SubdivideConfig {
  build_volume: [number, number, number];
  strategy?: string;
  margin?: number;
  /** Con la estrategia manual: los planos elegidos */
  planes?: CutPlane[];
}

// ═══════════════════════════════════════════════════════════════════════════
// HELPERS
// ═══════════════════════════════════════════════════════════════════════════

/** La impresora elegida en Fabricar (o la primera de fábrica) */
export function prepPrinter(prep: PrepSettings, presets?: PrintPresets): PrinterProfile {
  return prep.printer ?? presets?.printers[0] ?? { name: "Creality Ender 3", build_volume: [220, 220, 250], nozzle: 0.4, layer_height: 0.2 };
}

/** El material elegido en Fabricar (o el primero de fábrica) */
export function prepMaterial(prep: PrepSettings, presets?: PrintPresets): MaterialProfile {
  return prep.material ?? presets?.materials[0] ?? { name: "PLA", density: 1.24, max_overhang_deg: 50 };
}

/** Lo mismo que «Exportar para imprimir» (con vaciado), sin archivo: lo usa «Laminar» */
export function prepPlateInput(prep: PrepSettings, presets?: PrintPresets) {
  const plate = prep.plate;
  const hollow = prep.hollow;
  const drain = hollow && prep.drain;
  return {
    printer: prepPrinter(prep, presets),
    material: prepMaterial(prep, presets),
    format: "stl",
    spacing: plate.spacing,
    orient: plate.orient,
    contour: plate.contour !== false,
    hollow_wall: hollow ? prep.wall : null,
    drain: drain ? prep.drainDiameter : null,
    vent: drain && (prep.vent ?? false),
    compensate: plate.compensate !== false,
    path: "",
  };
}

function formatMm(value: number): string {
  return value.toFixed(1);
}

function formatCm3(value: number): string {
  // mm³ -> cm³
  return (value / 1000).toFixed(2);
}


// ═══════════════════════════════════════════════════════════════════════════
// COMPONENT
// ═══════════════════════════════════════════════════════════════════════════

export const Print3DPanel: Component<Print3DPanelProps> = (props) => {
  // Scale state
  const [scaleFactor, setScaleFactor] = createSignal(1.0);
  const [targetSize, setTargetSize] = createSignal<[number, number, number]>([100, 100, 100]);
  // Candado de proporción: con él, cambiar una medida cambia las tres con el mismo factor
  const [lockRatio, setLockRatio] = createSignal(true);
  const currentDims = () => props.analysis?.dimensions;
  // La medida final parte de la actual y se rehace cuando el modelo cambia (se escala, se deshace...)
  createEffect(() => {
    const d = currentDims();
    if (d) setTargetSize([d[0], d[1], d[2]]);
  });
  const setAxis = (axis: number, value: number) => {
    const d = currentDims();
    if (!d || !(value > 0)) return;
    if (lockRatio()) {
      const f = value / d[axis];
      setTargetSize([d[0] * f, d[1] * f, d[2] * f]);
    } else {
      const next = [...targetSize()] as [number, number, number];
      next[axis] = value;
      setTargetSize(next);
    }
  };
  /** Cuánto hay que escalar cada eje para llegar a la medida final */
  const targetFactors = (): [number, number, number] | undefined => {
    const d = currentDims();
    if (!d || d.some((x) => !(x > 1e-9))) return undefined;
    const t3 = targetSize();
    return [t3[0] / d[0], t3[1] / d[1], t3[2] / d[2]];
  };

  // Impresora y material, y lo demás de la preparación (viven en el proyecto)
  const [localPrep, setLocalPrep] = createSignal<PrepSettings>(defaultPrep);
  const prep = () => props.prep ?? localPrep();
  const patch = (p: Partial<PrepSettings>) => {
    const next = { ...prep(), ...p };
    setLocalPrep(next);
    props.onPrep?.(next);
  };
  const printer = (): PrinterProfile => prepPrinter(prep(), props.presets);
  const material = (): MaterialProfile => prepMaterial(prep(), props.presets);
  createEffect(() => props.onFabNeeded?.(printer(), material()));
  const joint = () => prep().joint;
  const setJoint = (joint: JointSettings) => patch({ joint });
  // El relleno es uno solo: el del laminador (si se cambió) o el de Fabricar
  const infill = () => {
    const v = parseFloat(String(prep().slicer?.overrides?.["sparse_infill_density"] ?? ""));
    return Number.isFinite(v) ? v : prep().infill;
  };
  const setInfill = (infill: number) => {
    const slicer = prep().slicer ?? defaultSlicer;
    patch({ infill, slicer: { ...slicer, overrides: { ...slicer.overrides, sparse_infill_density: `${Math.round(infill)}%` } } });
  };
  const hollow = () => prep().hollow;
  const setHollow = (hollow: boolean) => patch({ hollow });
  const wall = () => prep().wall;
  const setWall = (wall: number) => patch({ wall });
  const drain = () => prep().drain;
  const setDrain = (drain: boolean) => patch({ drain });
  const vent = () => prep().vent ?? false;
  const setVent = (vent: boolean) => patch({ vent });
  const drainDiameter = () => prep().drainDiameter;
  const setDrainDiameter = (drainDiameter: number) => patch({ drainDiameter });
  const plate = () => prep().plate;
  const setPlate = (plate: PlateSettings) => patch({ plate });
  // Asistente de calibración: lo que calcula se aplica a la impresora y al material elegidos
  const [calibrating, setCalibrating] = createSignal(false);
  const applyCalibration = (r: CalibrationApply) => {
    if (r.savePrinterAs) saveCustomPrinter(r.printer);
    if (r.saveMaterialAs) saveCustomMaterial(r.material);
    patch({ printer: r.printer, material: r.material });
  };

  // Subdivide state
  const strategy = () => prep().cutStrategy ?? "grid";
  const setStrategy = (cutStrategy: string) => patch({ cutStrategy });
  const cuts = () => prep().cuts ?? [];
  const setCuts = (next: CutPlane[]) => patch({ cuts: next });
  const modelSize = () => props.analysis?.dimensions ?? [100, 100, 100];
  const margin = () => prep().cutMargin ?? 2.0;
  const setMargin = (cutMargin: number) => patch({ cutMargin });

  // Necesita el análisis antes (medidas y volumen): si falta, se ofrece hacerlo
  const needsAnalysis = () => (
    <div class="space-y-2">
      <p class="text-[11px] text-text-dim">{t("Primero analiza el modelo para imprimir.")}</p>
      <Button onClick={props.onAnalyze} disabled={!props.canAnalyze || props.isProcessing} loading={props.isProcessing} size="sm" fullWidth icon={<Icons.Ruler size={14} />}>
        {t("Analizar para impresión")}
      </Button>
    </div>
  );

  const plates = () => props.platePreview?.plates.length ?? props.plateResult?.plates;
  const exportPlate = (): PlateSettings => ({ ...plate(), hollowWall: hollow() ? wall() : null, drain: hollow() && drain() ? drainDiameter() : null, vent: hollow() && drain() && vent() });

  // ── Una pestaña del panel izquierdo ──
  const editor = () => (
    <Switch>
      <Match when={props.tab === "skin"}>
        <Show when={props.skin} fallback={<p class="text-[11px] text-text-dim">{t("Carga un modelo para ponerle una piel.")}</p>}>
          {(skin) => <SkinPanel {...skin()} busy={props.isProcessing} />}
        </Show>
      </Match>
      <Match when={props.tab === "articulate"}>
        <Show when={props.articulate} fallback={<p class="text-[11px] text-text-dim">{t("Carga un modelo para ponerle articulaciones.")}</p>}>
          {(articulate) => <ArticulatePanel {...articulate()} />}
        </Show>
      </Match>
      <Match when={props.tab === "bricks"}>
        <Show when={props.bricks} fallback={<p class="text-[11px] text-text-dim">{t("Carga un modelo para armarlo con ladrillos.")}</p>}>
          {(bricks) => <BricksPanel {...bricks()} />}
        </Show>
      </Match>
      <Match when={props.tab === "printer"}>
        <MachinePanel prep={prep()} onPatch={patch} presets={props.presets} printer={printer()} material={material()} onCalibrate={() => setCalibrating(true)} onTune={props.onTune} onOpenPrinters={() => props.onOpenEditor?.("send")} />
      </Match>
      <Match when={!props.analysis}>{needsAnalysis()}</Match>
      <Match when={props.tab === "review"}>
        <div class="space-y-4">
          <ReadinessSection readiness={props.readiness} busy={props.isProcessing} disabled={!props.canAnalyze} onCheck={() => props.onCheck?.(printer(), material())} />
          <OrientationSection
            options={props.orientations}
            busy={props.isProcessing}
            disabled={!props.canAnalyze}
            onSuggest={() => props.onSuggestOrientation?.(printer(), material())}
            onApply={props.onApplyOrientation}
          />
        </div>
      </Match>
      <Match when={props.tab === "size"}>
        {/* Escalar */}
        <div class="space-y-3">
          <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{t("Escalar")}</h4>

          <div class="space-y-2">
            <div class="flex gap-2 items-end">
              <NumberInput
                label="×"
                value={scaleFactor()}
                onChange={setScaleFactor}
                min={0.01}
                max={100}
                step={0.1}
              />
              <Button
                onClick={() => props.onScale?.({ mode: "uniform", factor: scaleFactor() })}
                disabled={props.isProcessing}
                variant="default"
                size="sm"
              >
                {t("Escalar")}
              </Button>
            </div>

            <div class="flex items-center justify-between">
              <p class="text-[10px] text-text-dim">{t("Medida final (mm):")}</p>
              <button
                class={`flex items-center gap-1 px-1.5 h-5 rounded text-[10px] border ${lockRatio() ? "border-accent text-accent bg-accent/10" : "border-border text-text-muted hover:text-text"}`}
                onClick={() => setLockRatio(!lockRatio())}
                title={lockRatio() ? t("Las tres medidas cambian juntas, con la misma proporción") : t("Cada medida cambia sola: el modelo se estira")}
                aria-pressed={lockRatio()}
              >
                <Icons.Lock size={10} />
                {lockRatio() ? t("Proporción fija") : t("Proporción libre")}
              </button>
            </div>
            <div class="flex gap-1.5">
              <For each={["X", "Y", "Z"]}>
                {(axis, i) => (
                  <NumberInput label={axis} value={Number(targetSize()[i()].toFixed(2))} onChange={(v) => setAxis(i(), v)} min={0.1} step={1} />
                )}
              </For>
            </div>
            <Show when={targetFactors()}>
              {(f) => (
                <p class="text-[10px] text-text-dim">
                  {lockRatio() ? t("Escala ×{f}", { f: fmtNumber(f()[0], { maximumFractionDigits: 3 }) }) : t("Escala ×{x} · ×{y} · ×{z}", { x: fmtNumber(f()[0], { maximumFractionDigits: 3 }), y: fmtNumber(f()[1], { maximumFractionDigits: 3 }), z: fmtNumber(f()[2], { maximumFractionDigits: 3 }) })}
                </p>
              )}
            </Show>
            <Button
              onClick={() => {
                const f = targetFactors();
                if (!f) return;
                props.onScale?.(lockRatio() ? { mode: "uniform", factor: f[0] } : { mode: "axes", factors: f });
              }}
              disabled={props.isProcessing || !targetFactors() || targetFactors()!.every((x) => Math.abs(x - 1) < 1e-6)}
              variant="default"
              size="sm"
              fullWidth
            >
              {t("Escalar a esa medida")}
            </Button>
            <Button
              onClick={() => {
                const bv = printer().build_volume;
                const m = margin();
                props.onScale?.({ mode: "fit", target_size: [bv[0] - 2 * m, bv[1] - 2 * m, bv[2] - 2 * m] });
              }}
              disabled={props.isProcessing}
              variant="ghost"
              size="sm"
              fullWidth
            >
              {t("Reducir para que quepa en la cama")}
            </Button>
            <Button
              onClick={() => props.onUndoScale?.()}
              disabled={props.isProcessing || !props.canUndoScale}
              variant="ghost"
              size="sm"
              fullWidth
            >
              {t("Deshacer escala")}
            </Button>
          </div>
        </div>
      </Match>
      <Match when={props.tab === "pieces"}>
        <div class="space-y-4">
          {/* Subdividir */}
          <div class="space-y-3">
            <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{t("Subdividir")}</h4>

            <Select
              label={t("Estrategia")}
              options={[
                { value: "grid", label: t("Grid (regular)") },
                { value: "optimal", label: t("Optimal (menos cortes)") },
                { value: "zlayers", label: t("Capas Z") },
                { value: "manual", label: t("A mano (tus planos)") },
              ]}
              value={strategy()}
              onChange={setStrategy}
            />
            <Show when={strategy() === "optimal"}>
              <p class="text-[10px] text-text-dim leading-snug">{t("Reparte el modelo con el menor número de piezas (pueden girarse para caber) y corta por donde es más angosto.")}</p>
            </Show>
            <Show when={strategy() === "manual"}>
              <div class="space-y-2">
                <p class="text-[10px] text-text-dim leading-snug">{t("Cada plano corta perpendicular a un eje, a la distancia que pongas desde el borde del modelo. Se ven en el visor.")}</p>
                <For each={cuts()}>
                  {(plane, i) => (
                    <div class="grid grid-cols-[3.2rem_1fr_1fr_auto] gap-1 items-end p-1.5 rounded bg-surface/20 border border-border">
                      <Select
                        options={[{ value: "0", label: "X" }, { value: "1", label: "Y" }, { value: "2", label: "Z" }]}
                        value={String(plane.axis)}
                        onChange={(v) => {
                          const axis = Number(v) as 0 | 1 | 2;
                          setCuts(cuts().map((c, k) => (k === i() ? { ...c, axis, position: Math.min(c.position, modelSize()[axis] * 0.95) } : c)));
                        }}
                      />
                      <NumberInput
                        label={tx("corte", "A")}
                        value={Number(plane.position.toFixed(2))}
                        onChange={(v) => setCuts(cuts().map((c, k) => (k === i() ? { ...c, position: Math.max(0.1, Math.min(modelSize()[c.axis] - 0.1, v)) } : c)))}
                        min={0.1}
                        max={modelSize()[plane.axis]}
                        step={1}
                        suffix="mm"
                      />
                      <NumberInput
                        label={t("Giro")}
                        value={plane.tilt_deg}
                        onChange={(v) => setCuts(cuts().map((c, k) => (k === i() ? { ...c, tilt_deg: Math.max(-80, Math.min(80, v)) } : c)))}
                        min={-80}
                        max={80}
                        step={5}
                        suffix="°"
                      />
                      <button
                        class="h-7 w-7 flex items-center justify-center rounded text-text-muted hover:text-red hover:bg-surface/40"
                        aria-label={t("Quitar plano")}
                        onClick={() => setCuts(cuts().filter((_, k) => k !== i()))}
                      >
                        <Icons.X size={12} />
                      </button>
                    </div>
                  )}
                </For>
                <Button
                  size="sm"
                  variant="ghost"
                  fullWidth
                  onClick={() => setCuts([...cuts(), { axis: 2, position: Number((modelSize()[2] / 2).toFixed(1)), tilt_deg: 0 }])}
                >
                  {t("Agregar plano")}
                </Button>
              </div>
            </Show>

            <NumberInput
              label={t("Margen")}
              value={margin()}
              onChange={setMargin}
              min={0}
              max={20}
              step={0.5}
              suffix="mm"
            />

            <Button
              onClick={() =>
                props.onSubdivide?.({
                  build_volume: printer().build_volume,
                  strategy: strategy(),
                  margin: margin(),
                  planes: strategy() === "manual" ? cuts() : undefined,
                })
              }
              disabled={!props.canAnalyze || props.isProcessing || (strategy() === "manual" && cuts().length === 0)}
              loading={props.isProcessing}
              variant="primary"
              fullWidth
              size="sm"
              icon={<Icons.Scissors size={14} />}
            >
              {t("Subdividir")}
            </Button>
          </div>
          {/* Resultado de subdivisión */}
          <Show when={props.subdivideResult}>
            <div class="space-y-2 pt-3 border-t border-border/50">
              <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">
                {t("Piezas")} ({props.subdivideResult!.piece_count})
              </h4>

              <Show when={props.piecesView}>
                {(view) => (
                  <div class="space-y-1.5">
                    <Button size="sm" fullWidth variant={view().on ? "primary" : "default"} loading={view().busy} onClick={view().onToggle} icon={<Icons.Cube size={14} />}>
                      {view().on ? t("Volver al modelo entero") : t("Ver las piezas separadas")}
                    </Button>
                    <Show when={view().on}>
                      <NumberInput label={t("Separación")} value={view().explode} onChange={(v) => view().onExplode(Math.max(0, Math.min(2, v)))} min={0} max={2} step={0.1} suffix="×" />
                    </Show>
                  </div>
                )}
              </Show>
              <div class="space-y-1.5 max-h-48 overflow-y-auto">
                <For each={props.subdivideResult!.pieces}>
                  {(piece) => (
                    <div class="flex items-center justify-between px-2 py-1.5 rounded bg-surface/20 border border-border">
                      <div>
                        <span class="text-xs font-mono font-semibold text-text">{piece.label}</span>
                        <span class="text-[10px] text-text-dim ml-2">
                          {piece.vertex_count}v / {piece.face_count}f
                        </span>
                      </div>
                      <Button
                        onClick={() => props.onExportPiece?.(piece.index)}
                        variant="ghost"
                        size="sm"
                        icon={<Icons.Download size={12} />}
                      >
                        STL
                      </Button>
                    </div>
                  )}
                </For>
              </div>
            </div>
          </Show>
        </div>
      </Match>
      <Match when={props.tab === "joints"}>
        <Show
          when={props.subdivideResult}
          fallback={
            <div class="space-y-2">
              <p class="text-[11px] text-text-dim">{t("Las uniones van entre piezas: primero corta el modelo en piezas.")}</p>
              <Button size="sm" fullWidth icon={<Icons.Scissors size={14} />} onClick={() => props.onOpenEditor?.("pieces")}>
                {t("Ir a Piezas")}
              </Button>
            </div>
          }
        >
          <JointsSection
            fab={props.fab}
            settings={joint()}
            onSettings={setJoint}
            report={props.jointsReport}
            busy={props.isProcessing}
            hasPieces={!!props.subdivideResult}
            onAdd={() => props.onAddJoints?.(joint(), printer(), material())}
          />
        </Show>
      </Match>
      <Match when={props.tab === "infill"}>
        <MaterialSection
          infill={infill()}
          onInfill={setInfill}
          hollow={hollow()}
          onHollow={setHollow}
          wall={wall()}
          onWall={setWall}
          drain={drain()}
          onDrain={setDrain}
          drainDiameter={drainDiameter()}
          onDrainDiameter={setDrainDiameter}
          vent={vent()}
          onVent={setVent}
          estimate={props.materialEstimate}
          busy={props.isProcessing}
          disabled={!props.canAnalyze}
          onEstimate={() => props.onEstimate?.(material(), infill(), hollow() ? wall() : null)}
        />
      </Match>
      <Match when={props.tab === "plates"}>
        <PlatesSection
          settings={plate()}
          onSettings={setPlate}
          result={props.plateResult}
          preview={props.platePreview}
          viewing={props.plateView?.plate}
          viewBusy={props.plateView?.busy}
          onView={props.plateView?.onView}
          onPreview={() => props.onPreviewPlates?.(printer(), material(), plate())}
          busy={props.isProcessing}
          disabled={!props.canAnalyze}
          hasPieces={!!props.subdivideResult}
          onExport={() => props.onExportPlates?.(printer(), material(), exportPlate())}
        />
      </Match>
    </Switch>
  );

  // ── Panel derecho: datos, impresora, accesos a las pestañas y acciones básicas ──
  const summary = () => (
    <div class="space-y-4">
      <Button
        onClick={props.onAnalyze}
        disabled={!props.canAnalyze || props.isProcessing}
        loading={props.isProcessing}
        variant={props.analysis ? "ghost" : "default"}
        fullWidth
        size="sm"
        icon={<Icons.Ruler size={14} />}
      >
        {props.analysis ? t("Analizar de nuevo") : t("Analizar para impresión")}
      </Button>

      <Show when={props.analysis}>
        {(a) => (
          <div class="space-y-1 p-2.5 rounded-md bg-surface/30 border border-border">
            <InfoRow label={t("Dimensiones")} value={`${formatMm(a().dimensions[0])} × ${formatMm(a().dimensions[1])} × ${formatMm(a().dimensions[2])} mm`} />
            <InfoRow label={t("Volumen")} value={`${formatCm3(a().volume)} cm³`} />
            <div class="flex justify-between text-xs">
              <span class="text-text-muted">{t("Cerrada")}</span>
              <span class={a().is_closed ? "text-green" : "text-red"}>{a().is_closed ? t("Sí") : t("No")}</span>
            </div>
            <Show when={props.readiness}>
              {(r) => (
                <div class="flex justify-between text-xs">
                  <span class="text-text-muted">{t("¿Se puede imprimir?")}</span>
                  <span class={r().printable ? "text-green" : "text-warning"}>{r().printable ? t("Sí") : t("Hay que arreglarla")}</span>
                </div>
              )}
            </Show>
            <Show when={props.subdivideResult}>{(r) => <InfoRow label={t("Piezas")} value={String(r().piece_count)} />}</Show>
            <Show when={props.jointsReport}>{(j) => <InfoRow label={t("Uniones")} value={String(j().joints_placed)} />}</Show>
            <Show when={plates()}>{(n) => <InfoRow label={t("Placas")} value={String(n())} />}</Show>
          </div>
        )}
      </Show>

      <Show when={props.onOpenEditor}>
        <button
          type="button"
          onClick={() => props.onOpenEditor?.("printer")}
          class={`w-full space-y-1 rounded-md border p-2.5 text-left transition-colors ${props.editorTab === "printer" ? "border-orange bg-orange/10" : "border-border hover:border-orange/60"}`}
          title={t("Abrir {name} en el panel de la izquierda", { name: t("Máquina") })}
        >
          <div class="flex items-center gap-2">
            <PrinterPicture model={printer().name} size={44} />
            <div class="min-w-0 flex-1 space-y-0.5">
              <p class="text-xs font-semibold text-text truncate">{printer().name}</p>
              <p class="text-[10px] text-text-dim">{printer().build_volume.map((v) => fmtNumber(v)).join(" × ")} mm</p>
              <p class="text-[10px] text-text-dim truncate">{(prep().slicer?.filament ?? material().name).split("@")[0].trim()}</p>
            </div>
          </div>
        </button>
      </Show>

      <Show when={props.onOpenEditor}>
        <For each={[{ title: "Preparar", tabs: FAB_TABS }, { title: "Imprimir", tabs: PRINT_TABS }]}>
          {(group) => (
            <div class="space-y-1.5 pt-2 border-t border-border/50">
              <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{t(group.title)}</h4>
              <div class="grid grid-cols-4 gap-1">
                <For each={group.tabs}>
                  {(tab) => (
                    <button
                      type="button"
                      onClick={() => props.onOpenEditor?.(tab.id)}
                      class={`flex flex-col items-center gap-1 rounded border px-1 py-1.5 text-[10px] transition-colors ${
                        props.editorTab === tab.id ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text"
                      }`}
                      title={t("Abrir {name} en el panel de la izquierda", { name: t(tab.label) })}
                    >
                      <tab.icon size={16} />
                      <span class="truncate max-w-full">{t(tab.label)}</span>
                    </button>
                  )}
                </For>
              </div>
              <Show when={group.title === "Preparar" && bricksLine()}>
                {(line) => (
                  <p class="truncate text-[10px] text-text-dim" title={line()}>
                    {t("Ladrillos")}: {line()}
                  </p>
                )}
              </Show>
            </div>
          )}
        </For>
      </Show>

      <Show when={props.analysis}>
        <div class="space-y-2 pt-2 border-t border-border/50">
          <PrepareAllSection
            withJoints={prep().prepareJoints ?? true}
            onWithJoints={(prepareJoints) => patch({ prepareJoints })}
            report={props.prepareReport}
            busy={props.isProcessing}
            disabled={!props.canAnalyze}
            onPrepare={() =>
              props.onPrepareAll?.({
                printer: printer(),
                material: material(),
                subdivide: { build_volume: printer().build_volume, strategy: strategy(), margin: margin(), planes: strategy() === "manual" ? cuts() : undefined },
                joint: (prep().prepareJoints ?? true) ? joint() : null,
                plate: exportPlate(),
              })
            }
          />
        </div>
      </Show>
    </div>
  );

  return (
    <>
      <Show when={calibrating()}>
        <CalibrationWizard printer={printer()} material={material()} onApply={applyCalibration} onClose={() => setCalibrating(false)} />
      </Show>
      {props.mode === "editor" ? editor() : summary()}
    </>
  );
};

const InfoRow: Component<{ label: string; value: string }> = (props) => (
  <div class="flex justify-between text-xs gap-2">
    <span class="text-text-muted shrink-0">{props.label}</span>
    <span class="text-text font-mono truncate">{props.value}</span>
  </div>
);
