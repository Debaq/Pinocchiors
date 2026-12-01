import { Component, For, Show } from "solid-js";
import { clsx } from "clsx";
import { Button, IconButton, NumberInput } from "../ui";
import * as Icons from "../icons";
import { fmtNumber, t } from "../../lib/i18n";
import { bandIssueText, maxMechanismMm, MECHANISMS, MIN_WALL_MM, type BandItem, type BandMechanism, type BendLimit, type MechanismKind } from "../../lib/articulated";

/** Fabricar → Articular: franjas donde van las articulaciones y su mecanismo (PLAN_ARTICULADOS A1–A2) */
export interface ArticulatePanelProps {
  bands: BandItem[];
  selected: number | null;
  /** Esperando el clic en el modelo para una franja nueva */
  picking: boolean;
  busy?: boolean;
  /** Qué hace la manija de la franja elegida */
  mode: "translate" | "rotate";
  onAdd: () => void;
  onCancelPick: () => void;
  onSelect: (index: number) => void;
  onRemove: (index: number) => void;
  onWidth: (index: number, mm: number) => void;
  onStraighten: (index: number) => void;
  onMode: (mode: "translate" | "rotate") => void;
  onMechanism: (index: number, mech: BandMechanism) => void;
  /** Mide cuánto dobla la articulación elegida */
  onMeasure: (index: number) => void;
  /** Arma las piezas con todas las articulaciones */
  onApply: () => void;
  /** Imprimir ya armada, en una sola pieza */
  inPlace: boolean;
  onInPlace: (on: boolean) => void;
  /** Propone franjas en las articulaciones del esqueleto (si hay esqueleto) */
  onPropose?: () => void;
  /** Guarda la hoja de armado (después de aplicar) */
  onAssemblySheet?: () => void;
  /** Probar el movimiento de las piezas armadas */
  test: {
    /** Ya se aplicaron las articulaciones */
    available: boolean;
    on: boolean;
    /** Tipo de cada articulación armada */
    joints: MechanismKind[];
    joint: number | null;
    /** Qué choca en la pose (o null) */
    hits: string | null;
    onStart: () => void;
    onStop: () => void;
    onJoint: (index: number) => void;
    onReset: () => void;
    /** Poses del esqueleto (si las articulaciones salieron de él) */
    poses: { id: string; name: string }[];
    onPose: (id: string) => void;
  };
}

const mm = (v: number) => fmtNumber(v, { maximumFractionDigits: 1 });
const deg = (v: number) => fmtNumber(v, { maximumFractionDigits: 0 });

/** Lo medido en palabras: la bisagra hacia cada lado; la rótula, de cuánto a cuánto según el lado */
function bendText(kind: BandMechanism["kind"], limits: BendLimit[]): string {
  if (limits.length === 0) return t("No dobla.");
  if (kind === "hinge") {
    const [a, b] = limits.map((l) => l.max_deg);
    return t("Dobla {a}° hacia un lado y {b}° hacia el otro.", { a: deg(a), b: deg(b ?? 0) });
  }
  const values = limits.map((l) => l.max_deg);
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  return Math.round(lo) === Math.round(hi) ? t("Dobla {a}° hacia cualquier lado.", { a: deg(lo) }) : t("Dobla entre {a}° y {b}° según el lado.", { a: deg(lo), b: deg(hi) });
}

