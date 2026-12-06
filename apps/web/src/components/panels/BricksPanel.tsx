import { Component, For, Show, createEffect, createResource, createSignal, on, onCleanup } from "solid-js";
import { clsx } from "clsx";
import { Button, Checkbox, NumberInput, ProgressBar, Select, Slider } from "../ui";
import * as Icons from "../icons";
import { fmtNumber, t } from "../../lib/i18n";
import { tBackend } from "../../lib/i18nBackend";
import { save } from "../../lib/files";
import { getCalibration, type CalTarget } from "../../lib/calibration";
import type { ConfirmRequest } from "../layout/ConfirmDialog";
import {
  BASIC_PALETTE,
  BRICK_SIZES,
  FIT_FDM,
  FIT_RESIN,
  bestOffset,
  bricksBuilt,
  bricksEditing,
  bricksJob,
  bricksNeedsPlan,
  bricksSummary,
  bricksTarget,
  bricksViewOpts,
  buildBricks,
  buildSteps,
  fitScale,
  brickSizes,
  type SizeOption,
  fitStrip,
  gridTarget,
  isCompatible,
  isListedShape,
  makePlates,
  openPiece,
  paintPiece,
  pickBrick,
  pieceInfo,
  bricksPicked,
  setBricksPicked,
  partsCsv,
  saveBooklet,
  partsList,
  planBricks,
  returnPiece,
  scaleKind,
  setBricksBuilt,
  setBricksNeedsPlan,
  setBricksEditing,
  setBricksJob,
  setBricksSummary,
  setBricksTarget,
  setBricksView,
  setBricksViewOpts,
  shapesFor,
  solveFit,
  solveFitRound,
  solveContour,
  fitCheck,
  systemFor,
  viewBricks,
  type BrickFit,
  type BrickGrip,
  type BrickJob,
  type BrickScaleKind,
  type BricksEditing,
  type BricksTab,
  type PartsView,
  type PieceList,
  type Rgb,
  type StepView,
  type StripView,
  type TargetMode,
} from "../../lib/bricks";

/** Fabricar → Ladrillos: convierte el objeto en un modelo armable (PLAN_LADRILLOS L7) */
export interface BricksPanelProps {
  confirm: (request: ConfirmRequest) => Promise<boolean>;
  /** Ya hay piezas en Fabricar (crear ladrillos las reemplaza) */
  hasPieces: boolean;
  /** Corre una operación que cambia las piezas como un paso que se puede deshacer; `true` si se hizo */
  applyPieces: (description: string, busyLabel: string, task: () => Promise<PieceList | undefined>) => Promise<boolean>;
  onStatus: (message: string) => void;
  /** Abre otra pestaña de Fabricar (las placas, por ejemplo) */
  onOpenTab: (tab: "plates" | "pieces") => void;
  /** Impresora física y filamento elegidos, para guardar el ajuste «Encajes» */
  calTarget?: CalTarget;
  /** La impresora elegida es de resina */
  resin: boolean;
  /** Activa la pestaña de diseño `tab` y abre Diseñar (para retocar una pieza) */
  openInDesign?: (tab: number) => Promise<void>;
}

const TABS: { id: BricksTab; label: string }[] = [
  { id: "grid", label: "Rejilla" },
  { id: "interior", label: "Interior" },
  { id: "shell", label: "Cáscara" },
  { id: "colors", label: "Colores" },
  { id: "fit", label: "Encaje" },
  { id: "output", label: "Salida" },
];

const mm = (v: number) => fmtNumber(v, { maximumFractionDigits: 1 });
const rgbHex = (c: Rgb) => `#${c.map((v) => v.toString(16).padStart(2, "0")).join("")}`;
const hexRgb = (s: string): Rgb => [parseInt(s.slice(1, 3), 16), parseInt(s.slice(3, 5), 16), parseInt(s.slice(5, 7), 16)];

const Section: Component<{ title: string; children: any }> = (p) => (
  <div class="space-y-2">
    <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{p.title}</h4>
    {p.children}
  </div>
);

const Note: Component<{ children: any; tone?: "warn" | "bad" | "ok" }> = (p) => (
  <p class={clsx("text-[11px]", p.tone === "bad" ? "text-red" : p.tone === "warn" ? "text-orange" : p.tone === "ok" ? "text-green" : "text-text-dim")}>{p.children}</p>
);

