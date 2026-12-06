/**
 * Quién es la impresora y el filamento activos: del laminador sale el perfil, de las impresoras de red
 * la física con la que se trabaja. Lo comparten el laminador y otros paneles (los ladrillos guardan
 * su «Encaje» por impresora + material).
 */
import { netPrinters, selectedNetPrinter, type NetPrinter } from "./settings";
import { calTarget, type CalTarget } from "./calibration";
import type { SlicerInfo, SlicerPrinter } from "../components/panels/SlicerSection";

/** La impresora del laminador que corresponde a la de Fabricar (por nombre) */
export function matchPrinter(printers: SlicerPrinter[], name: string | undefined): SlicerPrinter | undefined {
  if (!name) return undefined;
  const n = name.toLowerCase().replace(/\s+/g, "");
  const key = (p: SlicerPrinter) => p.model.toLowerCase().replace(/\s+/g, "");
  return printers.find((p) => key(p) === n) ?? printers.find((p) => n.includes(key(p)) || key(p).includes(n));
}

export interface ActiveSlicerTarget {
  printer?: SlicerPrinter;
  filament?: string;
  /** Impresoras de red de este modelo */
  physical: NetPrinter[];
  /** La impresora física elegida */
  target?: NetPrinter;
}

export function resolveSlicerTarget(info: SlicerInfo | undefined, settings: { printer?: string; filament?: string } | undefined, printerName?: string): ActiveSlicerTarget {
  const printers = info?.printers ?? [];
  const printer = settings?.printer ? printers.find((p) => p.name === settings.printer) : (matchPrinter(printers, printerName) ?? printers[0]);
  const filament = printer ? (printer.filaments.includes(settings?.filament ?? "") ? settings?.filament : printer.default_filament) : undefined;
  const physical = netPrinters().filter((n) => n.model === printer?.model);
  const target = physical.find((n) => n.id === selectedNetPrinter()?.id) ?? physical[0];
  return { printer, filament, physical, target };
}

/** El destino de la calibración (impresora física + perfil + filamento), si hay todo */
export const activeCalTarget = (a: ActiveSlicerTarget): CalTarget | undefined =>
  a.target && a.printer && a.filament ? calTarget(a.target, a.printer.name, a.filament) : undefined;