export const ArticulatePanel: Component<ArticulatePanelProps> = (props) => {
  const current = () => (props.selected !== null ? props.bands[props.selected] : undefined);
  const setMech = (patch: Partial<BandMechanism>) => {
    const item = current();
    if (item && props.selected !== null) props.onMechanism(props.selected, { ...item.mech, ...patch });
  };
  const kindLabel = (item: BandItem) => t(MECHANISMS.find((m) => m.id === item.mech.kind)?.label ?? "");
  const canApply = () => props.bands.length > 0 && props.bands.every((b) => !b.view.issue) && !props.busy;

  return (
    <div class="space-y-4">
      <div class="space-y-2">
        <p class="text-[11px] text-text-dim">
          {t("Marca dónde va cada articulación. Lo que queda dentro de la franja se saca y ahí va el mecanismo; el ancho decide cuánto puede doblar.")}
        </p>
        <Show
          when={!props.picking}
          fallback={
            <div class="flex items-center gap-2">
              <p class="flex-1 text-[11px] text-orange">{t("Haz clic en el modelo, en la parte donde va la articulación.")}</p>
              <Button size="sm" variant="ghost" onClick={props.onCancelPick}>
                {t("Cancelar")}
              </Button>
            </div>
          }
        >
          <Button size="sm" fullWidth icon={<Icons.Plus size={14} />} onClick={props.onAdd} disabled={props.busy} loading={props.busy}>
            {t("Agregar articulación")}
          </Button>
          <Show when={props.onPropose}>
            {(propose) => (
              <>
                <Button size="sm" variant="default" fullWidth icon={<Icons.Bone size={14} />} onClick={() => propose()()} disabled={props.busy}>
                  {t("Proponer desde el esqueleto")}
                </Button>
                <p class="text-[10px] text-text-dim">{t("Pone una franja en cada articulación del esqueleto: rótula en hombros y caderas, bisagra en codos y rodillas, eslabones en la cola. Las partes muy finas, como los dedos, quedan afuera. Después corrige lo que quieras.")}</p>
              </>
            )}
          </Show>
        </Show>
      </div>

      <Show when={props.bands.length > 0}>
        <div class="space-y-1">
          <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{t("Articulaciones")}</h4>
          <For each={props.bands}>
            {(item, i) => (
              <div
                class={clsx(
                  "flex items-center gap-2 rounded border px-2 py-1.5 cursor-pointer transition-colors",
                  props.selected === i() ? "border-orange bg-orange/10" : "border-border hover:border-orange/60",
                )}
                onClick={() => props.onSelect(i())}
              >
                <span class={clsx("h-2 w-2 shrink-0 rounded-full", item.view.issue ? "bg-red" : "bg-green")} />
                <div class="flex-1 min-w-0">
                  <p class="text-xs text-text truncate">
                    {t("Articulación {n}", { n: i() + 1 })} · {kindLabel(item)}
                  </p>
                  <p class={clsx("text-[10px] truncate", item.view.issue ? "text-red" : "text-text-dim")}>
                    {item.view.issue
                      ? bandIssueText(item.view.issue.kind)
                      : t("Ancho {w} mm · grosor adentro {d} mm", { w: mm(item.view.band.width_mm), d: mm(item.view.inner_diameter_mm) })}
                  </p>
                </div>
                <IconButton
                  size="sm"
                  variant="ghost"
                  aria-label={t("Quitar la articulación")}
                  title={t("Quitar la articulación")}
                  onClick={(e: MouseEvent) => {
                    e.stopPropagation();
                    props.onRemove(i());
                  }}
                >
                  <Icons.X size={12} />
                </IconButton>
              </div>
            )}
          </For>
        </div>
      </Show>

      <Show when={current()}>
        {(item) => (
          <div class="space-y-3 pt-2 border-t border-border/50">
            <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{t("Articulación {n}", { n: (props.selected ?? 0) + 1 })}</h4>

            {/* Franja */}
            <div class="space-y-2">
              <NumberInput
                label={t("Ancho")}
                suffix="mm"
                value={Number(item().view.band.width_mm.toFixed(2))}
                min={0.2}
                step={0.5}
                disabled={props.busy}
                onChange={(v) => props.onWidth(props.selected ?? 0, Math.max(0.2, v))}
              />
              <div class="flex gap-1">
                <Button size="sm" variant={props.mode === "translate" ? "primary" : "default"} icon={<Icons.ArrowsOut size={14} />} onClick={() => props.onMode("translate")}>
                  {t("Mover")}
                </Button>
                <Button size="sm" variant={props.mode === "rotate" ? "primary" : "default"} icon={<Icons.ArrowClockwise size={14} />} onClick={() => props.onMode("rotate")}>
                  {t("Girar")}
                </Button>
                <Button size="sm" variant="default" disabled={props.busy} onClick={() => props.onStraighten(props.selected ?? 0)} title={t("Pone la franja derecha, atravesando la parte")}>
                  {t("Enderezar")}
                </Button>
              </div>
              <p class="text-[10px] text-text-dim">{t("Arrastra la manija en el visor para mover o girar la franja.")}</p>
              <Show when={!item().view.issue} fallback={<p class="text-[11px] text-red">{bandIssueText(item().view.issue!.kind)}</p>}>
                <div class="space-y-0.5 text-[11px]">
                  <p class="text-text">{t("Grosor adentro: {d} mm", { d: mm(item().view.inner_diameter_mm) })}</p>
                  <Show
                    when={maxMechanismMm(item().view) > 0}
                    fallback={<p class="text-red">{t("Muy delgado: no cabe un mecanismo con pared de {w} mm.", { w: mm(MIN_WALL_MM) })}</p>}
                  >
                    <p class="text-text-dim">{t("Cabe un mecanismo de hasta {d} mm (con pared de {w} mm).", { d: mm(maxMechanismMm(item().view)), w: mm(MIN_WALL_MM) })}</p>
                  </Show>
                </div>
              </Show>
            </div>

            {/* Mecanismo */}
            <div class="space-y-2">
              <h5 class="text-[11px] font-semibold text-text-muted">{t("Mecanismo")}</h5>
              <div class="grid grid-cols-4 gap-1">
                <For each={MECHANISMS}>
                  {(m) => (
                    <button
                      type="button"
                      class={clsx(
                        "rounded border px-1 py-1.5 text-[11px] transition-colors",
                        item().mech.kind === m.id ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text",
                      )}
                      title={t(m.hint)}
                      onClick={() => setMech({ kind: m.id })}
                    >
                      {t(m.label)}
                    </button>
                  )}
                </For>
              </div>
              <p class="text-[10px] text-text-dim">{t(MECHANISMS.find((m) => m.id === item().mech.kind)?.hint ?? "")}</p>
              <NumberInput
                label={t("Medida")}
                suffix="mm"
                value={item().mech.size_mm}
                min={0}
                step={0.5}
                onChange={(v) => setMech({ size_mm: Math.max(0, v) })}
              />
              <p class="text-[10px] text-text-dim">{t("0 = la más grande que cabe. En la rótula es el diámetro de la bola; en la bisagra, el grosor de la lengüeta; en el giro, el del eje.")}</p>
              <Show when={item().mech.kind === "hinge"}>
                <NumberInput
                  label={t("Hacia dónde dobla")}
                  suffix="°"
                  value={item().mech.hinge_turn_deg}
                  min={-180}
                  max={180}
                  step={15}
                  onChange={(v) => setMech({ hinge_turn_deg: v })}
                />
                <p class="text-[10px] text-text-dim">{t("Gira el eje de la bisagra alrededor de la franja: 0° dobla hacia adelante y atrás; 90°, hacia los lados.")}</p>
              </Show>
            </div>

            {/* Cuánto dobla */}
            <div class="space-y-2">
              <h5 class="text-[11px] font-semibold text-text-muted">{t("Cuánto dobla")}</h5>
              <Show when={item().mech.kind === "ball" || item().mech.kind === "link"}>
                <NumberInput
                  label={t("Afinar para doblar hasta")}
                  suffix="°"
                  value={item().mech.bevel_deg}
                  min={0}
                  max={90}
                  step={5}
                  onChange={(v) => setMech({ bevel_deg: Math.max(0, Math.min(90, v)) })}
                />
                <p class="text-[10px] text-text-dim">{t("Afina en cono la parte que cuelga, junto a la bola, para que no choque antes. 0 = no afinar. Lo más que dobla una rótula lo decide su cuello (unos 35°).")}</p>
              </Show>
              <Show when={item().mech.kind === "hinge"}>
                <label class="flex items-center gap-2 text-[11px] text-text cursor-pointer">
                  <input type="checkbox" checked={item().mech.hinge_one_way} onChange={(e) => setMech({ hinge_one_way: e.currentTarget.checked })} />
                  {t("Solo hacia un lado (como una rodilla)")}
                </label>
                <NumberInput
                  label={t("Tope")}
                  suffix="°"
                  value={item().mech.hinge_max_deg}
                  min={0}
                  max={150}
                  step={5}
                  onChange={(v) => setMech({ hinge_max_deg: Math.max(0, Math.min(150, v)) })}
                />
                <p class="text-[10px] text-text-dim">{t("Hasta dónde dobla (0 = libre). Los bordes junto a la bisagra se cortan en cuña y chocan justo en ese ángulo. Si dobla para el lado equivocado, suma 180° en «Hacia dónde dobla».")}</p>
              </Show>
              <Show when={item().mech.kind !== "swivel"} fallback={<p class="text-[10px] text-text-dim">{t("El giro da la vuelta entera sobre su eje; no dobla.")}</p>}>
                <Button size="sm" variant="default" fullWidth disabled={props.busy || !!item().view.issue} loading={props.busy} onClick={() => props.onMeasure(props.selected ?? 0)}>
                  {t("Medir cuánto dobla")}
                </Button>
                <Show when={item().bend}>
                  {(bend) => <p class="text-[11px] text-text">{bendText(item().mech.kind, bend())}</p>}
                </Show>
              </Show>
            </div>
          </div>
        )}
      </Show>

      <Show when={props.test.available}>
        <div class="space-y-2 pt-2 border-t border-border/50">
          <Show when={props.onAssemblySheet}>
            {(sheet) => (
              <div class="space-y-1 pb-2">
                <p class="text-[10px] text-text-dim">{t("Las piezas van numeradas: «1 Cuerpo», «2 Parte»… Las copas de las rótulas salen a la placa con la boca hacia arriba.")}</p>
                <Button size="sm" variant="default" fullWidth onClick={() => sheet()()}>
                  {t("Guardar la hoja de armado")}
                </Button>
              </div>
            )}
          </Show>
          <h4 class="text-xs font-semibold uppercase tracking-wider text-text-muted">{t("Probar el movimiento")}</h4>
          <Show
            when={props.test.on}
            fallback={
              <>
                <p class="text-[10px] text-text-dim">{t("Mueve las piezas armadas en el visor para ver cómo doblan y si chocan.")}</p>
                <Button size="sm" fullWidth disabled={props.busy} loading={props.busy} onClick={props.test.onStart}>
                  {t("Probar el movimiento")}
                </Button>
              </>
            }
          >
            <p class="text-[10px] text-text-dim">{t("Elige una articulación y gírala con la manija del visor. Lo que cuelga de ella se mueve con ella; si algo choca, se pone rojo.")}</p>
            <div class="flex flex-wrap gap-1">
              <For each={props.test.joints}>
                {(kind, i) => (
                  <button
                    type="button"
                    class={clsx(
                      "rounded border px-2 py-1 text-[11px] transition-colors",
                      props.test.joint === i() ? "border-orange bg-orange/15 text-orange" : "border-border text-text-muted hover:border-orange/60 hover:text-text",
                    )}
                    onClick={() => props.test.onJoint(i())}
                  >
                    {i() + 1} · {t(MECHANISMS.find((m) => m.id === kind)?.label ?? "")}
                  </button>
                )}
              </For>
            </div>
            <Show when={props.test.poses.length > 0}>
              <div class="space-y-1">
                <p class="text-[10px] text-text-dim">{t("Poses del esqueleto:")}</p>
                <div class="flex flex-wrap gap-1">
                  <For each={props.test.poses}>
                    {(pose) => (
                      <button type="button" class="rounded border border-border px-2 py-1 text-[11px] text-text-muted hover:border-orange/60 hover:text-text transition-colors" onClick={() => props.test.onPose(pose.id)}>
                        {pose.name}
                      </button>
                    )}
                  </For>
                </div>
              </div>
            </Show>
            <Show when={props.test.hits} fallback={<p class="text-[11px] text-green">{t("Nada choca.")}</p>}>
              {(hits) => <p class="text-[11px] text-red">{t("Choca: {list}", { list: hits() })}</p>}
            </Show>
            <div class="flex gap-1">
              <Button size="sm" variant="default" onClick={props.test.onReset}>
                {t("Volver a como se armó")}
              </Button>
              <Button size="sm" variant="ghost" onClick={props.test.onStop}>
                {t("Terminar de probar")}
              </Button>
            </div>
          </Show>
        </div>
      </Show>

      <Show when={props.bands.length > 0 && !props.test.on}>
        <div class="space-y-2 pt-2 border-t border-border/50">
          <label class="flex items-center gap-2 text-[11px] text-text cursor-pointer">
            <input type="checkbox" checked={props.inPlace} onChange={(e) => props.onInPlace(e.currentTarget.checked)} />
            {t("Imprimir ya armada (en una sola pieza)")}
          </label>
          <Show when={props.inPlace}>
            <p class="text-[10px] text-text-dim">
              {t("Sale de la impresora armada y moviéndose, sin encajar nada: de pie, con holgura de al menos 0,4 mm, el pasador impreso dentro y los techos en punta. Lamínala sin soportes. Prueba antes el movimiento con piezas sueltas: ya armada no se mueve en pantalla.")}
            </p>
          </Show>
          <Button size="sm" variant="primary" fullWidth icon={<Icons.Bone size={14} />} disabled={!canApply()} loading={props.busy} onClick={props.onApply}>
            {t("Aplicar articulaciones")}
          </Button>
          <Show when={!props.inPlace}>
            <p class="text-[10px] text-text-dim">
              {t("Arma las piezas: el cuerpo, cada parte que cuelga y los pasadores. Quedan en Piezas para verlas, ponerlas en placas y exportarlas.")}
            </p>
          </Show>
        </div>
      </Show>
    </div>
  );
};
