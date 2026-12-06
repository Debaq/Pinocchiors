// Biblioteca maker: el catálogo (lo arma el backend desde sus tablas de
// medidas) y el nombre de cada pieza, como lo da `cad_model::library::describe`.

import { invoke } from "@tauri-apps/api/core";
import type { CatalogItem, LibraryCategory, LibraryPart } from "./cad";
import { t } from "./i18n";
import { tBackend } from "./i18nBackend";

let cache: Promise<CatalogItem[]> | undefined;

/** El catálogo (se pide una vez) */
export function libraryCatalog(): Promise<CatalogItem[]> {
  cache ??= invoke<CatalogItem[]>("cad_library_catalog").catch((e) => {
    cache = undefined;
    throw e;
  });
  return cache;
}

/** Categorías en el orden de las pestañas */
export const LIBRARY_CATEGORIES: { id: LibraryCategory; label: () => string }[] = [
  { id: "motors", label: () => t("Motores") },
  { id: "profiles", label: () => t("Perfiles") },
  { id: "boards", label: () => t("Placas") },
  { id: "magnets", label: () => t("Imanes") },
  { id: "fasteners", label: () => t("Tornillería") },
  { id: "motion", label: () => t("Movimiento") },
  { id: "modules", label: () => t("Módulos") },
  { id: "bricks", label: () => t("Ladrillos") },
];

/** Variante de un ladrillo: «AxLxP» y «-d» al final para el tamaño doble */
export const brickVariant = (w: number, l: number, plates: number, double: boolean) => `${w}x${l}x${plates}${double ? "-d" : ""}`;

/** Lo que dice la variante de un ladrillo (`plates` es el alto de fábrica del tipo si no lo trae) */
export function parseBrickVariant(variant: string | undefined, plates: number): { w: number; l: number; plates: number; double: boolean } {
  const v = variant ?? "";
  const double = v.endsWith("-d");
  const nums = (double ? v.slice(0, -2) : v).split("x").map((n) => parseInt(n, 10));
  const ok = nums.length >= 2 && nums.every((n) => Number.isFinite(n) && n > 0);
  return { w: ok ? nums[0] : 2, l: ok ? nums[1] : 4, plates: ok && nums.length > 2 ? nums[2] : plates, double };
}

/** Alto de fábrica (placas) de cada tipo de ladrillo */
export const BRICK_PLATES: Record<string, number> = { brick_plate: 1, brick_tile: 1 };

const mm = (v: number) => String(+v.toFixed(2));

/** «NEMA 17 · 48 mm», «Perfil 2020 · 350 mm» (en español: es el nombre que se guarda) */
export function libraryName(items: CatalogItem[], p: LibraryPart): string {
  const it = items.find((i) => i.id === p.item);
  if (!it) return p.item;
  let out = it.name;
  if (it.category === "bricks" && (!p.role || p.role === "part")) {
    // Como `bricks::describe` del backend: «Ladrillo · 2 × 4 · 6 placas · doble»
    const base = BRICK_PLATES[it.id] ?? 3;
    const b = parseBrickVariant(p.variant || it.variants[0]?.id, base);
    out += ` · ${b.w} × ${b.l}`;
    if (b.plates !== base) out += ` · ${b.plates} placas`;
    if (b.double) out += " · doble";
    return out;
  }
  const v = it.variants.find((x) => x.id === p.variant) ?? it.variants[0];
  if (v && v.label && it.variants.length > 1) out += ` · ${v.label}`;
  if (it.length && p.length !== undefined) out += ` · ${mm(p.length)} mm`;
  if (p.role === "holes") return `Agujeros para ${out}`;
  if (p.role === "mounts") return `Soportes para ${out}`;
  return out;
}

/** El nombre en el idioma de la interfaz (los nombres del catálogo vienen en español) */
export const itemLabel = (it: CatalogItem) => tBackend(it.name);