export const BricksPanel: Component<BricksPanelProps> = (props) => {
  const [tab, setTab] = createSignal<BricksTab>("grid");
  const [busy, setBusy] = createSignal<"plan" | "build" | "other" | undefined>();
  const [error, setError] = createSignal<string | undefined>();
  /** Después de la primera vista previa, se recalcula sola al cambiar ajustes */
  const [auto, setAuto] = createSignal(false);
  const job = bricksJob;
  const patch = (next: Partial<BrickJob>) => setBricksJob({ ...job(), ...next });
  const summary = bricksSummary;

  // ── Encaje medido para esta impresora + filamento (calibración guardada) ──
  const [measuredFrom, setMeasuredFrom] = createSignal<string | undefined>();
  const [measured, { refetch: refetchMeasured }] = createResource(
    () => props.calTarget,
    (tgt) =>
      getCalibration(tgt)
        .then((v) => ({ stud_clearance: v.values.brick_stud_clearance?.value, round_extra: v.values.brick_round_extra?.value, contour_comp: v.values.brick_contour_comp?.value }))
        .catch(() => undefined),
  );
  let appliedKey = "";
  createEffect(() => {
    const tgt = props.calTarget;
    const m = measured();
    const found = m ? (Object.entries(m).filter(([, v]) => v !== undefined) as [keyof BrickFit, number][]) : [];
    if (!tgt || found.length === 0) {
      setMeasuredFrom(undefined);
      return;
    }
    const key = `${tgt.printer_id}|${tgt.machine}|${tgt.filament}|${JSON.stringify(m)}`;
    setMeasuredFrom(t("Encaje medido para {printer} + {filament}", { printer: tgt.printer_name, filament: tgt.filament.split("@")[0].trim() }));
    if (key === appliedKey) return;
    appliedKey = key;
    const fit = { ...bricksJob().fit };
    // La tira ya incluye lo que la impresora achica los agujeros: no se suma otra vez
    if (m?.stud_clearance !== undefined) fit.hole_comp = 0;
    for (const [k, v] of found) (fit as unknown as Record<string, number>)[k] = v;
    if (JSON.stringify(fit) !== JSON.stringify(bricksJob().fit)) setBricksJob({ ...bricksJob(), fit });
  });

  // ── Vista previa (plan) ──
  let again = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  onCleanup(() => clearTimeout(timer));
  const planNow = async () => {
    if (busy() === "plan") {
      again = true;
      return;
    }
    setBusy("plan");
    setError(undefined);
    try {
      do {
        again = false;
        const target = gridTarget(bricksTarget());
        const scale = target ? await fitScale(job().grid.system, target) : 1;
        const result = await planBricks(job(), scale);
        setBricksSummary(result);
        setBricksBuilt(undefined);
        setSteps(undefined);
        setParts(undefined);
        setAuto(true);
      } while (again);
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  // Un reparto guardado en el proyecto: la vista previa se recalcula sola una vez
  createEffect(() => {
    if (!bricksNeedsPlan() || summary()) return;
    setBricksNeedsPlan(false);
    setTimeout(() => void planNow(), 300);
  });
  createEffect(
    on(
      [job, bricksTarget],
      () => {
        if (!auto()) return;
        clearTimeout(timer);
        timer = setTimeout(() => void planNow(), 700);
      },
      { defer: true },
    ),
  );

  // ── Lo que se ve en el visor ──
  let viewSeq = 0;
  createEffect(() => {
    const s = summary();
    const o = bricksViewOpts();
    const mine = ++viewSeq;
    if (!s) {
      setBricksView(undefined);
      return;
    }
    const handle = setTimeout(async () => {
      try {
        const data = await viewBricks({ interior: o.interior, shell: o.shell, max_layer: o.layer, highlight: o.highlight, explode: o.explode });
        if (mine === viewSeq) setBricksView(data);
      } catch (e) {
        if (mine === viewSeq) {
          setBricksView(undefined);
          if (o.interior || o.shell) setError(tBackend(String(e)));
        }
      }
    }, 120);
    onCleanup(() => clearTimeout(handle));
  });
  // La pieza elegida en el visor: si el reparto cambia, se vuelve a leer (o se suelta si ya no está)
  createEffect(
    on(
      summary,
      () => {
        const cur = bricksPicked();
        if (!cur) return;
        void pieceInfo(cur.id)
          .then((p) => setBricksPicked(p ?? undefined))
          .catch(() => setBricksPicked(undefined));
      },
      { defer: true },
    ),
  );
  const view = bricksViewOpts;
  const setView = (patch: Partial<ReturnType<typeof bricksViewOpts>>) => setBricksViewOpts({ ...view(), ...patch });
  const topLayer = () => Math.max(0, (summary()?.grid.plates ?? 1) - 1);

  // ── Crear ──
  const build = async () => {
    if (!summary()) return;
    if (
      props.hasPieces &&
      !(await props.confirm({
        title: t("Crear ladrillos"),
        message: t("Ya hay piezas en Fabricar. Al crear los ladrillos esas piezas se reemplazan por las nuevas."),
        confirmLabel: t("Crear y reemplazar"),
        danger: true,
      }))
    )
      return;
    setBusy("build");
    setError(undefined);
    try {
      const ok = await props.applyPieces(t("Crear ladrillos"), t("Armando los ladrillos..."), async () => {
        const result = await buildBricks();
        setBricksBuilt(result);
        return result;
      });
      if (ok) {
        const r = bricksBuilt();
        const notes = (r?.notes ?? []).map((n) => tBackend(n)).join(" · ");
        const line = t("Ladrillos listos: {n} piezas", { n: r?.piece_count ?? 0 });
        props.onStatus(notes ? `${line} · ${notes}` : line);
      }
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };

  // ── Rejilla ──
  const system = () => job().grid.system;
  const setSystem = (kind: BrickScaleKind, pitch?: number) => patch({ grid: { ...job().grid, system: systemFor(kind, pitch ?? system().pitch) } });
  const targetModes: { value: TargetMode; label: string }[] = [
    { value: "original", label: t("Tamaño del objeto") },
    { value: "height_plates", label: t("Alto en ladrillos") },
    { value: "height_mm", label: t("Alto en mm") },
    { value: "width_studs", label: t("Ancho en botones") },
  ];
  const [sizes, setSizes] = createSignal<SizeOption[]>();
  const measureSizes = async () => {
    setBusy("other");
    try {
      setSizes(await brickSizes(job()));
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const betterFit = async () => {
    setBusy("other");
    try {
      const target = gridTarget(bricksTarget());
      const scale = target ? await fitScale(system(), target) : 1;
      const offset = await bestOffset(system(), scale);
      patch({ grid: { ...job().grid, offset } });
      props.onStatus(t("Corrimiento: {x} y {z} botón", { x: offset[0], z: offset[1] }));
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const blocksMode = () => job().mode !== "exact";
  const gridTab = () => (
    <div class="space-y-4">
      <Section title={t("Tipo de armado")}>
        <div class="grid grid-cols-2 gap-1">
          <For each={[{ id: "blocks", label: "De bloques" }, { id: "exact", label: "Forma exacta" }] as { id: BrickJob["mode"]; label: string }[]}>
            {(o) => (
              <button
                type="button"
                class={clsx("rounded border px-1 py-1.5 text-[11px] transition-colors", job().mode === o.id ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text")}
                onClick={() => patch({ mode: o.id })}
              >
                {t(o.label)}
              </button>
            )}
          </For>
        </div>
        <Note>
          {blocksMode()
            ? t("Todo con piezas de catálogo y los botones a la vista: el modelo se aproxima, como un set armable. Más grande = más parecido.")
            : t("Interior de ladrillos y, por fuera, piezas a medida que copian la forma exacta del modelo.")}
        </Note>
        <Show when={blocksMode()}>
          <NumberInput label={t("Relleno del borde")} suffix="%" value={Math.round(job().blocks.min_fill * 100)} min={20} max={80} step={5} onChange={(v) => patch({ blocks: { ...job().blocks, min_fill: Math.min(0.8, Math.max(0.2, v / 100)) } })} />
          <Note>{t("Cuánto debe ocupar el modelo una celda del borde para que lleve pieza. Más bajo = modelo más gordo; más alto = más flaco.")}</Note>
          <Checkbox small label={t("Solo ladrillos de alto completo")} checked={job().blocks.bricks_only} onChange={(v) => patch({ blocks: { ...job().blocks, bricks_only: v } })} hint={t("La forma se ajusta a pisos de un ladrillo y las placas solo se usan para trabar: muchas menos piezas y más fácil de armar.")} />
          <Checkbox small label={t("Núcleos propios en el centro")} checked={job().blocks.core} onChange={(v) => patch({ blocks: { ...job().blocks, core: v } })} hint={t("El centro, que no se ve, se llena con pocas piezas grandes impresas en vez de muchos ladrillos.")} />
          <NumberInput label={t("Unir ladrillos en piezas de hasta")} suffix={t("botones")} value={job().blocks.fuse_studs} min={0} max={64} step={1} onChange={(v) => patch({ blocks: { ...job().blocks, fuse_studs: Math.max(0, Math.round(v)) } })} />
          <Note>{t("Los ladrillos vecinos del mismo color se imprimen juntos como una sola pieza grande, que sigue encajando con botones y sale sin soportes. Muchas menos piezas que imprimir y armar. Con 0 cada ladrillo es una pieza.")}</Note>
          <Checkbox small label={t("Costados con botones y juntas")} checked={job().blocks.side_look} onChange={(v) => patch({ blocks: { ...job().blocks, side_look: v } })} hint={t("Las piezas unidas llevan en los costados botones de adorno y líneas de junta: se ven como muchas placas puestas de lado, pero siguen siendo una sola pieza.")} />
          <Checkbox small label={t("Pendientes en los escalones")} checked={job().blocks.slopes} onChange={(v) => patch({ blocks: { ...job().blocks, slopes: v } })} hint={t("Cambia el ladrillo de la orilla de cada escalón por una pendiente: las curvas se ven más suaves. Solo donde no debilita el armado.")} />
        </Show>
      </Section>
      <Show when={blocksMode() && summary()?.quality}>
        {(q) => (
          <Section title={t("Calidad del armado")}>
            <Note tone={q().ok ? "ok" : "warn"}>{q().ok ? t("Listo para armar: todo trabado, estable y sin agarres débiles") : t("Todavía no está para entregar: revisa los avisos")}</Note>
            <p class="text-[11px] text-text">{t("{n} piezas", { n: q().pieces })}</p>
            <Show when={(summary()?.blocks?.fused ?? 0) > 0}>
              <p class="text-[11px] text-text-muted">{t("{n} piezas unidas, que juntan {m} ladrillos", { n: summary()?.blocks?.fused ?? 0, m: summary()?.blocks?.fused_bricks ?? 0 })}</p>
            </Show>
            <Show when={(summary()?.blocks?.cores ?? 0) > 0 && (summary()?.blocks?.fused ?? 0) === 0}>
              <p class="text-[11px] text-text-muted">{t("{n} núcleos propios en el centro", { n: summary()?.blocks?.cores ?? 0 })}</p>
            </Show>
            <Show when={(summary()?.blocks?.slopes ?? 0) > 0}>
              <p class="text-[11px] text-text-muted">{t("{n} pendientes en los escalones", { n: summary()?.blocks?.slopes ?? 0 })}</p>
            </Show>
            <p class="text-[11px] text-text-muted">{t("Placas 1×1: {p} % de las piezas", { p: Math.round(q().tiny_share * 100) })}</p>
            <p class="text-[11px] text-text-muted">{t("Volumen del armado: {p} % del modelo", { p: Math.round(q().volume_ratio * 100) })}</p>
            <Show when={q().loose_groups > 0}>
              <Note tone="bad">{t("{n} grupos de piezas no quedan trabados con el resto", { n: q().loose_groups })}</Note>
            </Show>
            <Show when={q().weak > 0}>
              <Note tone="warn">{t("{n} piezas cuelgan de muy pocos botones", { n: q().weak })}</Note>
            </Show>
          </Section>
        )}
      </Show>
      <Section title={t("Tamaño de los ladrillos")}>
        <div class="grid grid-cols-3 gap-1">
          <For each={[{ id: "standard", label: "Estándar (8 mm)" }, { id: "double", label: "Doble (16 mm)" }, { id: "custom", label: "Libre" }] as { id: BrickScaleKind; label: string }[]}>
            {(o) => (
              <button
                type="button"
                class={clsx("rounded border px-1 py-1.5 text-[11px] transition-colors", scaleKind(system()) === o.id ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text")}
                onClick={() => setSystem(o.id)}
              >
                {t(o.label)}
              </button>
            )}
          </For>
        </div>
        <Show when={scaleKind(system()) === "custom"}>
          <NumberInput label={t("Paso entre botones")} suffix="mm" value={system().pitch} min={4} max={80} step={0.5} onChange={(v) => setSystem("custom", v)} />
        </Show>
        <Note>
          {scaleKind(system()) === "standard"
            ? t("Compatible con ladrillos comprados. Va bien en resina y en filamento con boquilla fina.")
            : scaleKind(system()) === "double"
              ? t("Todo al doble; calza sobre los estándar. Recomendado para filamento con boquilla de 0,4.")
              : t("Pierde la compatibilidad con ladrillos comprados.")}
        </Note>
      </Section>
      <Section title={t("Tamaño del modelo")}>
        <Select
          options={targetModes}
          value={bricksTarget().mode}
          onChange={(v) => setBricksTarget({ ...bricksTarget(), mode: v as TargetMode })}
        />
        <Show when={bricksTarget().mode !== "original"}>
          <NumberInput
            label={targetModes.find((m) => m.value === bricksTarget().mode)?.label}
            value={bricksTarget().value}
            min={1}
            step={bricksTarget().mode === "height_mm" ? 5 : 1}
            onChange={(v) => setBricksTarget({ ...bricksTarget(), value: Math.max(1, v) })}
          />
        </Show>
        <Show when={blocksMode()}>
          <Button size="sm" fullWidth disabled={busy() !== undefined} onClick={() => void measureSizes()} hint={t("Mide el modelo armado en varios tamaños: cuántas piezas lleva y cuánto se parece al original")}>
            {t("Ayúdame a elegir el tamaño")}
          </Button>
          <Show when={sizes()}>
            {(list) => (
              <div class="space-y-1">
                <For each={list()}>
                  {(o) => (
                    <button
                      type="button"
                      class={clsx(
                        "w-full rounded border px-2 py-1 text-left text-[11px] transition-colors",
                        bricksTarget().mode === "width_studs" && bricksTarget().value === o.width_studs ? "border-orange bg-orange/15" : "border-border hover:border-orange/60",
                      )}
                      onClick={() => setBricksTarget({ mode: "width_studs", value: o.width_studs })}
                    >
                      <span class="flex justify-between text-text">
                        <span>
                          {t("{n} botones", { n: o.width_studs })} · {mm(Math.max(o.size_mm[0], o.size_mm[2]))} × {mm(o.size_mm[1])} mm
                        </span>
                        <Show when={o.recommended}>
                          <span class="text-orange">{t("Recomendado")}</span>
                        </Show>
                      </span>
                      <span class="block text-text-muted">
                        {t("Unas {n} piezas · se parece {p} %", { n: o.pieces, p: Math.round(o.likeness * 100) })}
                        {o.thin_kept > 0 ? ` · ${t("engrosa partes finas")}` : ""}
                      </span>
                    </button>
                  )}
                </For>
                <Note>{t("Largo × alto. El recomendado es el más chico que ya se parece bien al modelo.")}</Note>
              </div>
            )}
          </Show>
        </Show>
      </Section>
      <Section title={t("Corrimiento de la rejilla")}>
        <div class="flex gap-2">
          <NumberInput label="X" value={job().grid.offset[0]} min={0} max={0.9} step={0.5} onChange={(v) => patch({ grid: { ...job().grid, offset: [Math.min(0.9, Math.max(0, v)), job().grid.offset[1]] } })} />
          <NumberInput label="Z" value={job().grid.offset[1]} min={0} max={0.9} step={0.5} onChange={(v) => patch({ grid: { ...job().grid, offset: [job().grid.offset[0], Math.min(0.9, Math.max(0, v))] } })} />
        </div>
        <Button size="sm" fullWidth disabled={busy() !== undefined} onClick={() => void betterFit()} hint={t("Prueba medio botón en cada eje y deja el que calza mejor con la forma")}>
          {t("Mejor calce")}
        </Button>
      </Section>
      <Show when={summary()}>
        {(s) => (
          <Section title={t("Resumen")}>
            <div class="space-y-0.5 text-[11px] text-text">
              <p>{t("{x} × {z} botones, {h} placas de alto", { x: s().grid.studs[0], z: s().grid.studs[1], h: s().grid.plates })}</p>
              <p>{t("Mide {x} × {y} × {z} mm", { x: mm(s().grid.size_mm[0]), y: mm(s().grid.size_mm[2]), z: mm(s().grid.size_mm[1]) })}</p>
              <p class="text-text-dim">{t("Celdas: {a} de interior, {b} de borde", { a: s().grid.inside, b: s().grid.border })}</p>
              <p class="text-text-dim">{t("Escala aplicada al objeto: {s}×", { s: fmtNumber(s().scale, { maximumFractionDigits: 3 }) })}</p>
            </div>
          </Section>
        )}
      </Show>
    </div>
  );

  // ── Interior ──
  const sizeOn = (size: [number, number]) => job().layout.allowed.some((p) => isListedShape(p) && p.studs[0] === size[0] && p.studs[1] === size[1]);
  /** Tamaños propios: los de la lista de piezas disponibles que no están en la lista fija */
  const customSizes = () => job().layout.allowed.filter((p) => !isListedShape(p));
  const toggleSize = (size: [number, number], on: boolean) => {
    const sizes = BRICK_SIZES.filter((s) => (s[0] === size[0] && s[1] === size[1] ? on : sizeOn(s)));
    patch({ layout: { ...job().layout, allowed: [...shapesFor(sizes.length ? sizes : [[1, 1]]), ...customSizes()] } });
  };
  const [custom, setCustom] = createSignal<[number, number, number]>([3, 3, 1]);
  const addCustom = () => {
    const [a, b, h] = custom();
    const exists = job().layout.allowed.some((p) => p.kind === "block" && p.plates === h && ((p.studs[0] === a && p.studs[1] === b) || (p.studs[0] === b && p.studs[1] === a)));
    if (exists) return props.onStatus(t("Ese tamaño ya está en la lista"));
    patch({ layout: { ...job().layout, allowed: [...job().layout.allowed, { kind: "block", studs: [a, b], plates: h }] } });
  };
  const removeCustom = (i: number) => {
    const list = customSizes();
    const gone = list[i];
    patch({ layout: { ...job().layout, allowed: job().layout.allowed.filter((p) => p !== gone) } });
  };
  const hollow = () => job().layout.hollow;
  const setHollow = (h: Partial<NonNullable<ReturnType<typeof hollow>>> | null) =>
    patch({ layout: { ...job().layout, hollow: h === null ? null : { wall_studs: 2, floor_plates: 6, column_every: 8, beam_every: 4, beam_plates: 3, ...hollow(), ...h } } });
  const interiorTab = () => (
    <div class="space-y-4">
      <Section title={t("Piezas disponibles")}>
        <div class="grid grid-cols-3 gap-x-2 gap-y-1">
          <For each={BRICK_SIZES}>
            {(size) => <Checkbox small label={`${size[0]}×${size[1]}`} checked={sizeOn(size)} onChange={(v) => toggleSize(size, v)} />}
          </For>
        </div>
        <Note>{t("Cada tamaño se usa como ladrillo y como placa. La placa de 1×1 siempre está.")}</Note>
      </Section>
      <Section title={t("Tamaños propios")}>
        <div class="grid grid-cols-3 gap-1">
          <NumberInput label={t("Ancho")} suffix={t("botones")} value={custom()[0]} min={1} max={16} step={1} onChange={(v) => setCustom([Math.min(16, Math.max(1, Math.round(v))), custom()[1], custom()[2]])} />
          <NumberInput label={t("Largo")} suffix={t("botones")} value={custom()[1]} min={1} max={16} step={1} onChange={(v) => setCustom([custom()[0], Math.min(16, Math.max(1, Math.round(v))), custom()[2]])} />
          <NumberInput label={t("Alto")} suffix={t("placas")} value={custom()[2]} min={1} max={3} step={1} onChange={(v) => setCustom([custom()[0], custom()[1], Math.min(3, Math.max(1, Math.round(v)))])} />
        </div>
        <Button size="sm" fullWidth variant="default" icon={<Icons.Plus size={12} />} onClick={addCustom}>
          {t("Agregar tamaño")}
        </Button>
        <For each={customSizes()}>
          {(p, i) => (
            <div class="flex items-center gap-2 text-[11px] text-text">
              <span class="flex-1">{t("{a} × {b} botones, {h} placas", { a: p.studs[0], b: p.studs[1], h: p.plates })}</span>
              <button type="button" class="px-1 text-text-dim hover:text-red" title={t("Quitar el tamaño")} aria-label={t("Quitar el tamaño")} onClick={() => removeCustom(i())}>
                <Icons.X size={12} />
              </button>
            </div>
          )}
        </For>
        <Note>{t("Bloques de la medida que quieras (hasta 3 placas de alto) para armar el interior, además de los de la lista.")}</Note>
      </Section>
      <Section title={t("Hueco")}>
        <Checkbox small label={t("Dejar el interior hueco")} checked={!!hollow()} onChange={(v) => setHollow(v ? {} : null)} hint={t("Deja solo una pared de botones más columnas y vigas: ahorra muchas piezas en modelos grandes")} />
        <Show when={hollow()}>
          {(h) => (
            <div class="space-y-2">
              <NumberInput label={t("Pared")} suffix={t("botones")} value={h().wall_studs} min={1} step={1} onChange={(v) => setHollow({ wall_studs: Math.max(1, Math.round(v)) })} />
              <NumberInput label={t("Piso y techo")} suffix={t("placas")} value={h().floor_plates} min={3} step={3} onChange={(v) => setHollow({ floor_plates: Math.max(3, Math.round(v)) })} />
              <NumberInput label={t("Columna cada")} suffix={t("botones")} value={h().column_every} min={0} step={1} onChange={(v) => setHollow({ column_every: Math.max(0, Math.round(v)) })} />
              <NumberInput label={t("Vigas cada")} suffix={t("ladrillos de alto")} value={h().beam_every ?? 4} min={0} step={1} onChange={(v) => setHollow({ beam_every: Math.max(0, Math.round(v)) })} />
              <NumberInput label={t("Alto de la viga")} suffix={t("placas")} value={h().beam_plates ?? 3} min={1} step={1} onChange={(v) => setHollow({ beam_plates: Math.max(1, Math.round(v)) })} />
              <Note>{t("Con 6 placas de piso y techo, dos cursos de ladrillos se cruzan y quedan trabados. 0 = sin columnas.")}</Note>
              <Note>{t("Las vigas unen las columnas entre sí y con las paredes. 0 = sin vigas.")}</Note>
              <Checkbox small label={t("Rellenar donde el agarre es débil")} checked={!!job().layout.apply_reinforcements} onChange={(v) => patch({ layout: { ...job().layout, apply_reinforcements: v } })} hint={t("Vuelve a llenar el hueco junto a las uniones que cuelgan de pocos botones")} />
            </div>
          )}
        </Show>
      </Section>
      <Show when={summary()}>
        {(s) => (
          <Section title={t("Avisos")}>
            <p class="text-[11px] text-text">{t("{n} ladrillos estándar", { n: s().layout.pieces })}</p>
            <Note tone={s().layout.loose_groups > 0 ? "bad" : "ok"}>
              {s().layout.loose_groups > 0 ? t("Trabado: {n} grupos quedaron sueltos dentro de una misma zona", { n: s().layout.loose_groups }) : t("Trabado: todo el interior queda unido")}
            </Note>
            <Show when={s().layout.seams > 0}>
              <Note tone="warn">{t("{n} costuras verticales largas: el interior puede abrirse por ahí", { n: s().layout.seams })}</Note>
            </Show>
            <Show when={s().layout.weak.length > 0}>
              <Note tone="warn">{t("{n} piezas con agarre débil (cuelgan de poco)", { n: s().layout.weak.length })}</Note>
            </Show>
            <Show when={(s().layout.reinforcements ?? []).filter((r) => r.kind === "fill_hollow").length}>
              {(n) => <Note>{t("{n} uniones débiles se arreglan rellenando el hueco: activa «Rellenar donde el agarre es débil»", { n: n() })}</Note>}
            </Show>
            <Show when={(s().layout.reinforcements ?? []).filter((r) => r.kind === "thin_model").length}>
              {(n) => <Note>{t("{n} uniones débiles están en zonas finas del modelo: conviene engrosarlo ahí o pegar", { n: n() })}</Note>}
            </Show>
            <Show when={(s().layout.reinforcements ?? []).filter((r) => r.kind === "glue").length}>
              {(n) => <Note>{t("{n} uniones débiles no tienen arreglo con piezas: conviene pegarlas", { n: n() })}</Note>}
            </Show>
            <Show when={(s().layout.beams ?? 0) > 0}>
              <p class="text-[11px] text-text-muted">{t("{n} niveles de vigas", { n: s().layout.beams ?? 0 })}</p>
            </Show>
            <Note tone={s().layout.stable ? "ok" : "warn"}>
              {s().layout.stable ? t("Estabilidad: el centro de peso cae sobre la base") : t("Estabilidad: el centro de peso cae fuera de la base, el modelo puede volcar")}
            </Note>
            <Show when={s().layout.hollowed_cells > 0}>
              <Note>{t("Celdas que quedan vacías por el hueco: {n}", { n: s().layout.hollowed_cells })}</Note>
            </Show>
          </Section>
        )}
      </Show>
    </div>
  );

  // ── Cáscara ──
  const setShell = (p: Partial<BrickJob["shell"]>) => patch({ shell: { ...job().shell, ...p } });
  const shellTab = () => (
    <div class="space-y-4">
      <Section title={t("Piezas de la cáscara")}>
        <NumberInput label={t("Alto de la franja")} suffix={t("placas")} value={job().shell.band_plates} min={1} max={6} step={1} onChange={(v) => setShell({ band_plates: Math.min(6, Math.max(1, Math.round(v))) })} />
        <Note>{t("3 placas = un ladrillo de alto.")}</Note>
        <NumberInput label={t("Lado máximo")} suffix={t("botones")} value={job().shell.max_studs} min={1} max={8} step={1} onChange={(v) => setShell({ max_studs: Math.min(8, Math.max(1, Math.round(v))) })} />
        <NumberInput label={t("Agarre mínimo")} suffix={t("botones")} value={job().shell.min_grip} min={1} step={1} onChange={(v) => setShell({ min_grip: Math.max(1, Math.round(v)) })} />
        <NumberInput label={t("Junta")} suffix="mm" value={job().shell.joint_gap} min={0} max={1} step={0.05} onChange={(v) => setShell({ joint_gap: Math.min(1, Math.max(0, v)) })} />
        <Note>{t("Junta chica: el modelo queda liso. Junta grande: las líneas entre piezas se ven.")}</Note>
      </Section>
      <Show when={summary()}>
        {(s) => (
          <Section title={t("Avisos")}>
            <p class="text-[11px] text-text">{t("{n} piezas de cáscara", { n: s().shell_pieces })}</p>
            <Show when={s().loose.length > 0}>
              <Note tone="warn">{t("{n} piezas sueltas (van pegadas, se ven en amarillo)", { n: s().loose.length })}</Note>
            </Show>
            <Show when={s().blocked.length > 0}>
              <Note tone="bad">{t("{n} piezas no entran bajando en vertical (se ven en rojo)", { n: s().blocked.length })}</Note>
            </Show>
            <Show when={s().splits > 0}>
              <Note>{t("{n} piezas se partieron en capas para poder armar", { n: s().splits })}</Note>
            </Show>
            <Show when={s().loose.length === 0 && s().blocked.length === 0}>
              <Note tone="ok">{t("Todas las piezas de la cáscara agarran y se pueden poner")}</Note>
            </Show>
          </Section>
        )}
      </Show>
      <Show when={bricksBuilt()}>
        {(b) => (
          <Section title={t("Cáscara construida")}>
            <p class="text-[11px] text-text">{t("{a} piezas con {b} botones de agarre", { a: b().report.pieces, b: b().report.studs })}</p>
            <Show when={b().report.fragmented.length > 0}>
              <Note tone="warn">{t("{n} piezas salieron en más de un pedazo", { n: b().report.fragmented.length })}</Note>
            </Show>
            <Show when={b().report.empty > 0}>
              <Note tone="warn">{t("{n} piezas quedaron sin material", { n: b().report.empty })}</Note>
            </Show>
          </Section>
        )}
      </Show>
    </div>
  );

  // ── Colores ──
  const colors = () => job().palette.colors;
  const setColors = (list: BrickJob["palette"]["colors"]) => patch({ palette: { colors: list } });
  const [paintColor, setPaintColor] = createSignal(0);
  const [paintId, setPaintId] = createSignal(1);
  const painted = () =>
    Object.entries(job().overrides.pieces)
      .map(([id, ci]) => [Number(id), ci] as [number, number])
      .sort((a, b) => a[0] - b[0]);
  const colorsTab = () => (
    <div class="space-y-4">
      <Section title={t("Paleta")}>
        <Note>{t("Los colores de tus filamentos o resinas. Cada pieza de la cáscara sale de un solo color de la paleta.")}</Note>
        <For each={colors()}>
          {(c, i) => (
            <div class="flex items-center gap-1.5">
              <input type="color" class="h-6 w-8 shrink-0 cursor-pointer rounded border border-border bg-transparent p-0" value={rgbHex(c.rgb)} onInput={(e) => setColors(colors().map((x, k) => (k === i() ? { ...x, rgb: hexRgb(e.currentTarget.value) } : x)))} />
              <input
                type="text"
                class="min-w-0 flex-1 rounded border border-border bg-surface/40 px-2 py-1 text-xs text-text outline-none focus:border-accent"
                value={c.name}
                onChange={(e) => setColors(colors().map((x, k) => (k === i() ? { ...x, name: e.currentTarget.value } : x)))}
              />
              <button type="button" class="px-1 text-text-dim hover:text-red" title={t("Quitar el color")} aria-label={t("Quitar el color")} onClick={() => setColors(colors().filter((_, k) => k !== i()))}>
                <Icons.X size={12} />
              </button>
            </div>
          )}
        </For>
        <div class="flex flex-wrap gap-1">
          <Button size="sm" variant="default" icon={<Icons.Plus size={12} />} onClick={() => setColors([...colors(), { name: t("color nuevo"), rgb: [200, 200, 200] }])}>
            {t("Agregar color")}
          </Button>
          <Button size="sm" variant="default" onClick={() => setColors(BASIC_PALETTE.map((c) => ({ ...c, name: t(c.name) })))}>
            {t("Colores de partida")}
          </Button>
          <Show when={colors().length > 0}>
            <Button size="sm" variant="ghost" onClick={() => setColors([])}>
              {t("Quitar todos")}
            </Button>
          </Show>
        </div>
      </Section>
      <Show when={colors().length > 0}>
        <Section title={t("Pintar a mano")}>
          <Note>{t("Elige un color y el número de una pieza propia: ese color le gana al de la superficie.")}</Note>
          <div class="flex flex-wrap gap-1">
            <For each={colors()}>
              {(c, i) => (
                <button
                  type="button"
                  class={clsx("h-5 w-5 rounded-sm border", paintColor() === i() ? "border-orange ring-1 ring-orange" : "border-border")}
                  style={{ background: rgbHex(c.rgb) }}
                  title={c.name}
                  aria-label={c.name}
                  onClick={() => setPaintColor(i())}
                />
              )}
            </For>
          </div>
          <div class="flex items-end gap-1">
            <div class="flex-1">
              <NumberInput label={t("Pieza número")} value={paintId()} min={1} step={1} onChange={(v) => setPaintId(Math.max(1, Math.round(v)))} />
            </div>
            <Button size="sm" variant="default" disabled={paintColor() >= colors().length} onClick={() => paintPiece(paintId(), paintColor())}>
              {t("Pintar")}
            </Button>
          </div>
          <Show when={painted().length > 0}>
            <For each={painted()}>
              {([id, ci]) => (
                <div class="flex items-center gap-2 text-[11px] text-text">
                  <span class="h-3 w-3 shrink-0 rounded-sm border border-border" style={{ background: colors()[ci] ? rgbHex(colors()[ci].rgb) : "transparent" }} />
                  <span class="flex-1 truncate">{t("Pieza {n}", { n: id })} · {colors()[ci]?.name ?? t("color quitado")}</span>
                  <Button size="sm" variant="ghost" onClick={() => paintPiece(id, null)}>
                    {t("Quitar")}
                  </Button>
                </div>
              )}
            </For>
          </Show>
        </Section>
      </Show>
      <Section title={t("Interior")}>
        <div class="flex items-center gap-2">
          <input type="color" class="h-6 w-8 shrink-0 cursor-pointer rounded border border-border bg-transparent p-0" value={rgbHex(job().interior_color)} onInput={(e) => patch({ interior_color: hexRgb(e.currentTarget.value) })} />
          <span class="text-[11px] text-text-muted">{t("Color de los ladrillos del interior (no se ven)")}</span>
        </div>
      </Section>
      <Show when={summary()}>
        {(s) => (
          <Section title={t("Uso por color")}>
            <Show when={s().colors.length > 0} fallback={<Note>{colors().length > 0 ? t("Sin colores de superficie: la cáscara sale sin colores por ahora.") : t("Sin paleta: no se separa por colores.")}</Note>}>
              <For each={s().colors}>
                {(c) => (
                  <div class="flex items-center gap-2 text-[11px] text-text">
                    <span class="h-3 w-3 shrink-0 rounded-sm border border-border" style={{ background: rgbHex(c.rgb) }} />
                    <span class="flex-1 truncate">{c.name}</span>
                    <span class="text-text-dim">{t("{n} piezas", { n: c.pieces })}</span>
                  </div>
                )}
              </For>
            </Show>
            <For each={s().notes.filter((n) => n.startsWith("Los colores"))}>{(n) => <Note tone="warn">{tBackend(n)}</Note>}</For>
          </Section>
        )}
      </Show>
    </div>
  );

  // ── Encaje ──
  const fit = () => job().fit;
  const setFit = (p: Partial<BrickFit>) => patch({ fit: { ...fit(), ...p } });
  const [strip, setStrip] = createSignal<StripView | undefined>();
  const [chosen, setChosen] = createSignal<number>(0);
  const [saved, setSaved] = createSignal<boolean | undefined>();
  const [chosenRound, setChosenRound] = createSignal<number>(0);
  const [studMeasure, setStudMeasure] = createSignal<number | undefined>();
  const [contourNote, setContourNote] = createSignal<string | undefined>();
  const useStudMeasure = async () => {
    const d = studMeasure();
    if (d === undefined) return;
    setBusy("other");
    try {
      const before = fit().contour_comp;
      const r = await solveContour(system(), d, before, props.calTarget ?? null);
      setFit({ contour_comp: r.contour_comp });
      setContourNote(
        Math.abs(r.contour_comp - before) > 0.02
          ? t("Los contornos salen {c} mm anchos por lado. Imprime la tira otra vez: sale corregida, y eliges la posición con esa.", { c: fmtNumber(r.contour_comp, { maximumFractionDigits: 3 }) })
          : t("El botón sale a la medida: sigue con las posiciones."),
      );
      if (r.saved) void refetchMeasured();
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const printCheck = async () => {
    if (
      props.hasPieces &&
      !(await props.confirm({
        title: t("Imprimir ladrillos de confirmación"),
        message: t("Ya hay piezas en Fabricar. Los ladrillos de confirmación las reemplazan."),
        confirmLabel: t("Poner los ladrillos"),
        danger: true,
      }))
    )
      return;
    setBusy("other");
    try {
      const ok = await props.applyPieces(t("Ladrillos de confirmación"), t("Armando los ladrillos de confirmación..."), async () => (await fitCheck(system(), fit())) ?? undefined);
      if (ok) props.onStatus(t("Ladrillos de confirmación listos en Piezas: imprímelos y pruébalos entre sí y con un ladrillo comprado"));
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const pickRound = async () => {
    const n = chosenRound();
    if (!n) return;
    setBusy("other");
    try {
      const r = await solveFitRound(system(), props.resin, fit(), n, props.calTarget ?? null);
      setFit({ round_extra: r.fit.round_extra });
      props.onStatus(r.saved ? t("Encaje guardado para tu impresora y filamento") : t("Encaje aplicado a este modelo"));
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  createEffect(
    on(
      [() => system(), () => props.resin],
      async () => {
        try {
          setStrip(await fitStrip(system(), props.resin, false, 0));
        } catch {
          setStrip(undefined);
        }
      },
    ),
  );
  const printStrip = async () => {
    if (
      props.hasPieces &&
      !(await props.confirm({
        title: t("Imprimir tira de prueba"),
        message: t("Ya hay piezas en Fabricar. La tira de prueba las reemplaza."),
        confirmLabel: t("Poner la tira"),
        danger: true,
      }))
    )
      return;
    setBusy("other");
    try {
      const ok = await props.applyPieces(t("Tira de prueba de encaje"), t("Armando la tira de prueba..."), async () => (await fitStrip(system(), props.resin, true, fit().contour_comp)).pieces ?? undefined);
      if (ok) props.onStatus(t("Tira de prueba lista en Piezas: ponla en una placa e imprímela"));
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const pickPosition = async () => {
    const n = chosen();
    if (!n) return;
    setBusy("other");
    try {
      const r = await solveFit(system(), props.resin, n, null, props.calTarget ?? null);
      // Solo cambia lo que mide la tira; lo demás (contornos, bisel, agarre) se conserva
      setFit({ stud_clearance: r.fit.stud_clearance, hole_comp: r.fit.hole_comp });
      setSaved(r.saved);
      props.onStatus(r.saved ? t("Encaje guardado para tu impresora y filamento") : t("Encaje aplicado a este modelo"));
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const grips: { id: BrickGrip; label: string; hint: string }[] = [
    { id: "soft", label: "Suave", hint: "Para armar y desarmar muchas veces" },
    { id: "normal", label: "Normal", hint: "El agarre de siempre" },
    { id: "firm", label: "Firme", hint: "Para exhibir: cuesta más separar" },
  ];
  const fitTab = () => (
    <div class="space-y-4">
      <Section title={t("Tira de prueba")}>
        <Note>{t("Imprime la tira, prueba cuál posición calza justa y márcala acá. Conviene hacerlo antes de un modelo grande.")}</Note>
        <Button size="sm" fullWidth icon={<Icons.Printer size={14} />} disabled={busy() !== undefined} onClick={() => void printStrip()}>
          {t("Imprimir tira de prueba")}
        </Button>
        <p class="text-[11px] text-text-muted">{t("1. Mide un botón de la tira con el calibre")}</p>
        <div class="flex items-end gap-1.5">
          <div class="flex-1">
            <NumberInput label={t("Diámetro de un botón")} suffix="mm" value={studMeasure()} min={system().stud_diameter - 0.6} max={system().stud_diameter + 0.6} step={0.01} onChange={(v) => setStudMeasure(v)} />
          </div>
          <Button size="sm" variant="default" disabled={studMeasure() === undefined || busy() !== undefined} onClick={() => void useStudMeasure()}>
            {t("Usar medida")}
          </Button>
        </div>
        <Show when={contourNote()}>{(n) => <Note>{n()}</Note>}</Show>
        <Show when={strip()}>
          {(st) => (
            <div class="space-y-2">
              <p class="text-[11px] text-text-muted">{t("2. ¿Cuál posición calzó?")}</p>
              <div class="flex flex-wrap gap-1">
                <For each={st().positions}>
                  {([n, clearance]) => (
                    <button
                      type="button"
                      class={clsx("rounded border px-2 py-1 text-[11px] transition-colors", chosen() === n ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text")}
                      title={t("Holgura {c} mm", { c: fmtNumber(clearance, { minimumFractionDigits: 2, maximumFractionDigits: 3 }) })}
                      onClick={() => setChosen(n)}
                    >
                      {n} · {clearance > 0 ? "+" : ""}
                      {fmtNumber(clearance, { minimumFractionDigits: 2, maximumFractionDigits: 3 })}
                    </button>
                  )}
                </For>
              </div>
              <Button size="sm" fullWidth variant="default" disabled={!chosen() || busy() !== undefined} onClick={() => void pickPosition()}>
                {t("Usar esta posición")}
              </Button>
              <p class="text-[11px] text-text-muted">{t("3. ¿Cuál posición de huecos redondos calzó? (los de las piezas de la cáscara)")}</p>
              <div class="flex flex-wrap gap-1">
                <For each={st().positions}>
                  {([n]) => (
                    <button
                      type="button"
                      class={clsx("rounded border px-2 py-1 text-[11px] transition-colors", chosenRound() === n ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text")}
                      onClick={() => setChosenRound(n)}
                    >
                      {n}
                    </button>
                  )}
                </For>
              </div>
              <Button size="sm" fullWidth variant="default" disabled={!chosenRound() || busy() !== undefined} onClick={() => void pickRound()}>
                {t("Usar esta posición para la cáscara")}
              </Button>
              <Show when={saved() !== undefined}>
                <Note tone={saved() ? "ok" : undefined}>
                  {saved() ? t("Guardado como ajuste «Encajes» de tu impresora y filamento.") : t("Aplicado a este modelo. Elige una impresora y un filamento en «Poner a punto» para guardarlo.")}
                </Note>
              </Show>
            </div>
          )}
        </Show>
      </Section>
      <Section title={t("Confirmar")}>
        <Note>{t("Tres ladrillos de verdad con el encaje de abajo. Deben agarrar entre sí y con un ladrillo comprado, y soltarse con los dedos. Si quedan duros, sube la holgura del botón; si se caen, bájala.")}</Note>
        <Button size="sm" fullWidth icon={<Icons.Printer size={14} />} disabled={busy() !== undefined} onClick={() => void printCheck()}>
          {t("Imprimir ladrillos de confirmación")}
        </Button>
      </Section>
      <Section title={t("Valores del encaje")}>
        <Show when={measuredFrom()}>{(m) => <Note tone="ok">{m()}</Note>}</Show>
        <NumberInput label={t("Holgura del botón")} suffix="mm" value={fit().stud_clearance} min={-0.5} max={0.5} step={0.025} onChange={(v) => setFit({ stud_clearance: v })} />
        <NumberInput label={t("Holgura de más en la cáscara")} suffix="mm" value={fit().round_extra ?? 0.05} min={-0.3} max={0.5} step={0.025} onChange={(v) => setFit({ round_extra: v })} />
        <NumberInput label={t("Agujeros que salen chicos")} suffix="mm" value={fit().hole_comp} min={0} max={0.5} step={0.025} onChange={(v) => setFit({ hole_comp: Math.max(0, v) })} />
        <NumberInput label={t("Contornos que salen anchos")} suffix="mm" value={fit().contour_comp} min={-0.08} max={0.3} step={0.005} onChange={(v) => setFit({ contour_comp: v })} />
        <NumberInput label={t("Bisel de la base")} suffix="mm" value={fit().base_chamfer} min={0} max={1} step={0.05} onChange={(v) => setFit({ base_chamfer: Math.max(0, v) })} />
        <Button size="sm" variant="ghost" onClick={() => patch({ fit: { ...(props.resin ? FIT_RESIN : FIT_FDM), grip: fit().grip, forgiving: fit().forgiving } })}>
          {t("Valores de partida")}
        </Button>
      </Section>
      <Section title={t("Fuerza de agarre")}>
        <div class="grid grid-cols-3 gap-1">
          <For each={grips}>
            {(g) => (
              <button
                type="button"
                class={clsx("rounded border px-1 py-1.5 text-[11px] transition-colors", fit().grip === g.id ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text")}
                title={t(g.hint)}
                onClick={() => setFit({ grip: g.id })}
              >
                {t(g.label)}
              </button>
            )}
          </For>
        </div>
        <Checkbox small label={t("Encaje que perdona")} checked={fit().forgiving} onChange={(v) => setFit({ forgiving: v })} hint={t("Botón hueco y tubo ranurado que ceden un poco: aguanta más error de la impresora a cambio de algo menos de agarre")} />
      </Section>
    </div>
  );

  // ── Salida ──
  const [parts, setParts] = createSignal<PartsView | undefined>();
  const [steps, setSteps] = createSignal<StepView[] | undefined>();
  const [stepIndex, setStepIndex] = createSignal(0);
  const [perStep, setPerStep] = createSignal(8);
  const [withStandard, setWithStandard] = createSignal(true);
  const [byColor, setByColor] = createSignal(false);
  const guard = async (task: () => Promise<void>) => {
    setBusy("other");
    setError(undefined);
    try {
      await task();
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  const loadParts = () =>
    guard(async () => {
      setParts(await partsList());
    });
  const exportCsv = () =>
    guard(async () => {
      const path = await save({ defaultPath: "ladrillos.csv", filters: [{ name: "CSV", extensions: ["csv"] }] });
      if (!path) return;
      const n = await partsCsv(path);
      props.onStatus(t("Lista guardada: {n} líneas", { n }));
    });
  const exportBooklet = () =>
    guard(async () => {
      const path = await save({ defaultPath: "instructivo.pdf", filters: [{ name: "PDF", extensions: ["pdf"] }] });
      if (!path) return;
      const n = await saveBooklet(path, { title: t("Modelo de ladrillos"), step: t("Paso"), parts: t("Piezas"), pieces: t("piezas"), custom: t("a medida") });
      props.onStatus(t("Instructivo guardado: {n} páginas", { n }));
    });
  const goStep = (index: number, list: StepView[] | undefined = steps()) => {
    if (!list || list.length === 0) return;
    const i = Math.min(list.length - 1, Math.max(0, index));
    setStepIndex(i);
    // Se ve todo lo armado hasta ese paso (lo de capas más altas queda fuera) y las piezas nuevas resaltadas
    setView({ layer: list[i].layer + 2 > topLayer() ? null : Math.max(list[i].layer + 2, 0), highlight: list[i].pieces });
  };
  const loadSteps = () =>
    guard(async () => {
      const list = await buildSteps(perStep());
      setSteps(list);
      goStep(0, list);
    });
  const stopSteps = () => {
    setSteps(undefined);
    setView({ layer: null, highlight: [] });
  };
  const makePlatesNow = async () => {
    if (!bricksBuilt()) return;
    setBusy("other");
    try {
      const ok = await props.applyPieces(t("Crear placas de ladrillos"), t("Preparando las piezas para imprimir..."), () => makePlates(withStandard(), byColor() && colors().length > 0));
      if (ok) {
        props.onStatus(t("Piezas listas para las placas"));
        props.onOpenTab("plates");
      }
    } catch (e) {
      setError(tBackend(String(e)));
    } finally {
      setBusy(undefined);
    }
  };
  // ── Retocar en Diseñar (L9) ──
  const [pieceId, setPieceId] = createSignal(1);
  const [returnNotes, setReturnNotes] = createSignal<{ id: number; warnings: string[] } | undefined>();
  const fixedIds = () => [...(job().layout.locked ?? []).map((p) => p.id), ...job().shell_locked.map((p) => p.id)].sort((a, b) => a - b);
  const retouchedTab = (id: number) => job().retouched.find((r) => r.id === id)?.source;
  const retouch = (id: number) =>
    guard(async () => {
      const known = bricksEditing().find((e) => e.id === id)?.tab ?? retouchedTab(id) ?? null;
      const r = await openPiece(id, known);
      const entry: BricksEditing = { id, tab: r.tab, interior: r.interior, shell: r.shell };
      setBricksEditing([...bricksEditing().filter((e) => e.id !== id), entry]);
      setView({ highlight: [id] });
      props.onStatus(t("Pieza {n} abierta en Diseñar: retócala y vuelve a «Devolver al modelo»", { n: id }));
      await props.openInDesign?.(r.tab);
    });
  const giveBack = (e: BricksEditing) =>
    guard(async () => {
      const r = await returnPiece(e.tab, e.interior, e.shell);
      const j = job();
      const locked = (j.layout.locked ?? []).filter((p) => p.id !== e.id);
      const shellLocked = j.shell_locked.filter((p) => p.id !== e.id);
      if (e.interior) locked.push({ ...e.interior, locked: true });
      if (e.shell) shellLocked.push(e.shell);
      patch({
        layout: { ...j.layout, locked },
        shell_locked: shellLocked,
        retouched: [...j.retouched.filter((x) => x.id !== e.id), { id: e.id, source: e.tab }],
      });
      setBricksEditing(bricksEditing().filter((x) => x.id !== e.id));
      setReturnNotes({ id: e.id, warnings: r.warnings });
      props.onStatus(r.warnings.length ? t("Pieza {n} fijada, con avisos de calce", { n: e.id }) : t("Pieza {n} fijada: calza con sus vecinas", { n: e.id }));
    });
  const dropEditing = (id: number) => setBricksEditing(bricksEditing().filter((e) => e.id !== id));
  const release = async (id: number) => {
    const ok = await props.confirm({
      title: t("Soltar la pieza"),
      message: t("La pieza {n} vuelve a armarse sola con los ajustes del modelo. Lo retocado deja de usarse (su pestaña de Diseñar queda).", { n: id }),
      confirmLabel: t("Soltar"),
      danger: true,
    });
    if (!ok) return;
    const j = job();
    patch({
      layout: { ...j.layout, locked: (j.layout.locked ?? []).filter((p) => p.id !== id) },
      shell_locked: j.shell_locked.filter((p) => p.id !== id),
      retouched: j.retouched.filter((x) => x.id !== id),
    });
    if (returnNotes()?.id === id) setReturnNotes(undefined);
    props.onStatus(t("Pieza {n} suelta: se arma sola", { n: id }));
  };
  const retouchSection = () => (
    <Section title={t("Retocar piezas")}>
      <Note>{t("Abre una pieza en Diseñar para cambiarle la forma. Al devolverla queda fijada: no se rehace aunque cambies los ajustes.")}</Note>
      <div class="flex items-end gap-1">
        <div class="flex-1">
          <NumberInput label={t("Pieza número")} value={pieceId()} min={1} step={1} onChange={(v) => setPieceId(Math.max(1, Math.round(v)))} />
        </div>
        <Button size="sm" variant="ghost" disabled={!summary()} onClick={() => setView({ highlight: [pieceId()] })}>
          {t("Resaltar")}
        </Button>
      </div>
      <Button size="sm" fullWidth variant="default" icon={<Icons.CubeFocus size={14} />} disabled={!summary() || busy() !== undefined} onClick={() => void retouch(pieceId())}>
        {t("Retocar en Diseñar")}
      </Button>
      <Note>{t("El número sale en la lista de piezas (tócala para elegir) y en los pasos de armado. Un ladrillo estándar llega con sus medidas; una pieza de la cáscara, como malla para diseñar encima.")}</Note>
      <Show when={bricksEditing().length > 0}>
        <p class="text-[11px] text-text-muted">{t("En Diseñar")}</p>
        <For each={bricksEditing()}>
          {(e) => (
            <div class="flex items-center gap-1 text-[11px] text-text">
              <span class="flex-1 truncate">{t("Pieza {n}", { n: e.id })}</span>
              <Button size="sm" variant="ghost" disabled={busy() !== undefined} onClick={() => void props.openInDesign?.(e.tab)}>
                {t("Abrir")}
              </Button>
              <Button size="sm" variant="primary" disabled={busy() !== undefined} onClick={() => void giveBack(e)}>
                {t("Devolver al modelo")}
              </Button>
              <button type="button" class="px-1 text-text-dim hover:text-red" title={t("Dejar de retocar (no se fija)")} aria-label={t("Dejar de retocar (no se fija)")} onClick={() => dropEditing(e.id)}>
                <Icons.X size={12} />
              </button>
            </div>
          )}
        </For>
      </Show>
      <Show when={returnNotes()}>
        {(r) => (
          <Show when={r().warnings.length > 0} fallback={<Note tone="ok">{t("La pieza {n} calza con sus vecinas.", { n: r().id })}</Note>}>
            <Note tone="warn">{t("Pieza {n}:", { n: r().id })}</Note>
            <For each={r().warnings}>{(w) => <Note tone="warn">{tBackend(w)}</Note>}</For>
          </Show>
        )}
      </Show>
      <Show when={fixedIds().length > 0}>
        <p class="text-[11px] text-text-muted">{t("Fijadas")}</p>
        <For each={fixedIds()}>
          {(id) => (
            <div class="flex items-center gap-1 text-[11px] text-text">
              <span class="flex-1 truncate">
                {t("Pieza {n}", { n: id })}
                <Show when={retouchedTab(id) !== undefined}>
                  <span class="text-text-dim"> · {t("retocada")}</span>
                </Show>
                <Show when={summary()?.stale.includes(id)}>
                  <span class="text-orange"> · {t("ya no calza con la rejilla")}</span>
                </Show>
              </span>
              <Button size="sm" variant="ghost" disabled={!summary() || busy() !== undefined} onClick={() => void retouch(id)}>
                {t("Retocar")}
              </Button>
              <Button size="sm" variant="ghost" disabled={busy() !== undefined} onClick={() => void release(id)}>
                {t("Soltar")}
              </Button>
            </div>
          )}
        </For>
      </Show>
    </Section>
  );
  const outputTab = () => (
    <div class="space-y-4">
      <Section title={t("Lista de piezas")}>
        <div class="flex gap-1">
          <Button size="sm" variant="default" disabled={!summary() || busy() !== undefined} onClick={() => void loadParts()}>
            {t("Ver la lista")}
          </Button>
          <Button size="sm" variant="default" disabled={!summary() || busy() !== undefined} onClick={() => void exportCsv()}>
            {t("Exportar CSV")}
          </Button>
        </div>
        <Button size="sm" fullWidth variant="default" disabled={!summary() || busy() !== undefined} onClick={() => void exportBooklet()} hint={t("Cuadernillo como el de un set: portada, lista de piezas con dibujo y un paso por página")}>
          {t("Guardar instructivo (PDF)")}
        </Button>
        <Show when={parts()}>
          {(p) => (
            <div class="space-y-1">
              <p class="text-[11px] text-text">{t("{a} estándar · {b} propias · {c} formas", { a: p().summary.standard, b: p().summary.custom, c: p().summary.shapes })}</p>
              <div class="max-h-48 overflow-y-auto space-y-0.5 pr-1">
                <For each={p().lines}>
                  {(l) => (
                    <div class="flex items-center gap-1">
                    <button
                      type="button"
                      class="flex min-w-0 flex-1 items-center gap-2 rounded px-0.5 text-left text-[11px] text-text hover:bg-surface/50"
                      title={t("Piezas {list}", { list: l.ids.join(", ") })}
                      onClick={() => {
                        if (l.ids.length) setPieceId(l.ids[0]);
                        setView({ highlight: l.ids });
                      }}
                    >
                      <span class="h-3 w-3 shrink-0 rounded-sm border border-border" style={{ background: l.color ? rgbHex(l.color) : "transparent" }} />
                      <span class="flex-1 truncate">{l.label}</span>
                      <span class="font-mono text-text-dim">{l.count}</span>
                    </button>
                    <Show when={!l.standard && colors().length > 0}>
                      <div class="w-24 shrink-0">
                        <Select
                          options={[{ value: "-", label: t("Sin pintar") }, ...colors().map((c, i) => ({ value: String(i), label: c.name }))]}
                          value={l.ids.length > 0 && l.ids.every((id) => job().overrides.pieces[String(id)] === job().overrides.pieces[String(l.ids[0])]) && job().overrides.pieces[String(l.ids[0])] !== undefined ? String(job().overrides.pieces[String(l.ids[0])]) : "-"}
                          onChange={(v) => {
                            for (const id of l.ids) paintPiece(id, v === "-" ? null : Number(v));
                          }}
                        />
                      </div>
                    </Show>
                    </div>
                  )}
                </For>
              </div>
            </div>
          )}
        </Show>
      </Section>
      {retouchSection()}
      <Section title={t("Pasos de armado")}>
        <NumberInput label={t("Piezas por paso")} value={perStep()} min={1} max={40} step={1} onChange={(v) => setPerStep(Math.max(1, Math.round(v)))} />
        <div class="flex gap-1">
          <Button size="sm" variant="default" disabled={!summary() || busy() !== undefined} onClick={() => void loadSteps()}>
            {steps() ? t("Rehacer los pasos") : t("Ver los pasos")}
          </Button>
          <Show when={steps()}>
            <Button size="sm" variant="ghost" onClick={stopSteps}>
              {t("Ver todo")}
            </Button>
          </Show>
        </div>
        <Show when={steps()}>
          {(list) => (
            <div class="space-y-1">
              <div class="flex items-center gap-1">
                <Button size="sm" variant="default" disabled={stepIndex() === 0} onClick={() => goStep(stepIndex() - 1)}>
                  {t("Anterior")}
                </Button>
                <span class="flex-1 text-center text-[11px] text-text">{t("Paso {n} de {total}", { n: stepIndex() + 1, total: list().length })}</span>
                <Button size="sm" variant="default" disabled={stepIndex() >= list().length - 1} onClick={() => goStep(stepIndex() + 1)}>
                  {t("Siguiente")}
                </Button>
              </div>
              <Note>{t("Piezas nuevas de este paso: {n} (en naranja). Llevas {m} puestas.", { n: list()[stepIndex()].pieces.length, m: list()[stepIndex()].so_far })}</Note>
            </div>
          )}
        </Show>
      </Section>
      <Section title={t("Placas de impresión")}>
        <Checkbox small label={t("Imprimir también los ladrillos estándar")} checked={withStandard()} onChange={setWithStandard} hint={t("Desmárcalo si los ladrillos estándar los compras: salen solo las piezas de la cáscara")} />
        <Show when={colors().length > 0}>
          <Checkbox small label={t("Una placa por color")} checked={byColor()} onChange={setByColor} hint={t("Las piezas del mismo color quedan juntas y con el nombre del color en su etiqueta")} />
        </Show>
        <Button size="sm" fullWidth variant="default" disabled={!bricksBuilt() || busy() !== undefined} onClick={() => void makePlatesNow()}>
          {t("Crear placas")}
        </Button>
        <Note>{bricksBuilt() ? t("Deja las piezas en Fabricar con los botones hacia arriba y abre la pestaña Placas.") : t("Primero crea los ladrillos.")}</Note>
      </Section>
    </div>
  );

  return (
    <div class="space-y-3">
      <p class="text-[11px] text-text-dim">{t("Convierte el objeto en un modelo armable: por dentro ladrillos estándar y por fuera piezas a medida que conservan la forma.")}</p>
      <div class="flex gap-1">
        <Button size="sm" fullWidth variant="default" icon={<Icons.Eye size={14} />} disabled={busy() !== undefined} loading={busy() === "plan"} onClick={() => void planNow()}>
          {t("Vista previa")}
        </Button>
        <Button size="sm" fullWidth variant="primary" icon={<Icons.CubeFocus size={14} />} disabled={!summary() || busy() !== undefined} loading={busy() === "build"} onClick={() => void build()}>
          {t("Crear ladrillos")}
        </Button>
      </div>
      <Show when={busy() === "plan" || busy() === "build"}>
        <ProgressBar label={busy() === "plan" ? t("Repartiendo en piezas...") : t("Dando forma a la cáscara...")} size="sm" />
      </Show>
      <Show when={error()}>{(e) => <Note tone="bad">{e()}</Note>}</Show>
      <Show when={summary()}>
        {(s) => (
          <div class="space-y-1 rounded border border-border px-2 py-1.5">
            <p class="text-[11px] text-text">{t("{a} ladrillos estándar · {b} piezas de cáscara", { a: s().interior_pieces, b: s().shell_pieces })}</p>
            <Show when={!isCompatible(system())}>
              <Note tone="warn">{t("Medida libre: no calza con ladrillos comprados.")}</Note>
            </Show>
            <div class="flex flex-wrap items-center gap-x-3 gap-y-1">
              <Checkbox small label={t("Ver interior")} checked={view().interior} onChange={(v) => setView({ interior: v })} />
              <Checkbox small label={t("Ver cáscara")} checked={view().shell} onChange={(v) => setView({ shell: v })} />
            </div>
            <Slider
              inline
              label={t("Capa")}
              min={0}
              max={topLayer()}
              step={1}
              value={view().layer ?? topLayer()}
              onChange={(v) => setView({ layer: v >= topLayer() ? null : v })}
            />
            <Slider inline label={t("Separar")} min={0} max={1} step={0.05} value={view().explode} onChange={(v) => setView({ explode: v })} />
          </div>
        )}
      </Show>
      <Show when={bricksPicked()}>
        {(p) => (
          <div class="space-y-1 rounded border border-border px-2 py-1.5">
            <div class="flex items-center gap-1">
              <span class="h-3 w-3 shrink-0 rounded-sm border border-border" style={{ background: p().color ? rgbHex(p().color!) : "transparent" }} />
              <p class="flex-1 truncate text-[11px] text-text">
                {t("Pieza {n}", { n: p().id })} ·{" "}
                {p().standard ? t("estándar {a}×{b}", { a: p().studs![0], b: p().studs![1] }) : t("de cáscara, {n} celdas", { n: p().cells })}
              </p>
              <button type="button" class="px-1 text-text-dim hover:text-red" title={t("Quitar la selección")} aria-label={t("Quitar la selección")} onClick={() => void pickBrick(null)}>
                <Icons.X size={12} />
              </button>
            </div>
            <p class="text-[11px] text-text-muted">
              {t("Capa {n}", { n: p().layer })} ·{" "}
              {p().locked || p().retouched ? t("fijada") : p().blocked ? t("bloqueada") : p().loose ? t("suelta") : t("se arma sola")}
            </p>
            <Show when={colors().length > 0}>
              <Select
                options={[{ value: "-", label: t("Sin pintar") }, ...colors().map((c, i) => ({ value: String(i), label: c.name }))]}
                value={job().overrides.pieces[String(p().id)] !== undefined ? String(job().overrides.pieces[String(p().id)]) : "-"}
                onChange={(v) => paintPiece(p().id, v === "-" ? null : Number(v))}
              />
            </Show>
            <Button size="sm" fullWidth variant="default" icon={<Icons.CubeFocus size={14} />} disabled={busy() !== undefined} onClick={() => void retouch(p().id)}>
              {t("Retocar en Diseñar")}
            </Button>
          </div>
        )}
      </Show>
      <nav class="flex flex-wrap gap-0.5 border-b border-border/50 pb-1">
        <For each={TABS.filter((x) => x.id !== "shell" || !blocksMode())}>
          {(item) => (
            <button
              type="button"
              class={clsx("rounded px-2 h-6 text-[11px] transition-colors", tab() === item.id ? "bg-orange/20 text-orange" : "text-text-muted hover:bg-surface/50 hover:text-text")}
              onClick={() => setTab(item.id)}
            >
              {t(item.label)}
            </button>
          )}
        </For>
      </nav>
      <Show when={tab() === "grid"}>{gridTab()}</Show>
      <Show when={tab() === "interior"}>{interiorTab()}</Show>
      <Show when={tab() === "shell"}>{shellTab()}</Show>
      <Show when={tab() === "colors"}>{colorsTab()}</Show>
      <Show when={tab() === "fit"}>{fitTab()}</Show>
      <Show when={tab() === "output"}>{outputTab()}</Show>
    </div>
  );
};
