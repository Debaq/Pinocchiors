import { Component, For, Match, Show, Switch, createEffect, createMemo, createResource, createSignal, on, onCleanup, onMount } from "solid-js";
import { Channel, invoke } from "@tauri-apps/api/core";
import { save } from "../../lib/files";
import { clsx } from "clsx";
import { Button, NumberInput, Select } from "../ui";
import * as Icons from "../icons";
import { fmtNumber, t } from "../../lib/i18n";
import { tBackend } from "../../lib/i18nBackend.ts";
import { loadSlicerInfo } from "../../lib/machines";
import { netPrinters, selectNetPrinter, type NetPrinter } from "../../lib/settings";
import {
  KEY_FORMAT,
  TUNE_STEPS,
  calTarget,
  fmtCal,
  fmtCalDate,
  fmtNozzle,
  getCalibration,
  stepDate,
  stepDone,
  stepStale,
  skewFactor,
  type CalibTestId,
  type CalibrationDefaults,
  type CalibrationView,
  type Reading,
  type TuneStep,
} from "../../lib/calibration";
import { PrinterPicture, SendToPrinter } from "../panels/PrinterSection";
import type { ConfirmRequest } from "./ConfirmDialog";

/** Resultado de laminar una prueba (espejo de `CalibrationSlice` en slicer.rs) */
interface CalibrationSlice {
  result: { time_s: number; filament_g: number; layers: number; warnings: string[] };
  reading: Reading;
  unit: string;
  start: number;
  end: number;
  step: number;
}

interface Progress {
  stage: string;
  percent: number;
  message: string;
}

/** Imagen para el chat de IA */
export interface ChatPicture {
  mime: string;
  data: string;
}

/** Las piezas de medidas (las mismas que arma el backend por defecto) */
const CLEARANCES = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
/** Holguras de la tira de encaje de ladrillos (las mismas de `strip_config` en bricks.rs) */
const BRICK_CLEARANCES = [-0.1, -0.05, 0, 0.05, 0.1, 0.15, 0.2];
const BRICK_STUD = 4.8;
const BLOCK = { height: 20, depth: 30, holes: [4, 6, 8, 10] };

/** Pasos cuyo resultado es de la impresora y no depende de la boquilla ni del filamento */
const KEY_BY_PRINTER = new Set<string>(["shaper_frequency", "shaper_damping", "vfa", "cornering", "skew"]);

const shortName = (name: string) => name.split("@")[0].trim();
const errText = (e: unknown) => (typeof e === "string" ? tBackend(e) : String(e));
const conn = (p: NetPrinter) => ({ kind: p.kind, address: p.address, apiKey: p.apiKey.trim() || null, checkCode: p.checkCode.trim() || null, serial: p.serial.trim() || null });

/**
 * Asistente «Poner a punto»: calibra una impresora física con un filamento, paso a paso y en el
 * orden recomendado. Cada paso lamina su prueba (con lo ya calibrado debajo), la manda a la
 * impresora o la guarda, y pregunta cuál salió mejor con un dibujo de la prueba. Lo elegido se
 * guarda por impresora y filamento (calibrations.rs) y el laminador lo usa solo.
 */
