/**
 * Articulados (PLAN_ARTICULADOS): franjas donde van las articulaciones. El backend corta y mide en
 * milímetros con Z arriba; acá todo va en coordenadas de la malla (escena) salvo el ancho, en mm.
 */
import { invoke } from "@tauri-apps/api/core";
import { t } from "./i18n";
import type { BandOverlay } from "./Viewer3D";

export type V3 = [number, number, number];

/** Una franja: centro y dirección en la escena, punto que eligió la parte y ancho en mm */
export interface Band {
  center: V3;
  normal: V3;
  pick: V3;
  width_mm: number;
}

export type BandIssueKind = "EmptyMesh" | "NoRing" | "OpenRing" | "RingsTouch" | "NotSeparated" | "BandLeaks";

/** Lo que devuelve el backend de una franja */
export interface BandView {
  band: Band;
  /** Contornos de los dos cortes (el primero de cada corte es el de afuera) */
  rings: V3[][];
  area_mm2: number;
  /** Diámetro del círculo más grande que cabe adentro */
  inner_diameter_mm: number;
  inner_center: V3;
  issue: { kind: BandIssueKind } | null;
}

/** Pared mínima alrededor del mecanismo (mm) para decir qué tamaño cabe */
export const MIN_WALL_MM = 1.6;

/** Diámetro del mecanismo más grande que cabe dejando la pared mínima */
export const maxMechanismMm = (v: BandView) => Math.max(0, v.inner_diameter_mm - 2 * MIN_WALL_MM);

export function bandIssueText(kind: BandIssueKind): string {
  switch (kind) {
    case "EmptyMesh":
      return t("No hay modelo para cortar.");
    case "NoRing":
      return t("La franja no cruza el modelo.");
    case "OpenRing":
      return t("La malla tiene un agujero en esa zona: repárala o mueve la franja.");
    case "RingsTouch":
      return t("Ahí la franja toca otra parte del modelo: muévela o inclínala.");
    case "NotSeparated":
      return t("Esa franja no suelta la parte (sigue unida por otro lado): muévela o inclínala.");
    case "BandLeaks":
      return t("La franja se mete en otra parte del modelo: hazla más angosta o muévela.");
  }
}

/** Mecanismo de una articulación */
export type MechanismKind = "ball" | "hinge" | "swivel" | "link";

export interface BandMechanism {
  kind: MechanismKind;
  /** Medida principal en mm (0 = la más grande que cabe) */
  size_mm: number;
  /** Bisagra: giro del eje alrededor de la franja (grados), decide hacia dónde dobla */
  hinge_turn_deg: number;
  /** Rótula: afinar la parte que cuelga para doblar hasta este ángulo (0 = no) */
  bevel_deg: number;
  /** Bisagra: dobla hacia un solo lado */
  hinge_one_way: boolean;
  /** Bisagra: tope en grados (0 = libre) */
  hinge_max_deg: number;
}

export const DEFAULT_MECHANISM: BandMechanism = { kind: "ball", size_mm: 0, hinge_turn_deg: 0, bevel_deg: 0, hinge_one_way: false, hinge_max_deg: 0 };

/** Hasta cuánto dobla hacia un lado: hacia dónde va la punta y el ángulo del primer choque */
export interface BendLimit {
  azimuth_deg: number;
  max_deg: number;
}

/** Una articulación en la interfaz: lo que devolvió el backend de su franja y el mecanismo elegido */
export interface BandItem {
  view: BandView;
  mech: BandMechanism;
  /** Lo último medido de cuánto dobla (se borra al cambiar la franja o el mecanismo) */
  bend?: BendLimit[];
  /** Si salió del esqueleto: la articulación y su hija (para probar con las poses) */
  bone?: number;
  childBone?: number;
}

export const MECHANISMS: { id: MechanismKind; label: string; hint: string }[] = [
  { id: "ball", label: "Rótula", hint: "Bola y copa: gira para todos lados (hombros, caderas, cuello)." },
  { id: "hinge", label: "Bisagra", hint: "Dobla hacia un solo lado, con pasador aparte o filamento de 1,75 mm (codos, rodillas)." },
  { id: "swivel", label: "Giro", hint: "Gira sobre su eje sin doblar (cintura, muñeca)." },
  { id: "link", label: "Eslabón", hint: "Rótula chica para repetir en cadena (colas, tentáculos)." },
];

/** Resultado de aplicar: las piezas, como al dividir */
export interface ArticulatedPieces {
  piece_count: number;
  pieces: { index: number; label: string; vertex_count: number; face_count: number; dimensions: V3 }[];
  /** Avisos (por ejemplo, una rótula que ya armada puede necesitar soporte) */
  notes: string[];
  /** Quedó en una sola pieza para imprimir ya armada */
  in_place: boolean;
}

const jointInput = (it: BandItem) => ({ band: it.view.band, ...it.mech });

export const applyJoints = (items: BandItem[], clearance: number, minWall: number, inPlace: boolean) =>
  invoke<ArticulatedPieces>("articulated_apply", { joints: items.map(jointInput), clearance, minWall, inPlace });

export const measureBend = (item: BandItem, clearance: number, minWall: number) =>
  invoke<BendLimit[]>("articulated_bend", { joint: jointInput(item), clearance, minWall });

export const suggestBand = (point: V3, normal: V3) => invoke<BandView>("articulated_suggest_band", { point, normal });
export const previewBand = (band: Band) => invoke<BandView>("articulated_preview_band", { band });
export const straightenBand = (band: Band) => invoke<BandView>("articulated_straighten_band", { band });

export const bandOverlay = (v: BandView): BandOverlay => ({ rings: v.rings, center: v.band.center, normal: v.band.normal, issue: !!v.issue });