export const TuneWizard: Component<{
  /** Perfil de máquina y filamento del laminador con que abrir */
  machine?: string;
  filament?: string;
  confirm: (request: ConfirmRequest) => Promise<boolean>;
  /** Abre el chat de IA con este mensaje (y fotos) listo para mandar */
  onAskAi?: (text: string, images: ChatPicture[]) => void;
  /** Holguras, agujeros y contracción medidos: también van a los perfiles de Fabricar */
  onApplyProfiles?: (p: { fit_clearance?: number; hole_comp?: number; shrink?: [number, number, number] }) => void;
  onClose: () => void;
}> = (props) => {
  const [info] = createResource(loadSlicerInfo);
  const slicerPrinters = () => info()?.printers ?? [];
  /** Las impresoras de red que se pueden laminar (con perfil del laminador) */
  const printers = () => netPrinters().filter((n) => slicerPrinters().some((p) => p.model === n.model));
  /** Boquilla elegida en el asistente; si no, la del perfil con que se abrió, la que tiene la impresora o 0,4 */
  const [nozzleChoice, setNozzleChoice] = createSignal<number>();
  const machineOf = (n?: NetPrinter) => {
    if (!n) return undefined;
    const same = slicerPrinters().filter((p) => p.model === n.model);
    const opened = same.find((p) => p.name === props.machine);
    const want = nozzleChoice() ?? opened?.nozzle ?? n.nozzle ?? 0.4;
    return same.find((p) => Math.abs(p.nozzle - want) < 0.005) ?? opened ?? same[0];
  };
  /** Boquillas que tiene el perfil del laminador para el modelo de la impresora elegida */
  const nozzleOptions = () => {
    const n = printer();
    return slicerPrinters()
      .filter((p) => n && p.model === n.model)
      .map((p) => p.nozzle)
      .sort((a, b) => a - b);
  };

  const [printerId, setPrinterId] = createSignal<string>();
  const printer = () => printers().find((p) => p.id === printerId()) ?? printers().find((p) => machineOf(p)?.name === props.machine) ?? printers()[0];
  const machine = () => machineOf(printer());
  const [filamentName, setFilamentName] = createSignal<string>();
  const filament = () => {
    const m = machine();
    if (!m) return undefined;
    const want = filamentName() ?? props.filament;
    return want && m.filaments.includes(want) ? want : m.default_filament;
  };
  const target = () => {
    const p = printer();
    const m = machine();
    const f = filament();
    return p && m && f ? calTarget(p, m.name, f) : undefined;
  };
  const settings = () => {
    const m = machine();
    return m && filament() ? { printer: m.name, process: m.default_process, filament: filament()!, overrides: {} } : undefined;
  };
  const klipper = () => printer()?.kind === "moonraker" || printer()?.kind === "creality";

  const [view, { refetch }] = createResource(target, (tgt) => getCalibration(tgt).catch(() => undefined));
  const values = () => view()?.values ?? {};

  // ── Paso abierto ──
  const [step, setStep] = createSignal<TuneStep>();
  const [defaults, setDefaults] = createSignal<CalibrationDefaults>();
  const [range, setRange] = createSignal<{ start: number; end: number; step: number }>();
  const [sliced, setSliced] = createSignal<CalibrationSlice>();
  const [busy, setBusy] = createSignal(false);
  const [progress, setProgress] = createSignal<Progress>();
  const [error, setError] = createSignal<string>();
  const [message, setMessage] = createSignal<string>();
  const [showAdvanced, setShowAdvanced] = createSignal(false);
  /** Pressure advance: el patrón (por defecto) o la torre */
  const [paMethod, setPaMethod] = createSignal<"pattern" | "tower">("pattern");
  const testOf = (s: TuneStep): CalibTestId => (s.pattern && paMethod() === "pattern" ? s.pattern.test : s.test);
  // Escuadra de ejes: lo que se midió con el calibre
  const [skewMeasures, setSkewMeasures] = createSignal<[number | null, number | null, number | null]>([null, null, null]);

  // Lo que se elige al final
  const [pickValue, setPickValue] = createSignal<number>();
  const [height, setHeight] = createSignal<number>();
  const [zTotal, setZTotal] = createSignal(0);
  const [clearancePick, setClearancePick] = createSignal<number>();
  // Encaje de ladrillos: botón medido y posiciones que calzaron (hueco cuadrado y redondo)
  const [brickStud, setBrickStud] = createSignal<number | null>(null);
  const [brickPick, setBrickPick] = createSignal<number>();
  const [brickRound, setBrickRound] = createSignal<number>();
  const [blockSize, setBlockSize] = createSignal<[number | null, number | null, number | null]>([null, null, null]);
  const [blockHoles, setBlockHoles] = createSignal<(number | null)[]>(BLOCK.holes.map(() => null));

  onMount(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        if (step()) closeStep();
        else props.onClose();
      } else if (e.key !== "Tab") {
        e.stopPropagation();
      }
    };
    window.addEventListener("keydown", onKey, true);
    onCleanup(() => window.removeEventListener("keydown", onKey, true));
  });
  onCleanup(() => {
    if (busy()) void invoke("slicer_cancel");
  });

  // La impresora del asistente es la del envío
  createEffect(() => {
    const p = printer();
    if (p) selectNetPrinter(p.id);
  });

  const closeStep = () => {
    if (busy()) void invoke("slicer_cancel");
    setStep(undefined);
    setSliced(undefined);
    setDefaults(undefined);
    setRange(undefined);
    setError(undefined);
    setMessage(undefined);
    setPickValue(undefined);
    setHeight(undefined);
    setBrickStud(null);
    setBrickPick(undefined);
    setBrickRound(undefined);
  };

  const loadDefaults = async (s: TuneStep) => {
    const st = settings();
    if (!st) return;
    try {
      const d = await invoke<CalibrationDefaults>("calibration_defaults", { settings: st, calibration: target(), test: testOf(s), range: null });
      setDefaults(d);
      setRange({ start: d.start, end: d.end, step: d.step });
    } catch (e) {
      setError(errText(e));
    }
  };

  const openStep = async (s: TuneStep) => {
    closeStep();
    setPaMethod("pattern");
    setSkewMeasures([null, null, null]);
    setStep(s);
    setZTotal(values()["z_offset"]?.value ?? 0);
    await loadDefaults(s);
  };

  /** Cambia entre el patrón y la torre de pressure advance */
  const chooseMethod = async (m: "pattern" | "tower") => {
    const s = step();
    if (!s) return;
    if (busy()) void invoke("slicer_cancel");
    setPaMethod(m);
    setSliced(undefined);
    setDefaults(undefined);
    setRange(undefined);
    setPickValue(undefined);
    setHeight(undefined);
    setBrickStud(null);
    setBrickPick(undefined);
    setBrickRound(undefined);
    setError(undefined);
    setMessage(undefined);
    await loadDefaults(s);
  };

  // Cambiar de impresora o filamento cierra el paso abierto
  createEffect(on(() => JSON.stringify(target() ?? {}), () => closeStep(), { defer: true }));

  /** Los pasos que tocan a esta impresora */
  const steps = () => TUNE_STEPS.filter((s) => !s.klipper || klipper());
  const basic = () => steps().filter((s) => !s.advanced);
  const advanced = () => steps().filter((s) => s.advanced);
  const next = () => basic().find((s) => !stepDone(s, values()) || stepStale(s, values())) ?? advanced().find((s) => !stepDone(s, values()));

  const slice = async () => {
    const s = step();
    const st = settings();
    const r = range();
    if (!s || !st) return;
    setBusy(true);
    setError(undefined);
    setMessage(undefined);
    setSliced(undefined);
    const channel = new Channel<Progress>();
    channel.onmessage = (m) => {
      if (m.stage !== "warning") setProgress(m);
    };
    try {
      const res = await invoke<CalibrationSlice>("slice_calibration", {
        settings: st,
        calibration: target(),
        test: testOf(s),
        range: s.range && r ? { start: r.start, end: r.end, step: r.step } : null,
        onProgress: channel,
      });
      setSliced(res);
    } catch (e) {
      if (s.pattern && paMethod() === "pattern" && /patrón de pressure advance/.test(String(e))) {
        // Este motor (o esta impresora) no dibuja el patrón: se sigue con la torre sin que el usuario tenga que hacer nada
        setBusy(false);
        setProgress(undefined);
        await chooseMethod("tower");
        setMessage(t("Esta impresora o este laminador todavía no dibuja el patrón de presión al extruir: sigo con la torre."));
        await slice();
        return;
      }
      if (!/cancelad/i.test(String(e))) setError(errText(e));
    } finally {
      setBusy(false);
      setProgress(undefined);
    }
  };

  const saveGcode = async () => {
    const s = step();
    const path = await save({ title: t("Guardar gcode"), defaultPath: `calibracion_${s?.test ?? "prueba"}.gcode`, filters: [{ name: "G-code", extensions: ["gcode"] }] });
    if (!path) return;
    try {
      await invoke<number>("save_gcode", { path });
      setMessage(t("Guardado: {file}", { file: path.split("/").pop() ?? path }));
    } catch (e) {
      setError(errText(e));
    }
  };

  // ── Elegir ──
  const reading = () => sliced()?.reading ?? defaults()?.reading;
  /** Valor de la prueba a una altura (bloques o de a poco) */
  const valueAtHeight = (h: number): number | undefined => {
    const r = reading();
    if (!r) return undefined;
    if (r.kind === "blocks") {
      const last = r.blocks[r.blocks.length - 1];
      return r.blocks.find((b) => h >= b.z0 && h < b.z1)?.value ?? (last && h >= last.z1 ? last.value : r.blocks[0]?.value);
    }
    if (r.kind === "height") return r.start + (Math.max(0, Math.min(r.height_mm, h)) / r.height_mm) * (r.end - r.start);
    return undefined;
  };
  createEffect(() => {
    const h = height();
    if (h !== undefined) setPickValue(valueAtHeight(h));
  });

  /** Factor de escuadra con lo medido (de borde a borde de los postes: se resta el diámetro del poste) */
  const skewFromMeasures = () => {
    const r = reading();
    const pin = r?.kind === "skew" ? r.pin_mm : 6;
    const [ac, bd, ad] = skewMeasures();
    return ac === null || bd === null || ad === null ? undefined : skewFactor(ac - pin, bd - pin, ad - pin);
  };

  /** Lo que se guarda: clave → valor */
  const toSave = createMemo((): Record<string, number> | undefined => {
    const s = step();
    if (!s) return undefined;
    switch (s.test) {
      case "first_layer":
        return { z_offset: Math.round(zTotal() * 1000) / 1000 };
      case "clearance": {
        const i = clearancePick();
        return i === undefined ? undefined : { fit_clearance: CLEARANCES[i] };
      }
      case "block":
        return undefined;
      case "brick_fit": {
        const i = brickPick();
        const entries: Record<string, number> = {};
        if (i !== undefined) entries.brick_stud_clearance = BRICK_CLEARANCES[i];
        const j = brickRound();
        // La cáscara suma esta holgura a la del botón
        if (i !== undefined && j !== undefined) entries.brick_round_extra = Math.round((BRICK_CLEARANCES[j] - BRICK_CLEARANCES[i]) * 1000) / 1000;
        const d = brickStud();
        if (d !== null) {
          // El botón se imprimió ya compensado con lo guardado: lo que sobra se suma
          const before = values().brick_contour_comp?.value ?? 0;
          const comp = (d - (BRICK_STUD - 2 * before)) / 2;
          if (Math.abs(d - BRICK_STUD) <= 0.6) entries.brick_contour_comp = Math.min(0.3, Math.max(-0.08, Math.round(comp * 200) / 200));
        }
        // Se puede guardar solo el botón medido, para repetir la tira ya corregida
        return Object.keys(entries).length ? entries : undefined;
      }
      case "skew": {
        const f = skewFromMeasures();
        return f === undefined ? undefined : { skew_xy: Math.round(f * 1e6) / 1e6 };
      }
      case "volumetric_speed": {
        const v = pickValue();
        // Un 10 % menos que donde empezó a fallar, para ir seguro
        return v === undefined ? undefined : { max_volumetric_speed: Math.round(v * 0.9 * 10) / 10 };
      }
      case "shaper_frequency": {
        const v = pickValue();
        return v === undefined ? undefined : { shaper_freq_x: Math.round(v * 10) / 10, shaper_freq_y: Math.round(v * 10) / 10 };
      }
      default: {
        const v = pickValue();
        return v === undefined ? undefined : { [s.keys[0]]: v };
      }
    }
  });

  const store = async (entries: Record<string, number>, test: string, note: string | null = null) => {
    const tgt = target();
    if (!tgt) return;
    for (const [key, value] of Object.entries(entries)) {
      await invoke<CalibrationView>("calibration_save", { target: tgt, key, value, test, note });
    }
    await refetch();
  };

  const saveResult = async () => {
    const s = step();
    if (!s) return;
    setError(undefined);
    try {
      if (s.test === "block") {
        const [x, y, z] = blockSize();
        const holes = blockHoles();
        const firstMissing = holes.findIndex((h) => h === null);
        const measured = (firstMissing === -1 ? holes : holes.slice(0, firstMissing)) as number[];
        const r = await invoke<{ shrink: [number, number, number] | null; hole_comp: number | null }>("solve_print_calibration", {
          block: BLOCK,
          measures: { fit_clearance: null, block_size: x !== null && y !== null && z !== null ? [x, y, z] : null, block_holes: measured },
        });
        const entries: Record<string, number> = {};
        if (r.shrink) [entries.shrink_x, entries.shrink_y, entries.shrink_z] = r.shrink.map((v) => Math.max(0, Math.round(v * 100000) / 100000));
        if (r.hole_comp !== null) entries.hole_comp = Math.max(0, Math.round(r.hole_comp * 1000) / 1000);
        if (Object.keys(entries).length === 0) return setError(t("Mide al menos el bloque o un agujero"));
        await store(entries, "block");
        props.onApplyProfiles?.({ hole_comp: entries.hole_comp, shrink: r.shrink ? [entries.shrink_x, entries.shrink_y, entries.shrink_z] : undefined });
      } else {
        const entries = toSave();
        if (!entries) return;
        // Las K1 de fábrica y la AD5X guardan su propio Z: no se repite en el gcode
        let test: string = s.test === "first_layer" && printer()?.kind !== "moonraker" ? "printer" : s.test;
        let note: string | null = null;
        if (s.test === "pressure_advance") test = testOf(s);
        if (s.test === "skew") {
          const [ac, bd, ad] = skewMeasures();
          note = `AC ${ac} / BD ${bd} / AD ${ad} mm`;
          if (canApplySkew()) {
            // Sin [skew_correction] en el printer.cfg, Klipper no entiende SET_SKEW y la impresión no empieza
            const ok = await props.confirm({
              title: t("Aplicar la escuadra"),
              message: t("Se aplica sola al empezar cada impresión (SET_SKEW). Antes revisa que el printer.cfg de {printer} tenga la sección [skew_correction]: sin ella, Klipper no entiende el comando y la impresión no empieza.", { printer: printer()?.name ?? "" }),
              confirmLabel: t("Guardar y aplicar"),
            });
            if (!ok) return;
          } else {
            // K1 de fábrica o AD5X: no se puede tocar su configuración; queda anotado y no se aplica
            test = "printer";
          }
        }
        await store(entries, test, note);
        if (s.test === "clearance") props.onApplyProfiles?.({ fit_clearance: entries.fit_clearance });
      }
      closeStep();
    } catch (e) {
      setError(errText(e));
    }
  };

  // ── Primera capa en vivo ──
  /** Se puede poner SET_SKEW en el gcode: Klipper al que se puede entrar (las K1 de fábrica y la AD5X no) */
  const canApplySkew = () => printer()?.kind === "moonraker";
  const canAdjustZ = () => printer()?.kind === "moonraker" || printer()?.kind === "creality";
  const adjustZ = async (delta: number) => {
    const p = printer();
    if (!p) return;
    try {
      await invoke("printer_control", { conn: conn(p), control: { kind: "z_offset", delta } });
      setZTotal((z) => Math.round((z + delta) * 1000) / 1000);
    } catch (e) {
      setError(errText(e));
    }
  };
  const autoLevel = async () => {
    const p = printer();
    if (!p) return;
    const ok = await props.confirm({
      title: t("Medir la cama"),
      message: t("{printer} va a calentar, ir al origen y medir toda la cama (unos minutos). Asegúrate de que la cama esté limpia y vacía.", { printer: p.name }),
      confirmLabel: t("Medir la cama"),
    });
    if (!ok) return;
    try {
      await invoke("printer_control", { conn: conn(p), control: { kind: "auto_level" } });
      setMessage(t("Midiendo la cama en {printer}...", { printer: p.name }));
    } catch (e) {
      setError(errText(e));
    }
  };

  /** Input shaping con el acelerómetro de la impresora (K1): mide y guarda en la impresora */
  const autoShaper = async () => {
    const p = printer();
    if (!p) return;
    const ok = await props.confirm({
      title: t("Medir vibraciones"),
      message: t("{printer} va a sacudir el cabezal y la cama para medir sus vibraciones con el acelerómetro y guardar el resultado en su configuración (unos minutos, hace ruido). Solo sirve si tiene acelerómetro (las K1 sí).", { printer: p.name }),
      confirmLabel: t("Medir vibraciones"),
    });
    if (!ok) return;
    try {
      await invoke("printer_control", { conn: conn(p), control: { kind: "input_shaper" } });
      setMessage(t("{printer} está midiendo sus vibraciones. Lo guarda ella misma: si sale bien, no hace falta imprimir la torre.", { printer: p.name }));
    } catch (e) {
      setError(errText(e));
    }
  };

  // ── IA ──
  const askAi = async () => {
    const s = step();
    const p = printer();
    if (!s || !p || !props.onAskAi) return;
    const r = reading();
    const lines = [
      t("Estoy calibrando {printer} ({machine}) con el filamento «{filament}» en Pinocchio.", { printer: p.name, machine: machine()?.name ?? "", filament: filament() ?? "" }),
      t("Paso: {title}. {fixes}", { title: t(s.title), fixes: t(s.fixes) }),
      t("Qué hay que mirar: {look}", { look: t(s.pattern && paMethod() === "pattern" ? s.pattern.look : s.look) }),
    ];
    if (r?.kind === "blocks") lines.push(t("Bloques de abajo hacia arriba: {list}.", { list: r.blocks.map((b) => `${fmtNumber(b.z0)}–${fmtNumber(b.z1)} mm = ${fmtNumber(b.value, { maximumFractionDigits: 4 })}`).join("; ") }));
    if (r?.kind === "pieces") lines.push(t("Piezas (marca → valor): {list}.", { list: r.pieces.map((x) => `${x.mark} → ${fmtNumber(x.value, { maximumFractionDigits: 3 })}`).join("; ") }));
    if (r?.kind === "height") lines.push(t("El valor va de {a} (abajo) a {b} (a {h} mm de alto), de a poco.", { a: fmtNumber(r.start), b: fmtNumber(r.end), h: fmtNumber(r.height_mm) }));
    if (r?.kind === "numbers") lines.push(t("El patrón trae estos números impresos (valor de presión al extruir): {list}.", { list: r.values.map((v) => fmtNumber(v, { maximumFractionDigits: 4 })).join(", ") }));
    lines.push(t("Te adjunto una foto de cómo salió. Dime cuál es el mejor valor y por qué; si te parece bien, guárdalo con calibration_save para {printer}.", { printer: p.name }));
    // Si la impresora tiene cámara, va una foto
    const images: ChatPicture[] = [];
    try {
      const cams = await invoke<{ snapshot_url: string }[]>("printer_cameras", { conn: conn(p) });
      if (cams[0]) {
        const buf = await invoke<ArrayBuffer>("printer_snapshot", { conn: conn(p), url: cams[0].snapshot_url });
        const bytes = new Uint8Array(buf);
        let bin = "";
        for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
        images.push({ mime: "image/jpeg", data: btoa(bin) });
      }
    } catch {
      // Sin cámara: el usuario adjunta su foto
    }
    props.onAskAi(lines.join("\n"), images);
  };

  // ═══════════════════════════════════════════════════════════════════════
  // VISTA
  // ═══════════════════════════════════════════════════════════════════════

  const StepRow = (p: { s: TuneStep }) => {
    const done = () => stepDone(p.s, values());
    const stale = () => stepStale(p.s, values());
    const isNext = () => next()?.test === p.s.test;
    return (
      <button
        type="button"
        onClick={() => void openStep(p.s)}
        class={clsx(
          "w-full flex items-start gap-2 rounded-md border px-2.5 py-2 text-left transition-colors",
          isNext() ? "border-orange bg-orange/10" : "border-border hover:border-orange/50",
        )}
      >
        <span
          class={clsx(
            "mt-0.5 w-4 h-4 shrink-0 rounded-full flex items-center justify-center text-[9px]",
            done() && !stale() ? "bg-green/80 text-bg" : stale() ? "bg-warning/80 text-bg" : "border border-border text-text-dim",
          )}
        >
          <Show when={done()} fallback={TUNE_STEPS.indexOf(p.s) + 1}>
            <Icons.Check size={10} />
          </Show>
        </span>
        <span class="min-w-0 flex-1">
          <span class="flex items-center gap-2">
            <span class="text-xs font-semibold text-text">{t(p.s.title)}</span>
            <Show when={isNext()}>
              <span class="text-[9px] uppercase tracking-wider text-orange">{t("Sigue")}</span>
            </Show>
          </span>
          <span class="block text-[10px] text-text-dim leading-snug">{t(p.s.fixes)}</span>
          <Show when={done()}>
            <span class={clsx("block text-[10px] leading-snug", stale() ? "text-warning" : "text-text-muted")}>
              {p.s.keys
                .filter((k) => values()[k])
                .map((k) => `${t(KEY_FORMAT[k]?.label ?? k)} ${fmtCal(k, values()[k].value)}`)
                .join(" · ")}{" "}
              · {fmtCalDate(stepDate(p.s, values()) ?? "")}
              {stale() ? ` · ${t("conviene repetirlo")}` : ""}
            </span>
          </Show>
        </span>
        <Icons.CaretRight size={12} class="mt-1 text-text-dim shrink-0" />
      </button>
    );
  };

  /** Torre de bloques: se hace clic en el mejor */
  const BlocksPicker = (p: { blocks: { value: number; z0: number; z1: number }[]; unit: string }) => {
    const top = () => p.blocks[p.blocks.length - 1]?.z1 ?? 1;
    const many = () => p.blocks.length > 16;
    return (
      <Show
        when={!many()}
        fallback={
          <div class="space-y-1.5">
            <NumberInput label={t("Altura desde la cama")} value={height()} onChange={(v) => setHeight(Math.max(0, Math.min(top(), v)))} min={0} max={top()} step={0.5} suffix="mm" />
            <input type="range" class="w-full accent-orange" min={0} max={top()} step={0.1} value={height() ?? 0} onInput={(e) => setHeight(Number(e.currentTarget.value))} />
          </div>
        }
      >
        <div class="flex flex-col-reverse gap-0.5 w-48">
          <For each={p.blocks}>
            {(b) => (
              <button
                type="button"
                onClick={() => setPickValue(b.value)}
                class={clsx(
                  "flex items-center justify-between px-2 py-1 rounded border text-[11px] font-mono",
                  pickValue() === b.value ? "border-orange bg-orange/20 text-text" : "border-border bg-surface/30 text-text-muted hover:border-orange/50",
                )}
              >
                <span>{fmtNumber(b.value, { maximumFractionDigits: 4 })} {p.unit}</span>
                <span class="text-[9px] text-text-dim">{fmtNumber(b.z0)}–{fmtNumber(b.z1)} mm</span>
              </button>
            )}
          </For>
        </div>
      </Show>
    );
  };

  /** Piezas en la cama, dibujadas donde quedaron: se hace clic en la mejor */
  const PiecesPicker = (p: { pieces: { value: number; mark: string; x: number; y: number }[] }) => {
    const xs = () => p.pieces.map((x) => x.x);
    const ys = () => p.pieces.map((x) => x.y);
    const box = () => ({ x0: Math.min(...xs()) - 15, x1: Math.max(...xs()) + 15, y0: Math.min(...ys()) - 15, y1: Math.max(...ys()) + 15 });
    return (
      <svg viewBox={`${box().x0} ${-box().y1} ${box().x1 - box().x0} ${box().y1 - box().y0}`} class="w-full max-w-md h-56 rounded border border-border bg-surface/20">
        <For each={p.pieces}>
          {(piece) => (
            <g class="cursor-pointer" onClick={() => setPickValue(piece.value)}>
              <rect
                x={piece.x - 11}
                y={-piece.y - 11}
                width={22}
                height={22}
                rx={2}
                class={pickValue() === piece.value ? "fill-orange/40 stroke-orange" : "fill-surface/50 stroke-border hover:stroke-orange"}
                stroke-width={0.8}
              />
              <text x={piece.x} y={-piece.y + 3} text-anchor="middle" class="fill-text" style={{ "font-size": "8px" }}>
                {piece.mark}
              </text>
            </g>
          )}
        </For>
      </svg>
    );
  };

  const unit = () => sliced()?.unit ?? defaults()?.unit ?? "";

  return (
    <div class="fixed inset-0 z-50 flex items-center justify-center bg-bg-darker/70 backdrop-blur-sm p-4" onPointerDown={(e) => e.target === e.currentTarget && props.onClose()}>
      <div role="dialog" aria-label={t("Poner a punto")} class="w-full max-w-2xl max-h-full flex flex-col rounded-lg border border-border bg-bg shadow-xl">
        <div class="flex items-center justify-between px-4 h-11 border-b border-border shrink-0">
          <h2 class="flex items-center gap-2 text-sm font-semibold text-text min-w-0">
            <Icons.Ruler size={16} class="text-accent shrink-0" />
            <span class="truncate">
              {t("Poner a punto")}
              <Show when={step()}> · {t(step()!.title)}</Show>
            </span>
          </h2>
          <button class="w-7 h-7 flex items-center justify-center rounded text-text-muted hover:text-text hover:bg-surface/40" aria-label={t("Cerrar")} onClick={props.onClose}>
            <Icons.X size={14} />
          </button>
        </div>

        <div class="p-4 space-y-3 overflow-y-auto min-h-0 text-xs">
          <Show when={printers().length > 0} fallback={<p class="text-text-muted leading-relaxed">{t("Primero agrega tu impresora en Imprimir → Mis impresoras: la calibración se guarda para cada impresora.")}</p>}>
            {/* ── Impresora y filamento ── */}
            <Show when={!step()}>
              <div class="grid grid-cols-2 gap-1.5">
                <For each={printers()}>
                  {(n) => (
                    <button
                      type="button"
                      onClick={() => setPrinterId(n.id)}
                      class={clsx("flex items-center gap-2 rounded border p-1.5 text-left", printer()?.id === n.id ? "border-orange bg-orange/10" : "border-border hover:border-orange/50")}
                    >
                      <PrinterPicture model={n.model} size={40} />
                      <span class="min-w-0">
                        <span class="block text-xs font-semibold text-text truncate">{n.name}</span>
                        <span class="block text-[10px] text-text-dim truncate">{n.model}</span>
                      </span>
                    </button>
                  )}
                </For>
              </div>
              <Select
                label={t("Filamento")}
                options={(machine()?.filaments ?? []).map((f) => ({ value: f, label: shortName(f) }))}
                value={filament()}
                onChange={setFilamentName}
              />
              <Show when={nozzleOptions().length > 1}>
                <Select
                  label={t("Boquilla")}
                  options={nozzleOptions().map((n) => ({ value: String(n), label: fmtNozzle(n) }))}
                  value={String(machine()?.nozzle ?? 0.4)}
                  onChange={(v) => setNozzleChoice(Number(v))}
                />
              </Show>
              <p class="text-[10px] text-text-dim leading-relaxed">
                {t("Sigue los pasos en orden: cada uno imprime una pieza de prueba chica y te pregunta cuál salió mejor. Lo que elijas se guarda para {printer} con este filamento y la boquilla de {nozzle}, y el laminador lo usa solo.", { printer: printer()?.name ?? "", nozzle: fmtNozzle(machine()?.nozzle ?? 0.4) })}
              </p>
              <p class="text-[10px] text-text-dim leading-relaxed">
                {t("Cada boquilla se calibra aparte: lo que salió con una de 0,4 mm no sirve con una de 0,8 mm. Las vibraciones (input shaping), las marcas finas (VFA), las esquinas y la escuadra de ejes son de la impresora y valen con cualquier boquilla.")}
              </p>
              <Show when={(view()?.nozzles ?? []).some((n) => Math.abs(n - (machine()?.nozzle ?? 0.4)) > 0.005)}>
                <p class="text-[10px] text-text-dim leading-relaxed">
                  {t("Ya calibrada con otras boquillas: {list}.", { list: (view()?.nozzles ?? []).filter((n) => Math.abs(n - (machine()?.nozzle ?? 0.4)) > 0.005).map(fmtNozzle).join(", ") })}
                </p>
              </Show>
              <div class="space-y-1.5">
                <For each={basic()}>{(s) => <StepRow s={s} />}</For>
              </div>
              <Show when={advanced().length > 0}>
                <button class="flex items-center gap-1 text-[11px] text-text-muted hover:text-text" onClick={() => setShowAdvanced(!showAdvanced())}>
                  <Show when={showAdvanced()} fallback={<Icons.CaretRight size={12} />}>
                    <Icons.CaretDown size={12} />
                  </Show>
                  {t("Avanzado")}
                </button>
                <Show when={showAdvanced()}>
                  <div class="space-y-1.5">
                    <For each={advanced()}>{(s) => <StepRow s={s} />}</For>
                  </div>
                </Show>
              </Show>
            </Show>

            {/* ── Un paso ── */}
            <Show when={step()}>
              {(s) => (
                <div class="space-y-3">
                  <p class="text-text leading-relaxed">{t(s().fixes)}</p>
                  <p class="text-[10px] text-text-dim">
                    {KEY_BY_PRINTER.has(s().test)
                      ? t("Este valor es de la impresora: vale con cualquier boquilla.")
                      : t("Calibrando para la boquilla de {nozzle}: este valor no se usa con otra boquilla.", { nozzle: fmtNozzle(machine()?.nozzle ?? 0.4) })}
                  </p>

                  {/* 1. Prueba */}
                  <div class="space-y-2 p-3 rounded-md bg-surface/30 border border-border">
                    <p class="text-[11px] font-medium text-text">{t("1. Imprime la prueba")}</p>
                    <Show when={s().test === "first_layer"}>
                      <p class="text-[10px] text-text-dim leading-relaxed">{t("Limpia la cama (alcohol isopropílico, sin tocarla con los dedos). Si la impresora mide la cama sola, hazlo antes de imprimir.")}</p>
                      <Show when={canAdjustZ()}>
                        <Button size="sm" variant="ghost" onClick={() => void autoLevel()} icon={<Icons.GridFour size={14} />}>
                          {t("Medir la cama ahora")}
                        </Button>
                      </Show>
                    </Show>
                    <Show when={s().test === "shaper_frequency" && canAdjustZ()}>
                      <p class="text-[10px] text-text-dim leading-relaxed">{t("Si la impresora tiene acelerómetro, puede medirlo sola, sin imprimir nada.")}</p>
                      <Button size="sm" variant="ghost" onClick={() => void autoShaper()} icon={<Icons.Lightning size={14} />}>
                        {t("Medir vibraciones (automático)")}
                      </Button>
                    </Show>
                    <Show when={s().pattern}>
                      <div class="space-y-1">
                        <div class="flex gap-1.5">
                          <Button size="sm" variant={paMethod() === "pattern" ? "primary" : "ghost"} onClick={() => void chooseMethod("pattern")}>
                            {t("Patrón (recomendado)")}
                          </Button>
                          <Button size="sm" variant={paMethod() === "tower" ? "primary" : "ghost"} onClick={() => void chooseMethod("tower")}>
                            {t("Torre")}
                          </Button>
                        </div>
                        <p class="text-[10px] text-text-dim leading-relaxed">
                          {paMethod() === "pattern"
                            ? t("El patrón imprime líneas con esquinas y un número en cada grupo: se elige el número que se ve mejor. Es más rápido y más fácil de leer que la torre.")
                            : t("La torre sube de a poco el valor: se elige la altura donde las esquinas quedan mejor.")}
                        </p>
                      </div>
                    </Show>
                    <Show when={s().test === "skew"}>
                      <p class="text-[10px] text-text-dim leading-relaxed">
                        {t("Imprime la placa cuadrada con un poste redondo en cada esquina. Las esquinas se llaman como en Klipper: D es la de adelante a la izquierda (1 punto), A la de adelante a la derecha (2 puntos), C la de atrás a la izquierda (3 puntos) y B la de atrás a la derecha (4 puntos).")}
                      </p>
                      <Show when={!canApplySkew()}>
                        <p class="text-[10px] text-warning leading-relaxed">
                          {t("Esta impresora (K1 de fábrica o AD5X) no deja cambiar su configuración, así que la corrección no se puede aplicar al imprimir. Puedes medir y anotar el valor, pero lo que corrige la escuadra es la mecánica (correas y escuadra del marco).")}
                        </p>
                      </Show>
                    </Show>
                    <Show when={s().range && range()}>
                      {(r) => (
                        <div class="grid grid-cols-3 gap-1.5">
                          <NumberInput label={t("Desde")} value={r().start} onChange={(v) => setRange({ ...r(), start: v })} step={r().step || 1} suffix={unit()} />
                          <NumberInput label={t("Hasta")} value={r().end} onChange={(v) => setRange({ ...r(), end: v })} step={r().step || 1} suffix={unit()} />
                          <Show when={s().test !== "temperature"}>
                            <NumberInput label={t("Paso")} value={r().step} onChange={(v) => setRange({ ...r(), step: Math.max(1e-4, v) })} step={r().step / 2 || 0.1} suffix={unit()} />
                          </Show>
                        </div>
                      )}
                    </Show>
                    <Show when={defaults()?.filament_type}>
                      <p class="text-[10px] text-text-dim">{t("Rango propuesto para {kind}.", { kind: defaults()!.filament_type })}</p>
                    </Show>
                    <div class="flex flex-wrap gap-1.5 items-center">
                      <Button size="sm" variant={sliced() ? "ghost" : "primary"} onClick={() => void slice()} loading={busy()} disabled={busy() || !settings()} icon={<Icons.Stack size={14} />}>
                        {sliced() ? t("Laminar de nuevo") : t("Laminar la prueba")}
                      </Button>
                      <Show when={busy()}>
                        <Button size="sm" variant="ghost" onClick={() => void invoke("slicer_cancel")}>
                          {t("Cancelar")}
                        </Button>
                      </Show>
                    </div>
                    <Show when={progress()}>{(pr) => <p class="text-[10px] text-text-dim">{pr().percent}% · {tBackend(pr().message)}</p>}</Show>
                    <Show when={sliced()}>
                      {(r) => (
                        <div class="space-y-2">
                          <p class="text-text">
                            {t("Lista: {min} min · {g} g · {layers} capas", {
                              min: fmtNumber(Math.round(r().result.time_s / 60)),
                              g: fmtNumber(r().result.filament_g, { maximumFractionDigits: 1 }),
                              layers: fmtNumber(r().result.layers),
                            })}
                          </p>
                          <For each={r().result.warnings}>{(w) => <p class="text-[10px] text-warning">{tBackend(w)}</p>}</For>
                          <SendToPrinter slicedModel={printer()?.model} onSent={() => setMessage(t("Enviada. Cuando termine (y se enfríe), sigue con el punto 2."))} />
                          <Button size="sm" variant="ghost" onClick={() => void saveGcode()} icon={<Icons.FloppyDisk size={14} />}>
                            {t("Guardar gcode (tarjeta o USB)")}
                          </Button>
                        </div>
                      )}
                    </Show>
                  </div>

                  {/* 2. Elegir */}
                  <div class="space-y-2 p-3 rounded-md bg-surface/30 border border-border">
                    <p class="text-[11px] font-medium text-text">{t("2. ¿Cómo salió?")}</p>
                    <p class="text-[10px] text-text-muted leading-relaxed">{t(s().pattern && paMethod() === "pattern" ? s().pattern!.look : s().look)}</p>
                    <Switch>
                      <Match when={s().test === "first_layer"}>
                        <Show
                          when={canAdjustZ()}
                          fallback={
                            <NumberInput label={t("Z offset que quedó en la impresora")} value={zTotal()} onChange={(v) => setZTotal(v)} min={-2} max={2} step={0.01} suffix="mm" />
                          }
                        >
                          <p class="text-[10px] text-text-dim">{t("Mientras imprime los parches, acerca o aleja la boquilla:")}</p>
                          <div class="flex flex-wrap gap-1.5">
                            <Button size="sm" variant="ghost" onClick={() => void adjustZ(-0.05)}>{t("Más cerca −0,05")}</Button>
                            <Button size="sm" variant="ghost" onClick={() => void adjustZ(-0.01)}>{t("−0,01")}</Button>
                            <Button size="sm" variant="ghost" onClick={() => void adjustZ(0.01)}>{t("+0,01")}</Button>
                            <Button size="sm" variant="ghost" onClick={() => void adjustZ(0.05)}>{t("Más lejos +0,05")}</Button>
                          </div>
                          <p class="text-text font-mono">{t("Ajuste: {z} mm", { z: fmtNumber(zTotal(), { maximumFractionDigits: 3, signDisplay: "always" }) })}</p>
                        </Show>
                      </Match>
                      <Match when={s().test === "clearance"}>
                        <Select
                          label={t("Entra justa en")}
                          options={[{ value: "", label: "—" }, ...CLEARANCES.map((c, i) => ({ value: String(i), label: t("Agujero {n}: {c} mm de holgura", { n: i + 1, c: fmtNumber(c, { maximumFractionDigits: 3 }) }) }))]}
                          value={clearancePick() === undefined ? "" : String(clearancePick())}
                          onChange={(v) => setClearancePick(v === "" ? undefined : Number(v))}
                        />
                      </Match>
                      <Match when={s().test === "brick_fit"}>
                        <div class="space-y-2">
                          <NumberInput label={t("Diámetro de un botón (calibre)")} value={brickStud() ?? undefined} onChange={(v) => setBrickStud(v)} min={4} max={5.6} step={0.01} suffix="mm" />
                          <p class="text-text-muted">{t("Debería medir 4,80 mm. Si sale más de 0,04 mm distinto, guarda y repite la tira: la próxima sale corregida.")}</p>
                          <Select
                            label={t("Hueco cuadrado: entra justa en")}
                            options={[{ value: "", label: "—" }, ...BRICK_CLEARANCES.map((c, i) => ({ value: String(i), label: t("Posición {n}: {c} mm", { n: i + 1, c: fmtNumber(c, { maximumFractionDigits: 3, signDisplay: "exceptZero" }) }) }))]}
                            value={brickPick() === undefined ? "" : String(brickPick())}
                            onChange={(v) => setBrickPick(v === "" ? undefined : Number(v))}
                          />
                          <Select
                            label={t("Hueco redondo: entra justa en")}
                            options={[{ value: "", label: "—" }, ...BRICK_CLEARANCES.map((c, i) => ({ value: String(i), label: t("Posición {n}: {c} mm", { n: i + 1, c: fmtNumber(c, { maximumFractionDigits: 3, signDisplay: "exceptZero" }) }) }))]}
                            value={brickRound() === undefined ? "" : String(brickRound())}
                            onChange={(v) => setBrickRound(v === "" ? undefined : Number(v))}
                          />
                          <p class="text-text-muted">{t("Si ninguna posición calza, anota la más cercana: en el panel Ladrillos puedes afinar el valor a mano e imprimir tres ladrillos de confirmación.")}</p>
                        </div>
                      </Match>
                      <Match when={s().test === "block"}>
                        <div class="grid grid-cols-3 gap-1.5">
                          <For each={["X", "Y", "Z"]}>
                            {(axis, i) => (
                              <NumberInput
                                label={axis}
                                value={blockSize()[i()] ?? undefined}
                                onChange={(v) => setBlockSize((b) => b.map((x, k) => (k === i() ? v : x)) as [number | null, number | null, number | null])}
                                min={1}
                                max={200}
                                step={0.01}
                                suffix="mm"
                              />
                            )}
                          </For>
                        </div>
                        <div class="grid grid-cols-4 gap-1.5">
                          <For each={BLOCK.holes}>
                            {(nominal, i) => (
                              <NumberInput label={`Ø${nominal}`} value={blockHoles()[i()] ?? undefined} onChange={(v) => setBlockHoles((h) => h.map((x, k) => (k === i() ? v : x)))} min={0.5} max={30} step={0.01} suffix="mm" />
                            )}
                          </For>
                        </div>
                        <p class="text-[10px] text-text-dim">{t("Medidas externas (modelo: {x} × {y} × {z} mm)", { x: 5 + 4 + 5 + 6 + 5 + 8 + 5 + 10 + 5, y: BLOCK.depth, z: BLOCK.height })}</p>
                      </Match>
                      <Match when={s().test === "skew"}>
                        <div class="grid grid-cols-3 gap-1.5">
                          <For each={["AC", "BD", "AD"]}>
                            {(name, i) => (
                              <NumberInput
                                label={name}
                                value={skewMeasures()[i()] ?? undefined}
                                onChange={(v) => setSkewMeasures((m) => m.map((x, k) => (k === i() ? v : x)) as [number | null, number | null, number | null])}
                                min={10}
                                max={400}
                                step={0.01}
                                suffix="mm"
                              />
                            )}
                          </For>
                        </div>
                        <p class="text-[10px] text-text-dim leading-relaxed">
                          {t("AC y BD son las diagonales (de borde exterior a borde exterior de los postes); AD es el lado de adelante. Los postes miden {pin} mm: se descuentan solos.", { pin: fmtNumber((reading() as Extract<Reading, { kind: "skew" }> | undefined)?.pin_mm ?? 6) })}
                        </p>
                        <Show when={skewMeasures().every((m) => m !== null) && skewFromMeasures() === undefined}>
                          <p class="text-[10px] text-warning">{t("Esas medidas no forman un cuadrado: revisa AC, BD y AD.")}</p>
                        </Show>
                      </Match>
                      <Match when={reading()?.kind === "numbers" && reading()}>
                        {(r) => (
                          <div class="space-y-1">
                            <p class="text-[10px] text-text-dim">{t("¿Qué número se ve mejor?")}</p>
                            <div class="grid grid-cols-6 gap-1">
                              <For each={(r() as Extract<Reading, { kind: "numbers" }>).values}>
                                {(v) => (
                                  <button
                                    type="button"
                                    onClick={() => setPickValue(v)}
                                    class={clsx(
                                      "px-1 py-1 rounded border text-[10px] font-mono",
                                      pickValue() === v ? "border-orange bg-orange/20 text-text" : "border-border bg-surface/30 text-text-muted hover:border-orange/50",
                                    )}
                                  >
                                    {fmtNumber(v, { maximumFractionDigits: 4 })}
                                  </button>
                                )}
                              </For>
                            </div>
                          </div>
                        )}
                      </Match>
                      <Match when={reading()?.kind === "blocks" && reading()}>
                        {(r) => <BlocksPicker blocks={(r() as Extract<Reading, { kind: "blocks" }>).blocks} unit={unit()} />}
                      </Match>
                      <Match when={reading()?.kind === "pieces" && reading()}>
                        {(r) => <PiecesPicker pieces={(r() as Extract<Reading, { kind: "pieces" }>).pieces} />}
                      </Match>
                      <Match when={reading()?.kind === "height" && reading()}>
                        {(r) => {
                          const h = () => (r() as Extract<Reading, { kind: "height" }>).height_mm;
                          return (
                            <div class="space-y-1.5">
                              <NumberInput label={t("Altura medida desde la cama")} value={height()} onChange={(v) => setHeight(Math.max(0, Math.min(h(), v)))} min={0} max={h()} step={0.5} suffix="mm" />
                              <input type="range" class="w-full accent-orange" min={0} max={h()} step={0.1} value={height() ?? 0} onInput={(e) => setHeight(Number(e.currentTarget.value))} />
                            </div>
                          );
                        }}
                      </Match>
                    </Switch>
                    <Show when={toSave()}>
                      {(entries) => (
                        <p class="text-text">
                          {t("Se guarda")}:{" "}
                          <span class="font-mono">
                            {Object.entries(entries())
                              .map(([k, v]) => `${t(KEY_FORMAT[k]?.label ?? k)} ${fmtCal(k, v)}`)
                              .join(" · ")}
                          </span>
                        </p>
                      )}
                    </Show>
                    <Show when={props.onAskAi}>
                      <button class="text-[11px] text-accent hover:underline" onClick={() => void askAi()}>
                        {t("¿No sabes cuál elegir? Pregúntale a la IA (con una foto)")}
                      </button>
                    </Show>
                  </div>

                  <Show when={message()}>
                    <p class="text-text-muted leading-relaxed">{message()}</p>
                  </Show>
                  <Show when={error()}>
                    <p class="text-warning leading-relaxed">{error()}</p>
                  </Show>
                </div>
              )}
            </Show>
          </Show>
        </div>

        <div class="flex items-center justify-between gap-2 px-4 py-3 border-t border-border shrink-0">
          <Button size="sm" variant="ghost" onClick={() => (step() ? closeStep() : props.onClose())}>
            {step() ? t("Volver a los pasos") : t("Cerrar")}
          </Button>
          <Show when={step()} fallback={<Show when={next()}>{(n) => <Button size="sm" variant="primary" onClick={() => void openStep(n())}>{t("Seguir: {step}", { step: t(n().title) })}</Button>}</Show>}>
            <Button size="sm" variant="primary" disabled={step()!.test !== "block" && !toSave()} onClick={() => void saveResult()} icon={<Icons.Check size={14} />}>
              {t("Guardar resultado")}
            </Button>
          </Show>
        </div>
      </div>
    </div>
  );
};
