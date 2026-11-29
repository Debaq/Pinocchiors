// Archivos del sketch: coordenadas de un CSV o TXT, importar DXF (líneas,
// arcos, círculos, polilíneas con curvatura, splines, elipses y puntos) y
// exportar a DXF y SVG. Funciones puras: se prueban con node
// (e2e/sketchFiles.test.mjs).

import { addEntity, addPoint, addText, geometryPoints, sketchId, type Geometry, type P2, type Sketch, type SketchConstraint, type SketchEntity } from "./cad.ts";
import { polylineOf } from "./sketchCheck.ts";
import { between } from "./sketchTrim.ts";
import { t as tr } from "./i18n.ts";
import { addLayer, insertBlock } from "./sketchBlocks.ts";
import { applyFrame } from "./sketchTransform.ts";
import { layoutText, type Contour, type TextFont } from "./sketchText.ts";

const sub = (a: P2, b: P2): P2 => [a[0] - b[0], a[1] - b[1]];
const len = (v: P2) => Math.hypot(v[0], v[1]);

// ─── Coordenadas ──────────────────────────────────────────────────────────

/**
 * Puntos de un archivo de coordenadas: una fila por punto con x e y (una z
 * se ignora), separados por coma, punto y coma, tabulación o espacios. Con
 * punto y coma, tabulación o espacios entre números con coma, la coma es
 * decimal. Las filas que no son
 * números (encabezados, comentarios con #) se saltean.
 */
export function parseCoordinates(text: string): P2[] | string {
  const out: P2[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.replace(/#.*/, "").trim();
    if (!line) continue;
    // Coma decimal: con punto y coma o tabulación entre columnas, o con espacios
    // entre números que llevan coma («1,5 2,5» es (1,5; 2,5), no (1; 5))
    const spaced = line.split(/\s+/);
    const commaBySpace = spaced.length >= 2 && spaced.every((x) => /^[-+]?(\d+(,\d+)?|,\d+)(e[-+]?\d+)?$/i.test(x)) && spaced.some((x) => x.includes(","));
    const decimalComma = /[;\t]/.test(line) || commaBySpace;
    const parts = (/[;\t]/.test(line) ? line.split(/[;\t]+/) : commaBySpace ? spaced : line.split(/[,\s]+/)).map((x) => x.trim()).filter(Boolean);
    const nums = parts.map((x) => Number(decimalComma ? x.replace(",", ".") : x));
    if (nums.length < 2 || nums.some((v) => !Number.isFinite(v))) continue;
    out.push([nums[0], nums[1]]);
  }
  if (out.length < 2) return tr("El archivo no tiene al menos dos filas con x e y");
  return out;
}

// ─── Lo que se agrega al sketch ───────────────────────────────────────────

/** Forma leída de un archivo (en mm, coordenadas del sketch) */
export type Shape =
  | { kind: "line"; a: P2; b: P2 }
  | { kind: "circle"; c: P2; r: number }
  /** Arco antihorario de `a` a `b` */
  | { kind: "arc"; c: P2; a: P2; b: P2 }
  /** Spline por puntos de paso */
  | { kind: "spline"; points: P2[]; closed: boolean }
  /** Por polos; cerrada: periódica uniforme (los polos no se repiten) */
  | { kind: "bspline"; poles: P2[]; degree: number; knots?: number[]; weights?: number[]; closed?: boolean }
  /** Elipse (`start`/`end` = arco antihorario) */
  | { kind: "ellipse"; c: P2; major: P2; minor: P2; start?: P2; end?: P2 }
  | { kind: "point"; p: P2 };

/**
 * Agrega las formas al sketch con los extremos compartidos donde coinciden
 * (así las regiones se cierran) y devuelve las entidades nuevas.
 */
export function addShapes(s: Sketch, shapes: (Shape | DxfShape)[], construction = false, layers?: Map<string, number>): number[] {
  // Tolerancia por el tamaño del dibujo, no por lo lejos del origen: con
  // coordenadas georreferenciadas (millones de mm) eran 0,5 mm y se unían
  // extremos distintos y se borraban líneas cortas. El piso es lo que
  // distinguen los números a esa distancia.
  let [x0, y0, x1, y1, far] = [Infinity, Infinity, -Infinity, -Infinity, 0];
  for (const sh of shapes)
    for (const p of shapePoints(sh)) {
      [x0, y0, x1, y1] = [Math.min(x0, p[0]), Math.min(y0, p[1]), Math.max(x1, p[0]), Math.max(y1, p[1])];
      far = Math.max(far, Math.abs(p[0]), Math.abs(p[1]));
    }
  const extent = Number.isFinite(x0) ? Math.max(x1 - x0, y1 - y0, 1e-3) : 1;
  const tol = Math.max(extent * 1e-7, far * 1e-12);
  // Solo se comparten los extremos; los puntos sueltos, centros y polos no
  const ends: { p: P2; id: number }[] = [];
  const endPoint = (p: P2) => {
    const hit = ends.find((e) => len(sub(e.p, p)) <= tol);
    if (hit) return hit.id;
    const id = addPoint(s, p);
    ends.push({ p, id });
    return id;
  };
  const made: number[] = [];
  let meta: DxfShape = shapes[0] as DxfShape;
  const add = (g: Geometry) => {
    const id = addEntity(s, g);
    const e = s.entities.find((x) => x.id === id)!;
    if (construction || meta.construction) e.construction = true;
    if (meta.infinite) e.infinite = true;
    const layer = meta.layer !== undefined ? layers?.get(meta.layer) : undefined;
    if (layer !== undefined) e.layer = layer;
    made.push(id);
  };
  for (const sh of shapes) {
    meta = sh as DxfShape;
    switch (sh.kind) {
      case "line":
        if (len(sub(sh.a, sh.b)) > tol) add({ type: "line", start: endPoint(sh.a), end: endPoint(sh.b) });
        break;
      case "circle":
        add({ type: "circle", center: addPoint(s, sh.c), radius: sh.r });
        break;
      case "arc":
        add({ type: "arc", center: addPoint(s, sh.c), start: endPoint(sh.a), end: endPoint(sh.b) });
        break;
      case "spline": {
        const pts = sh.closed && len(sub(sh.points[0], sh.points[sh.points.length - 1])) <= tol ? sh.points.slice(0, -1) : sh.points;
        const ids = pts.map((p, i) => (!sh.closed && (i === 0 || i === pts.length - 1) ? endPoint(p) : addPoint(s, p)));
        add({ type: "spline", points: ids, closed: sh.closed });
        break;
      }
      case "bspline": {
        const n = sh.poles.length;
        const weights = sh.weights && sh.weights.some((w) => w !== 1) ? { weights: sh.weights } : {};
        if (sh.closed) {
          add({ type: "bspline", poles: sh.poles.map((p) => addPoint(s, p)), degree: sh.degree, closed: true, ...weights });
          break;
        }
        const ids = sh.poles.map((p, i) => (i === 0 || i === n - 1 ? endPoint(p) : addPoint(s, p)));
        add({ type: "bspline", poles: ids, degree: sh.degree, ...(sh.knots ? { knots: sh.knots } : {}), ...weights });
        break;
      }
      case "ellipse": {
        const [c, a, b] = [addPoint(s, sh.c), addPoint(s, sh.major), addPoint(s, sh.minor)];
        if (sh.start && sh.end) add({ type: "ellipse_arc", center: c, major: a, minor: b, start: endPoint(sh.start), end: endPoint(sh.end) });
        else add({ type: "ellipse", center: c, major: a, minor: b });
        break;
      }
      case "point":
        add({ type: "point", point: addPoint(s, sh.p) });
        break;
    }
  }
  return made;
}

function shapePoints(sh: Shape): P2[] {
  switch (sh.kind) {
    case "line":
      return [sh.a, sh.b];
    case "circle":
      return [sh.c];
    case "arc":
      return [sh.c, sh.a, sh.b];
    case "spline":
      return sh.points;
    case "bspline":
      return sh.poles;
    case "ellipse":
      return [sh.c, sh.major, sh.minor];
    case "point":
      return [sh.p];
  }
}

// ─── DXF ──────────────────────────────────────────────────────────────────

/** mm por unidad según $INSUNITS (todas las de la referencia de DXF) */
const UNITS: Record<number, number> = {
  0: 1,
  1: 25.4,
  2: 304.8,
  3: 1609344,
  4: 1,
  5: 10,
  6: 1000,
  7: 1e6,
  8: 0.0000254,
  9: 0.0254,
  10: 914.4,
  11: 1e-7,
  12: 1e-6,
  13: 0.001,
  14: 100,
  15: 10000,
  16: 100000,
  17: 1e12,
  18: 1.495978707e14,
  19: 9.4607304725808e18,
  20: 3.0856775814913673e19,
  21: 304.8006096012192,
  22: 25.4000508001016,
  23: 914.4018288036576,
  24: 1609347.2186944373,
};

/** Transformación afín del plano [a, b, c, d, e, f]: (x, y) → (a·x + c·y + e, b·x + d·y + f) */
type Xf = [number, number, number, number, number, number];
const apply = (m: Xf, p: P2): P2 => [m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5]];
/** m después de n */
const compose = (m: Xf, n: Xf): Xf => [
  m[0] * n[0] + m[2] * n[1],
  m[1] * n[0] + m[3] * n[1],
  m[0] * n[2] + m[2] * n[3],
  m[1] * n[2] + m[3] * n[3],
  m[0] * n[4] + m[2] * n[5] + m[4],
  m[1] * n[4] + m[3] * n[5] + m[5],
];
const linear = (m: Xf, v: P2): P2 => [m[0] * v[0] + m[2] * v[1], m[1] * v[0] + m[3] * v[1]];
const det = (m: Xf) => m[0] * m[3] - m[1] * m[2];
/** Sin deformar (giro, escala pareja y quizás espejo): un círculo sigue siendo círculo */
const similar = (m: Xf) => {
  const s = Math.hypot(m[0], m[1]);
  return Math.abs(Math.hypot(m[2], m[3]) - s) <= 1e-9 * s && Math.abs(m[0] * m[2] + m[1] * m[3]) <= 1e-9 * s * s;
};

/** Ejes principales de la elipse c + u·cos t + v·sin t (u y v conjugados, no siempre perpendiculares) */
function principal(u: P2, v: P2): { major: P2; minor: P2 } {
  const [uu, vv, uv] = [u[0] * u[0] + u[1] * u[1], v[0] * v[0] + v[1] * v[1], u[0] * v[0] + u[1] * v[1]];
  const t = 0.5 * Math.atan2(2 * uv, uu - vv);
  const at = (a: number): P2 => [u[0] * Math.cos(a) + v[0] * Math.sin(a), u[1] * Math.cos(a) + v[1] * Math.sin(a)];
  const [p, q] = [at(t), at(t + Math.PI / 2)];
  return len(p) >= len(q) ? { major: p, minor: q } : { major: q, minor: p };
}

/** La forma llevada por `m` (un círculo deformado es elipse; un espejo invierte el sentido de los arcos) */
function transformShape(sh: Shape, m: Xf): Shape {
  const flip = det(m) < 0;
  switch (sh.kind) {
    case "line":
      return { kind: "line", a: apply(m, sh.a), b: apply(m, sh.b) };
    case "point":
      return { kind: "point", p: apply(m, sh.p) };
    case "circle": {
      const c = apply(m, sh.c);
      if (similar(m)) return { kind: "circle", c, r: sh.r * Math.sqrt(Math.abs(det(m))) };
      const { major, minor } = principal(linear(m, [sh.r, 0]), linear(m, [0, sh.r]));
      return { kind: "ellipse", c, major: [c[0] + major[0], c[1] + major[1]], minor: [c[0] + minor[0], c[1] + minor[1]] };
    }
    case "arc": {
      const [c, a, b] = [apply(m, sh.c), apply(m, sh.a), apply(m, sh.b)];
      const [from, to] = flip ? [b, a] : [a, b];
      if (similar(m)) return { kind: "arc", c, a: from, b: to };
      const r = len(sub(sh.a, sh.c));
      const { major, minor } = principal(linear(m, [r, 0]), linear(m, [0, r]));
      return { kind: "ellipse", c, major: [c[0] + major[0], c[1] + major[1]], minor: [c[0] + minor[0], c[1] + minor[1]], start: from, end: to };
    }
    case "ellipse": {
      const c = apply(m, sh.c);
      const ends = sh.start && sh.end ? (flip ? { start: apply(m, sh.end), end: apply(m, sh.start) } : { start: apply(m, sh.start), end: apply(m, sh.end) }) : {};
      // Sin deformar, los ejes siguen siendo ejes
      if (similar(m)) return { kind: "ellipse", c, major: apply(m, sh.major), minor: apply(m, sh.minor), ...ends };
      const { major, minor } = principal(linear(m, sub(sh.major, sh.c)), linear(m, sub(sh.minor, sh.c)));
      return { kind: "ellipse", c, major: [c[0] + major[0], c[1] + major[1]], minor: [c[0] + minor[0], c[1] + minor[1]], ...ends };
    }
    case "spline":
      return { ...sh, points: sh.points.map((p) => apply(m, p)) };
    case "bspline":
      return { ...sh, poles: sh.poles.map((p) => apply(m, p)) };
  }
}

/** Una forma que se puede dibujar: números finitos y tamaño (radio 0, elipse sin semieje, NaN: no) */
function usable(sh: Shape): boolean {
  if (!shapePoints(sh).every((p) => Number.isFinite(p[0]) && Number.isFinite(p[1]))) return false;
  switch (sh.kind) {
    case "circle":
      return Number.isFinite(sh.r) && sh.r > 0;
    case "arc":
      return len(sub(sh.a, sh.c)) > 0 && len(sub(sh.b, sh.c)) > 0;
    case "ellipse":
      return len(sub(sh.major, sh.c)) > 0 && len(sub(sh.minor, sh.c)) > 0;
    case "bspline":
      return sh.poles.length >= 2 && (sh.weights ?? []).every((w) => Number.isFinite(w) && w > 0);
    case "spline":
      return sh.points.length >= 2;
    default:
      return true;
  }
}

type DxfEnt = { type: string; data: [number, string][] };

/** Entidades (grupos que empiezan con código 0) entre `from` y el primer `0 <end>` */
function entitiesOf(pairs: [number, string][], from: number, end: string): { ents: DxfEnt[]; next: number } {
  const ents: DxfEnt[] = [];
  let i = from;
  for (; i < pairs.length; i++) {
    const [c, v] = pairs[i];
    if (c === 0 && v === end) break;
    if (c === 0) ents.push({ type: v, data: [] });
    else ents[ents.length - 1]?.data.push([c, v]);
  }
  return { ents, next: i };
}

/**
 * La SPLINE de un DXF: sujeta a su dominio (así empieza y termina en sus
 * polos de las puntas, que se unen con lo demás; antes los extremos iban a
 * los polos aunque la curva no pasara por ellos) y cerrada si lo es.
 */
function dxfSpline(poles: P2[], degree: number, knots: number[], weights: number[], closed: boolean): Shape | undefined {
  const n = poles.length;
  const p = Math.max(1, Math.min(degree, n - 1));
  const w = weights.length === n ? weights : undefined;
  let curve: { poles: P2[]; degree: number; knots: number[]; weights?: number[] } | undefined;
  if (knots.length === n + p + 1 && knots.every((k, i) => i === 0 || k >= knots[i - 1])) curve = { poles, degree: p, knots, ...(w ? { weights: w } : {}) };
  else if (closed && knots.length === n + 1) {
    // Periódica con un solo período de nudos: los polos dan la vuelta
    const period = knots[n] - knots[0];
    const ext = [...knots.slice(n - p, n).map((k) => k - period), ...knots, ...knots.slice(1, p + 1).map((k) => k + period)];
    const wrap = [...poles, ...poles.slice(0, p)];
    curve = { poles: wrap, degree: p, knots: ext, ...(w ? { weights: [...w, ...w.slice(0, p)] } : {}) };
  }
  if (!curve) {
    if (closed) return { kind: "bspline", poles, degree: p, closed: true, ...(w ? { weights: w } : {}) };
    return { kind: "bspline", poles, degree: p, ...(w ? { weights: w } : {}) };
  }
  const m = curve.poles.length;
  const [u0, u1] = [curve.knots[p], curve.knots[m]];
  if (!(u1 > u0)) return undefined;
  const part = between(curve, u0, u1);
  const out: Shape = { kind: "bspline", poles: part.poles, degree: part.degree, knots: part.knots, ...(part.weights ? { weights: part.weights } : {}) };
  // Cerrada pero sus puntas no se tocan (polos sin repetir y nudos de una abierta): periódica uniforme
  const [a, b] = [part.poles[0], part.poles[part.poles.length - 1]];
  if (closed && len(sub(a, b)) > 1e-9 * Math.max(1, ...part.poles.map((q) => Math.max(Math.abs(q[0]), Math.abs(q[1]))))) {
    const same = (i: number, j: number) => len(sub(poles[i], poles[j])) <= 1e-12 * Math.max(1, Math.abs(poles[i][0]), Math.abs(poles[i][1]));
    const repeated = n > 2 * p && Array.from({ length: p }, (_, i) => i).every((i) => same(i, n - p + i));
    return { kind: "bspline", poles: repeated ? poles.slice(0, n - p) : poles, degree: p, closed: true, ...(w ? { weights: repeated ? w.slice(0, n - p) : w } : {}) };
  }
  return out;
}

/** Capa del DXF que pasa al sketch (la «0» no: lo que está en ella queda sin capa) */
export interface DxfLayer {
  name: string;
  hidden?: boolean;
  locked?: boolean;
}

/** Forma del DXF con su capa; las de líneas de eje quedan de construcción y las XLINE/RAY, infinitas */
export type DxfShape = Shape & { layer?: string; construction?: boolean; infinite?: boolean };

/** Renglón de texto (TEXT, MTEXT o atributo): línea base en `at`, alineado respecto de ella */
export interface DxfText {
  text: string;
  at: P2;
  height: number;
  /** Giro en grados (antihorario) */
  degrees: number;
  align: "left" | "center" | "right";
  layer?: string;
}

/** Bloque del DXF: sus formas en mm con el punto base en (0, 0) */
export interface DxfBlock {
  name: string;
  shapes: DxfShape[];
}

/** Copia de un bloque: punto de inserción, giro o reflejo (2×2 por filas) y escala pareja */
export interface DxfInsert {
  block: string;
  at: P2;
  frame: [number, number, number, number];
  scale: number;
  layer?: string;
}

/** Cota del DXF que se puede pasar a una cota del sketch (puntos en mm) */
export type DxfDim = { kind: "horizontal" | "vertical" | "aligned"; a: P2; b: P2 } | { kind: "radius" | "diameter"; c: P2; r: number };

export interface DxfResult {
  shapes: DxfShape[];
  /** Lo que no se pudo leer, por tipo de entidad */
  skipped: Record<string, number>;
  /** Capas usadas (sin la «0»), con las apagadas o congeladas ocultas */
  layers: DxfLayer[];
  texts: DxfText[];
  /** Solo con `keepBlocks`: bloques y sus copias (si no, las copias vienen desarmadas en `shapes`) */
  blocks: DxfBlock[];
  inserts: DxfInsert[];
  dims: DxfDim[];
}

const BINARY_SENTINEL = "AutoCAD Binary DXF\r\n\x1a\0";

/** Página de códigos de un DXF viejo ($DWGCODEPAGE) → nombre para TextDecoder */
function codepage(name: string | undefined): string {
  const n = (name ?? "").toUpperCase().match(/(\d+)$/)?.[1];
  const map: Record<string, string> = { "874": "windows-874", "932": "shift_jis", "936": "gbk", "949": "euc-kr", "950": "big5" };
  if (n && map[n]) return map[n];
  if (n && /^125\d$/.test(n)) return `windows-${n}`;
  return "windows-1252";
}

/** Texto de un DXF: UTF-8 (2007 en adelante) o la página de códigos que dice el encabezado */
function decodeDxf(bytes: Uint8Array): string {
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    const head = new TextDecoder("windows-1252").decode(bytes.subarray(0, 256 * 1024));
    const cp = head.match(/\$DWGCODEPAGE\s*\r?\n\s*3\s*\r?\n\s*(\S+)/)?.[1];
    try {
      return new TextDecoder(codepage(cp)).decode(bytes);
    } catch {
      return new TextDecoder("windows-1252").decode(bytes);
    }
  }
}

/** Tipo del valor de un código de grupo en el DXF binario */
function binaryKind(c: number): "s" | "d" | "i16" | "i32" | "i64" | "b" | "bin" {
  if (c <= 9) return "s";
  if (c < 60) return "d";
  if (c < 100) return c >= 90 ? "i32" : "i16";
  if (c < 110) return "s";
  if (c < 150) return "d";
  if (c >= 160 && c < 170) return "i64";
  if (c >= 170 && c < 180) return "i16";
  if (c >= 210 && c < 240) return "d";
  if (c >= 270 && c < 290) return "i16";
  if (c >= 290 && c < 300) return "b";
  if (c >= 310 && c < 320) return "bin";
  if (c >= 300 && c < 370) return "s";
  if (c >= 370 && c < 390) return "i16";
  if (c >= 390 && c < 400) return "s";
  if (c >= 400 && c < 410) return "i16";
  if (c >= 410 && c < 420) return "s";
  if (c >= 420 && c < 430) return "i32";
  if (c >= 430 && c < 440) return "s";
  if (c >= 440 && c < 460) return "i32";
  if (c >= 460 && c < 470) return "d";
  if (c === 1004) return "bin";
  if (c >= 1010 && c < 1060) return "d";
  if (c >= 1060 && c < 1071) return "i16";
  if (c === 1071) return "i32";
  return "s";
}

/** Pares (código, valor) de un DXF binario (R12: códigos de 1 byte; R13 en adelante: de 2) */
function binaryPairs(b: Uint8Array): [number, string][] | string {
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const wide = b[BINARY_SENTINEL.length + 1] === 0;
  const utf8 = new TextDecoder("utf-8", { fatal: true });
  const ansi = new TextDecoder("windows-1252");
  const out: [number, string][] = [];
  let i = BINARY_SENTINEL.length;
  const bad = () => tr("El DXF binario está cortado o dañado");
  while (i < b.length) {
    let code: number;
    if (wide) {
      if (i + 2 > b.length) return bad();
      code = dv.getUint16(i, true);
      i += 2;
    } else {
      code = b[i++];
      if (code === 255) {
        if (i + 2 > b.length) return bad();
        code = dv.getUint16(i, true);
        i += 2;
      }
    }
    const kind = binaryKind(code);
    const size = { d: 8, i16: 2, i32: 4, i64: 8, b: 1 } as Record<string, number>;
    if (kind in size && i + size[kind] > b.length) return bad();
    let v = "";
    switch (kind) {
      case "s": {
        let j = i;
        while (j < b.length && b[j] !== 0) j++;
        const raw = b.subarray(i, j);
        try {
          v = utf8.decode(raw);
        } catch {
          v = ansi.decode(raw);
        }
        i = j + 1;
        break;
      }
      case "d":
        v = String(dv.getFloat64(i, true));
        break;
      case "i16":
        v = String(dv.getInt16(i, true));
        break;
      case "i32":
        v = String(dv.getInt32(i, true));
        break;
      case "i64":
        v = String(dv.getBigInt64(i, true));
        break;
      case "b":
        v = String(b[i]);
        break;
      case "bin":
        if (i >= b.length) return bad();
        i += 1 + b[i];
        break;
    }
    if (kind in size) i += size[kind];
    out.push([code, v]);
    if (code === 0 && v === "EOF") break;
  }
  return out;
}

/** Pares (código, valor) de un DXF de texto */
function textPairs(text: string): [number, string][] | string {
  const lines = text.replace(/^﻿/, "").split(/\r?\n/);
  const pairs: [number, string][] = [];
  for (let i = 0; i + 1 < lines.length; i += 2) {
    const raw = lines[i].trim();
    const code = Number(raw);
    if (!raw || !Number.isInteger(code)) return tr("No parece un DXF (ni de texto ni binario)");
    const value = lines[i + 1].trim();
    pairs.push([code, value]);
    if (code === 0 && value === "EOF") break;
  }
  return pairs;
}

/** Tipos de línea de eje o de simetría: lo que va en ellos queda de construcción (no arma perfiles) */
const AXIS_LINETYPE = /^(CENTER|CENTRE|PHANTOM|DASHDOT|DIVIDE|BORDER|ACAD_ISO(0[4589]|1[0-5])W100|JIS_08|JIS_09)/i;

/** Texto de un TEXT o un MTEXT sin los códigos de formato (%%c, \P, {\f…;}, \U+…) */
function cleanText(raw: string, mtext: boolean): string {
  let s = raw;
  if (mtext) {
    s = s.replace(/\\\\/g, "\u0000").replace(/\\\{/g, "\u0001").replace(/\\\}/g, "\u0002");
    s = s
      .replace(/\\U\+([0-9a-fA-F]{4})/g, (_, h: string) => String.fromCharCode(parseInt(h, 16)))
      .replace(/\\P/g, "\n")
      .replace(/\\S([^;]*);/g, (_, f: string) => f.replace(/[#^]/g, "/"))
      .replace(/\\[ACcFfHhQTWp][^;]*;/g, "")
      .replace(/\\[LlOoKkNX]/g, "")
      .replace(/\\~/g, " ")
      .replace(/[{}]/g, "")
      .replace(/\u0000/g, "\\")
      .replace(/\u0001/g, "{")
      .replace(/\u0002/g, "}");
  } else s = s.replace(/\\U\+([0-9a-fA-F]{4})/g, (_, h: string) => String.fromCharCode(parseInt(h, 16)));
  return s
    .replace(/%%[cC]/g, "Ø")
    .replace(/%%[dD]/g, "°")
    .replace(/%%[pP]/g, "±")
    .replace(/%%[uUoOkK]/g, "")
    .replace(/%%(\d{3})/g, (_, n: string) => String.fromCharCode(Number(n)))
    .replace(/%%%/g, "%")
    .replace(/\^I/g, " ");
}

/** Arco de un borde de rayado: con `ccw` falso los ángulos van medidos en sentido horario */
function hatchArc(c: P2, r: number, s: number, e: number, ccw: boolean): Shape {
  if (Math.abs(e - s) >= 360 - 1e-9) return { kind: "circle", c, r };
  const [a0, a1] = ccw ? [s, e] : [-e, -s];
  const at = (d: number): P2 => [c[0] + r * Math.cos((d * Math.PI) / 180), c[1] + r * Math.sin((d * Math.PI) / 180)];
  return { kind: "arc", c, a: at(a0), b: at(a1) };
}

/** Bordes de un HATCH (en su plano) y si son los de otras entidades (asociativo, con sus fuentes) */
function hatchBoundaries(data: [number, string][]): { shapes: Shape[]; linked: boolean } {
  let i = data.findIndex(([c]) => c === 91);
  if (i < 0) return { shapes: [], linked: false };
  const associative = data.find(([c]) => c === 71)?.[1] === "1";
  const paths = Number(data[i++][1]);
  const peek = (c: number) => data[i]?.[0] === c;
  const take = (c: number, d = 0) => (peek(c) ? Number(data[i++][1]) : d);
  const out: Shape[] = [];
  let sources = 0;
  for (let p = 0; p < paths && i < data.length; p++) {
    while (i < data.length && !peek(92)) i++;
    const flags = take(92);
    if (flags & 2) {
      take(72);
      take(73);
      const n = take(93);
      const verts: { p: P2; bulge: number }[] = [];
      for (let k = 0; k < n && peek(10); k++) {
        const x = take(10);
        const y = take(20);
        verts.push({ p: [x, y], bulge: take(42) });
      }
      out.push(...polyline(verts, true));
    } else {
      const edges = take(93);
      for (let k = 0; k < edges; k++) {
        const t = take(72);
        if (t === 1) {
          const a: P2 = [take(10), take(20)];
          out.push({ kind: "line", a, b: [take(11), take(21)] });
        } else if (t === 2) {
          const c: P2 = [take(10), take(20)];
          const r = take(40);
          const [s, e] = [take(50), take(51)];
          out.push(hatchArc(c, r, s, e, take(73, 1) !== 0));
        } else if (t === 3) {
          const c: P2 = [take(10), take(20)];
          const m: P2 = [take(11), take(21)];
          const ratio = take(40, 1);
          const [s0, e0] = [take(50), take(51)];
          const ccw = take(73, 1) !== 0;
          const minor: P2 = [-m[1] * ratio, m[0] * ratio];
          const at = (d: number): P2 => {
            const t2 = (d * Math.PI) / 180;
            return [c[0] + m[0] * Math.cos(t2) + minor[0] * Math.sin(t2), c[1] + m[1] * Math.cos(t2) + minor[1] * Math.sin(t2)];
          };
          const full = Math.abs(e0 - s0) >= 360 - 1e-9;
          const [s, e] = ccw ? [s0, e0] : [-e0, -s0];
          out.push({ kind: "ellipse", c, major: [c[0] + m[0], c[1] + m[1]], minor: [c[0] + minor[0], c[1] + minor[1]], ...(full ? {} : { start: at(s), end: at(e) }) });
        } else if (t === 4) {
          const degree = take(94, 3);
          take(73);
          const periodic = take(74) === 1;
          const [nk, nc] = [take(95), take(96)];
          const knots: number[] = [];
          for (let q = 0; q < nk && peek(40); q++) knots.push(take(40));
          const poles: P2[] = [];
          const weights: number[] = [];
          for (let q = 0; q < nc && peek(10); q++) {
            const x = take(10);
            poles.push([x, take(20)]);
            if (peek(42)) weights.push(take(42));
          }
          // Puntos de paso (R2010): un 97 seguido de 330 era la cuenta de fuentes del camino
          const fit: P2[] = [];
          if (peek(97)) {
            const before = i;
            const nf = take(97);
            if (nf > 0 && !peek(11)) i = before;
            else {
              for (let q = 0; q < nf && peek(11); q++) {
                const x = take(11);
                fit.push([x, take(21)]);
              }
              for (const c of [12, 22, 13, 23]) take(c);
            }
          }
          const sh = poles.length >= 2 ? dxfSpline(poles, degree, knots, weights, periodic) : fit.length >= 2 ? ({ kind: "spline", points: fit, closed: periodic } as Shape) : undefined;
          if (sh) out.push(sh);
        } else break;
      }
    }
    sources += take(97);
    while (peek(330)) i++;
  }
  return { shapes: out, linked: associative && sources > 0 };
}

/** Claves de una forma para reconocer la misma dibujada dos veces (los bordes de un rayado sobre su contorno) */
function shapeKeys(sh: Shape): string[] {
  const k = (p: P2) => `${Math.round(p[0] * 1e4)},${Math.round(p[1] * 1e4)}`;
  const r = (v: number) => Math.round(v * 1e4);
  switch (sh.kind) {
    case "line":
      return [`L${k(sh.a)}|${k(sh.b)}`, `L${k(sh.b)}|${k(sh.a)}`];
    case "circle":
      return [`R${k(sh.c)}|${r(sh.r)}`];
    case "arc":
      return [`A${k(sh.c)}|${k(sh.a)}|${k(sh.b)}`, `R${k(sh.c)}|${r(len(sub(sh.a, sh.c)))}`];
    case "ellipse":
      return [`E${k(sh.c)}|${k(sh.major)}|${k(sh.minor)}|${sh.start ? k(sh.start) : ""}|${sh.end ? k(sh.end) : ""}`];
    case "bspline":
      return [`B${sh.poles.map(k).join(";")}`, `B${[...sh.poles].reverse().map(k).join(";")}`];
    case "spline":
      return [`S${sh.points.map(k).join(";")}`, `S${[...sh.points].reverse().map(k).join(";")}`];
    case "point":
      return [`P${k(sh.p)}`];
  }
}

/** Los bordes de rayado que no repiten algo ya dibujado (un arco sobre un círculo dibujado también se repite) */
function hatchExtra(drawn: Shape[], hatch: DxfShape[]): DxfShape[] {
  const keys = new Set<string>();
  for (const sh of drawn) {
    const ks = shapeKeys(sh);
    // Del arco dibujado vale el arco, no el círculo entero
    for (const key of sh.kind === "arc" ? ks.slice(0, 1) : ks) keys.add(key);
  }
  const out: DxfShape[] = [];
  for (const sh of hatch) {
    const ks = shapeKeys(sh);
    if (ks.some((key) => keys.has(key))) continue;
    for (const key of sh.kind === "arc" ? ks.slice(0, 1) : ks) keys.add(key);
    out.push(sh);
  }
  return out;
}

/**
 * Del plano propio de una entidad (OCS, normal 210/220/230) a la vista de
 * arriba del dibujo (algoritmo del eje arbitrario, y se deja caer la z): con
 * la normal hacia +Z no cambia nada, con −Z espeja x, inclinada aplasta.
 */
function ocsXf(nx: number, ny: number, nz: number, elevation = 0): Xf {
  const l = Math.hypot(nx, ny, nz);
  if (!(l > 0)) return [1, 0, 0, 1, 0, 0];
  const n = [nx / l, ny / l, nz / l];
  if (Math.abs(n[0]) < 1e-12 && Math.abs(n[1]) < 1e-12) return n[2] > 0 ? [1, 0, 0, 1, 0, 0] : [-1, 0, 0, 1, 0, 0];
  const cross = (a: number[], b: number[]) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const unit = (v: number[]) => {
    const k = Math.hypot(v[0], v[1], v[2]) || 1;
    return v.map((x) => x / k);
  };
  const ax = unit(Math.abs(n[0]) < 1 / 64 && Math.abs(n[1]) < 1 / 64 ? cross([0, 1, 0], n) : cross([0, 0, 1], n));
  const ay = unit(cross(n, ax));
  return [ax[0], ax[1], ay[0], ay[1], n[0] * elevation, n[1] * elevation];
}

/** Dónde se juntan las entidades leídas */
interface DxfSink {
  shapes: DxfShape[];
  hatch: DxfShape[];
  texts: DxfText[];
  inserts: DxfInsert[];
  dims: DxfDim[];
}
const newSink = (): DxfSink => ({ shapes: [], hatch: [], texts: [], inserts: [], dims: [] });

/** Lo que se hereda al leer: transformación, capa y tipo de línea del bloque, y si solo van textos */
interface DxfCtx {
  xf: Xf;
  depth: number;
  /** Capa del INSERT: lo que en el bloque está en la «0» va en ella */
  layer: string;
  /** Tipo de línea del INSERT (para BYBLOCK) */
  ltype: string;
  /** Solo los textos (las curvas de la copia ya están en el bloque) */
  textsOnly?: boolean;
  /** Bloques que se están leyendo (uno que se inserta a sí mismo no se repite sin fin) */
  stack: string[];
}

/**
 * Lee un DXF (de texto en cualquier codificación, o binario): las entidades
 * del espacio modelo (o del papel si el modelo está vacío) en mm según
 * $INSUNITS, con su capa, las de líneas de eje como construcción, los
 * bloques insertados (desarmados o, con `keepBlocks`, como bloques con sus
 * copias), los textos, los bordes de los rayados que no repiten algo
 * dibujado, las cotas lineales, alineadas, de radio y de diámetro, y lo 3D
 * visto desde arriba. Devuelve también lo que no se pudo leer, o un mensaje
 * si no es un DXF.
 */
export function parseDxf(input: string | Uint8Array, opts: { keepBlocks?: boolean } = {}): DxfResult | string {
  let pairs: [number, string][] | string;
  if (typeof input !== "string") {
    const head = new TextDecoder("windows-1252").decode(input.subarray(0, BINARY_SENTINEL.length));
    if (head === BINARY_SENTINEL) pairs = binaryPairs(input);
    else if (/^AC10\d\d/.test(head)) return tr("Es un DWG, no un DXF");
    else pairs = textPairs(decodeDxf(input));
  } else if (input.startsWith("AutoCAD Binary DXF")) return tr("DXF binario: abrirlo desde el archivo");
  else if (/^AC10\d\d/.test(input)) return tr("Es un DWG, no un DXF");
  else pairs = textPairs(input);
  if (typeof pairs === "string") return pairs;
  if (!pairs.some(([c, v]) => c === 0 && v === "SECTION")) return tr("No parece un DXF (no tiene secciones)");
  const section = (name: string) => pairs.findIndex(([c, v], i) => c === 2 && v === name && (pairs as [number, string][])[i - 1]?.[1] === "SECTION");
  // Unidades
  let unit = 1;
  const iu = pairs.findIndex(([c, v]) => c === 9 && v === "$INSUNITS");
  if (iu >= 0 && pairs[iu + 1]?.[0] === 70) unit = UNITS[Number(pairs[iu + 1][1])] ?? 1;
  // Capas: apagada (color negativo) o congelada → oculta; bloqueada; su tipo de línea
  const layerTable = new Map<string, { hidden: boolean; locked: boolean; ltype: string }>();
  const ts = section("TABLES");
  if (ts >= 0) {
    const { ents } = entitiesOf(pairs, ts + 1, "ENDSEC");
    for (const e of ents) {
      if (e.type !== "LAYER") continue;
      const get = (code: number) => e.data.find(([c]) => c === code)?.[1];
      const name = get(2);
      if (!name) continue;
      const flags = Number(get(70) ?? 0);
      layerTable.set(name, { hidden: Number(get(62) ?? 7) < 0 || (flags & 1) === 1, locked: (flags & 4) === 4, ltype: get(6) ?? "CONTINUOUS" });
    }
  }
  // Bloques: nombre → punto base, entidades y si es una referencia externa
  const blocks = new Map<string, { base: P2; ents: DxfEnt[]; xref: boolean }>();
  const bs = section("BLOCKS");
  if (bs >= 0) {
    for (let i = bs + 1; i < pairs.length; i++) {
      const [c, v] = pairs[i];
      if (c === 0 && v === "ENDSEC") break;
      if (c !== 0 || v !== "BLOCK") continue;
      let j = i + 1;
      let name = "";
      let flags = 0;
      const base: P2 = [0, 0];
      for (; j < pairs.length && pairs[j][0] !== 0; j++) {
        const [cc, vv] = pairs[j];
        if (cc === 2) name = vv;
        else if (cc === 70) flags = Number(vv);
        else if (cc === 10) base[0] = Number(vv);
        else if (cc === 20) base[1] = Number(vv);
      }
      const { ents, next } = entitiesOf(pairs, j, "ENDBLK");
      blocks.set(name, { base, ents, xref: (flags & 4) === 4 });
      i = next;
    }
  }
  const start = section("ENTITIES");
  if (start < 0) return tr("El DXF no tiene entidades");
  const { ents } = entitiesOf(pairs, start + 1, "ENDSEC");
  const skipped: Record<string, number> = {};
  const skip = (t: string) => (skipped[t] = (skipped[t] ?? 0) + 1);
  const layerOf = (name: string) => (name === "0" ? undefined : name);
  const SILENT = new Set(["VERTEX", "SEQEND", "VIEWPORT", "ATTDEF", "ENDBLK"]);
  const defs = new Map<string, DxfBlock>();
  const outBlocks: DxfBlock[] = [];

  const read = (list: DxfEnt[], ctx: DxfCtx, sink: DxfSink, paper?: DxfSink) => {
    const { xf } = ctx;
    for (let k = 0; k < list.length; k++) {
      const { type, data } = list[k];
      const str = (code: number) => data.find(([c]) => c === code)?.[1];
      const num = (code: number, d = 0) => {
        const f = str(code);
        return f !== undefined ? Number(f) : d;
      };
      const all = (code: number) => data.filter(([c]) => c === code).map(([, v]) => Number(v));
      // Invisible
      if (num(60) === 1) continue;
      // Espacio papel (presentaciones): aparte, por si el modelo está vacío
      const out = ctx.depth === 0 && num(67) === 1 && paper ? paper : sink;
      const own = str(8) ?? "0";
      const layerName = own === "0" && ctx.layer ? ctx.layer : own;
      let ltype = str(6) ?? "BYLAYER";
      if (/^BYLAYER$/i.test(ltype)) ltype = layerTable.get(layerName)?.ltype ?? "CONTINUOUS";
      else if (/^BYBLOCK$/i.test(ltype)) ltype = ctx.ltype || "CONTINUOUS";
      const meta = (): { layer?: string; construction?: boolean } => {
        const axis = AXIS_LINETYPE.test(ltype);
        // La capa CONSTRUCCION de un DXF exportado por la app: ya queda como construcción
        const layer = axis && layerName === "CONSTRUCCION" ? undefined : layerOf(layerName);
        return { ...(layer ? { layer } : {}), ...(axis ? { construction: true } : {}) };
      };
      // Su propio plano (OCS): normal y elevación
      const ocs: Xf = compose(xf, ocsXf(num(210, 0), num(220, 0), num(230, 1), num(38, num(30, 0))));
      const push = (sh: Shape, m: Xf, extra: Partial<DxfShape> = {}, to: DxfShape[] = out.shapes) => {
        const t = transformShape(sh, m);
        if (usable(t)) to.push({ ...t, ...meta(), ...extra } as DxfShape);
        else skip(type);
      };
      const text = (raw: string, at: P2, height: number, degrees: number, align: DxfText["align"], m: Xf) => {
        const clean = cleanText(raw, false).trim();
        if (!clean || !(height > 0)) return;
        const dir = linear(m, [Math.cos((degrees * Math.PI) / 180), Math.sin((degrees * Math.PI) / 180)]);
        const layer = layerOf(layerName);
        out.texts.push({ text: clean, at: apply(m, at), height: height * Math.sqrt(Math.abs(det(m))), degrees: (Math.atan2(dir[1], dir[0]) * 180) / Math.PI, align, ...(layer ? { layer } : {}) });
      };
      const isText = type === "TEXT" || type === "MTEXT" || type === "ATTRIB" || type === "INSERT";
      if (ctx.textsOnly && !isText) continue;
      switch (type) {
        case "LINE":
          push({ kind: "line", a: [num(10), num(20)], b: [num(11), num(21)] }, xf);
          break;
        case "XLINE":
        case "RAY": {
          const p: P2 = [num(10), num(20)];
          const d: P2 = [num(11, 1), num(21)];
          if (Math.hypot(d[0], d[1]) < 1e-12) skip(type);
          else push({ kind: "line", a: p, b: [p[0] + d[0], p[1] + d[1]] }, xf, { construction: true, infinite: true });
          break;
        }
        case "CIRCLE":
          push({ kind: "circle", c: [num(10), num(20)], r: num(40) }, ocs);
          break;
        case "ARC": {
          const c: P2 = [num(10), num(20)];
          const r = num(40);
          const [a0, a1] = [(num(50) * Math.PI) / 180, (num(51) * Math.PI) / 180];
          push({ kind: "arc", c, a: [c[0] + r * Math.cos(a0), c[1] + r * Math.sin(a0)], b: [c[0] + r * Math.cos(a1), c[1] + r * Math.sin(a1)] }, ocs);
          break;
        }
        case "POINT":
          push({ kind: "point", p: [num(10), num(20)] }, xf);
          break;
        case "LWPOLYLINE": {
          // Vértices en orden: 10, 20 y la curvatura (42) del tramo que sale de cada uno
          const verts: { p: P2; bulge: number }[] = [];
          for (const [c, v] of data) {
            if (c === 10) verts.push({ p: [Number(v), 0], bulge: 0 });
            else if (c === 20 && verts.length) verts[verts.length - 1].p[1] = Number(v);
            else if (c === 42 && verts.length) verts[verts.length - 1].bulge = Number(v);
          }
          for (const sh of polyline(verts, (num(70) & 1) === 1)) push(sh, ocs);
          break;
        }
        case "POLYLINE": {
          const flags = num(70);
          const verts: { p: P2; bulge: number }[] = [];
          const faces: number[][] = [];
          while (list[k + 1]?.type === "VERTEX") {
            const d = list[++k].data;
            const g = (code: number) => Number(d.find(([c]) => c === code)?.[1] ?? 0);
            const vf = g(70);
            // Polilínea suavizada con spline: los polos del marco no son parte de la curva
            if (vf & 16) continue;
            // Malla de caras: los vértices con caras (sin coordenadas propias) dan sus bordes
            if (flags & 64 && vf & 128 && !(vf & 64)) {
              faces.push([g(71), g(72), g(73), g(74)]);
              continue;
            }
            verts.push({ p: [g(10), g(20)], bulge: g(42) });
          }
          if (list[k + 1]?.type === "SEQEND") k++;
          if (flags & 16) {
            skip(tr("POLYLINE (malla)"));
            break;
          }
          if (flags & 64) {
            // Malla de caras vista desde arriba: cada borde visible una vez (índice negativo = borde oculto)
            const seen = new Set<string>();
            for (const f of faces) {
              const idx = f.filter((v) => v !== 0);
              for (let q = 0; q < idx.length; q++) {
                const [i0, i1] = [idx[q], idx[(q + 1) % idx.length]];
                if (i0 < 0) continue;
                const [a, b] = [Math.abs(i0) - 1, Math.abs(i1) - 1];
                const key = a < b ? `${a},${b}` : `${b},${a}`;
                if (seen.has(key) || !verts[a] || !verts[b]) continue;
                seen.add(key);
                push({ kind: "line", a: verts[a].p, b: verts[b].p }, xf);
              }
            }
            break;
          }
          // 3D (bit 8): en coordenadas del dibujo y sin curvaturas; 2D: en su plano
          const flat = (flags & 8) === 0;
          for (const sh of polyline(flat ? verts : verts.map((v) => ({ p: v.p, bulge: 0 })), (flags & 1) === 1)) push(sh, flat ? ocs : xf);
          break;
        }
        case "SOLID":
        case "TRACE":
        case "3DFACE": {
          // Contorno: SOLID y TRACE van 1-2-4-3; 3DFACE 1-2-3-4 con bordes ocultos por bits
          const p = [10, 11, 12, 13].map((c) => [num(c), num(c + 10)] as P2);
          const order = type === "3DFACE" ? [0, 1, 2, 3] : [0, 1, 3, 2];
          const hidden = type === "3DFACE" ? num(70) : 0;
          const m = type === "3DFACE" ? xf : ocs;
          for (let q = 0; q < 4; q++) {
            const [a, b] = [p[order[q]], p[order[(q + 1) % 4]]];
            if (hidden & (1 << q) || len(sub(a, b)) < 1e-12) continue;
            push({ kind: "line", a, b }, m);
          }
          break;
        }
        case "SPLINE": {
          const xs = all(10), ys = all(20);
          const poles: P2[] = xs.map((x, i) => [x, ys[i] ?? 0]);
          const fx = all(11), fy = all(21);
          const fit: P2[] = fx.map((x, i) => [x, fy[i] ?? 0]);
          const closed = (num(70) & 1) === 1;
          if (poles.length >= 2) {
            const sh = dxfSpline(poles, num(71, 3), all(40), all(41), closed);
            if (sh) push(sh, xf);
            else skip(type);
          } else if (fit.length >= 2) push({ kind: "spline", points: fit, closed }, xf);
          else skip(type);
          break;
        }
        case "ELLIPSE": {
          const c: P2 = [num(10), num(20)];
          const m3 = [num(11), num(21), num(31)];
          const ratio = num(40, 1);
          const [t0, t1] = [num(41, 0), num(42, 2 * Math.PI)];
          // En coordenadas del mundo; el semieje menor es normal × mayor (en 3D,
          // y se mira desde arriba): visto al revés, el parámetro gira al revés
          const n3 = [num(210, 0), num(220, 0), num(230, 1)];
          const nl = Math.hypot(n3[0], n3[1], n3[2]) || 1;
          const m: P2 = [m3[0], m3[1]];
          const minor: P2 = [((n3[1] * m3[2] - n3[2] * m3[1]) * ratio) / nl, ((n3[2] * m3[0] - n3[0] * m3[2]) * ratio) / nl];
          const down = m[0] * minor[1] - m[1] * minor[0] < 0;
          const at = (t: number): P2 => [c[0] + m[0] * Math.cos(t) + minor[0] * Math.sin(t), c[1] + m[1] * Math.cos(t) + minor[1] * Math.sin(t)];
          const full = Math.abs(t1 - t0 - 2 * Math.PI) < 1e-9 || Math.abs(t1 - t0) < 1e-12;
          // Los arcos van antihorarios: con −Z, de donde termina a donde empieza
          const ends = full ? {} : down ? { start: at(t1), end: at(t0) } : { start: at(t0), end: at(t1) };
          push({ kind: "ellipse", c, major: [c[0] + m[0], c[1] + m[1]], minor: [c[0] + minor[0], c[1] + minor[1]], ...ends }, xf);
          break;
        }
        case "HATCH": {
          // Los bordes de un rayado asociativo son otras entidades (ya dibujadas)
          const { shapes, linked } = hatchBoundaries(data);
          if (!linked) for (const sh of shapes) push(sh, ocs, {}, out.hatch);
          break;
        }
        case "TEXT":
        case "ATTRIB": {
          // Atributo invisible: no se muestra
          if (type === "ATTRIB" && num(70) & 1) break;
          const h = num(72);
          let v = type === "ATTRIB" ? num(74) : num(73);
          const hasSecond = data.some(([c]) => c === 11);
          let at: P2 = (h || v) && hasSecond ? [num(11), num(21)] : [num(10), num(20)];
          let degrees = num(50);
          let align: DxfText["align"] = h === 1 || h === 4 ? "center" : h === 2 ? "right" : "left";
          if (h === 4) v = 2;
          // Alineado o ajustado entre dos puntos: desde el primero, en la dirección del segundo
          if ((h === 3 || h === 5) && hasSecond) {
            at = [num(10), num(20)];
            degrees = (Math.atan2(num(21) - num(20), num(11) - num(10)) * 180) / Math.PI;
            align = "left";
          }
          const height = num(40, 2.5);
          // La línea base del sketch: arriba o al medio bajan
          const drop = v === 3 ? height : v === 2 ? height / 2 : 0;
          const r = (degrees * Math.PI) / 180;
          at = [at[0] + drop * Math.sin(r), at[1] - drop * Math.cos(r)];
          text(str(1) ?? "", at, height, degrees, align, ocs);
          break;
        }
        case "MTEXT": {
          const raw = data.filter(([c]) => c === 3).map(([, v]) => v).join("") + (str(1) ?? "");
          const lines = cleanText(raw, true).split("\n").map((l) => cleanText(l, false));
          const height = num(40, 2.5);
          const degrees = data.some(([c]) => c === 11) ? (Math.atan2(num(21), num(11)) * 180) / Math.PI : num(50);
          const attach = Math.min(9, Math.max(1, num(71, 1)));
          const [col, row] = [(attach - 1) % 3, Math.floor((attach - 1) / 3)];
          const spacing = height * (5 / 3) * num(44, 1);
          const n = lines.length;
          const first = row === 0 ? -height : row === 1 ? ((n - 1) * spacing + height) / 2 - height : (n - 1) * spacing;
          const r = (degrees * Math.PI) / 180;
          const [ux, uy] = [-Math.sin(r), Math.cos(r)];
          const align = (["left", "center", "right"] as const)[col];
          lines.forEach((line, q) => {
            const off = first - q * spacing;
            text(line, [num(10) + ux * off, num(20) + uy * off], height, degrees, align, xf);
          });
          break;
        }
        case "DIMENSION": {
          if (ctx.depth > 0) break;
          const kind = num(70) & 7;
          const P = (c: number): P2 => apply(xf, [num(c), num(c + 10)]);
          if (kind === 0) {
            const rot = ((num(50) % 180) + 180) % 180;
            if (Math.abs(rot) < 1e-6 || Math.abs(rot - 180) < 1e-6) out.dims.push({ kind: "horizontal", a: P(13), b: P(14) });
            else if (Math.abs(rot - 90) < 1e-6) out.dims.push({ kind: "vertical", a: P(13), b: P(14) });
            else skip(type);
          } else if (kind === 1) out.dims.push({ kind: "aligned", a: P(13), b: P(14) });
          else if (kind === 3) {
            const [a, b] = [P(15), P(10)];
            out.dims.push({ kind: "diameter", c: [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2], r: len(sub(a, b)) / 2 });
          } else if (kind === 4) {
            const [c, p] = [P(10), P(15)];
            out.dims.push({ kind: "radius", c, r: len(sub(p, c)) });
          } else skip(type);
          break;
        }
        case "INSERT": {
          // Los atributos que siguen: textos en su lugar
          if (num(66) === 1) {
            while (list[k + 1] && list[k + 1].type !== "SEQEND") {
              const next = list[++k];
              if (next.type === "ATTRIB") read([next], { ...ctx, layer: layerName }, sink, paper);
            }
            if (list[k + 1]?.type === "SEQEND") k++;
          }
          const name = str(2) ?? "";
          const b = blocks.get(name);
          if (!b || b.xref || ctx.depth > 16 || ctx.stack.includes(name)) {
            skip(type);
            break;
          }
          const [sx, sy, rot] = [num(41, 1), num(42, 1), (num(50) * Math.PI) / 180];
          const [cols, rows] = [Math.max(1, num(70, 1)), Math.max(1, num(71, 1))];
          const [dc, dr] = [num(44), num(45)];
          if (!Number.isFinite(sx * sy * rot) || sx === 0 || sy === 0 || cols * rows > 10000) {
            skip(type);
            break;
          }
          const [co, si] = [Math.cos(rot), Math.sin(rot)];
          const inner: DxfCtx = { ...ctx, depth: ctx.depth + 1, layer: layerName, ltype, stack: [...ctx.stack, name] };
          for (let i = 0; i < cols; i++)
            for (let j = 0; j < rows; j++) {
              // Lugar → giro → corrimiento de la fila/columna → escala → base del bloque al origen
              const place: Xf = [co, si, -si, co, num(10), num(20)];
              const local: Xf = [sx, 0, 0, sy, i * dc - sx * b.base[0], j * dr - sy * b.base[1]];
              const full = compose(ocs, compose(place, local));
              // Como bloque del sketch: copias sin deformar de bloques con nombre
              if (opts.keepBlocks && ctx.depth === 0 && !ctx.textsOnly && !name.startsWith("*")) {
                // Del bloque en mm (base en el origen) a la copia: full ∘ (base · 1/unidad)
                const m = compose(full, [1 / unit, 0, 0, 1 / unit, b.base[0], b.base[1]]);
                const def = similar(m) ? blockDef(name, ltype) : undefined;
                if (def) {
                  const s = Math.sqrt(Math.abs(det(m)));
                  const layer = layerOf(layerName);
                  out.inserts.push({ block: def.name, at: [m[4], m[5]], frame: [m[0] / s, m[2] / s, m[1] / s, m[3] / s], scale: s, ...(layer ? { layer } : {}) });
                  read(b.ents, { ...inner, xf: full, textsOnly: true }, out);
                  continue;
                }
              }
              read(b.ents, { ...inner, xf: full }, out);
            }
          break;
        }
        default:
          if (!SILENT.has(type)) skip(type);
      }
    }
  };

  /** El bloque como bloque del sketch (sus curvas en mm, base en el origen); nada si no tiene curvas */
  function blockDef(name: string, ltype: string): DxfBlock | undefined {
    const axis = AXIS_LINETYPE.test(ltype);
    const key = `${name}\u0000${axis ? 1 : 0}`;
    if (defs.has(key)) return defs.get(key)!.shapes.length ? defs.get(key) : undefined;
    const b = blocks.get(name)!;
    const sink = newSink();
    // Lo que no se lee del bloque se cuenta una vez (los textos van con cada copia)
    read(b.ents, { xf: [unit, 0, 0, unit, -unit * b.base[0], -unit * b.base[1]], depth: 1, layer: "", ltype, stack: [name] }, sink);
    const shapes = [...sink.shapes, ...hatchExtra(sink.shapes, sink.hatch)];
    // El mismo bloque insertado también con tipo de línea de eje: otro nombre
    const def: DxfBlock = { name: outBlocks.some((x) => x.name === name) ? `${name} (${tr("ejes")})` : name, shapes };
    defs.set(key, def);
    if (shapes.length) outBlocks.push(def);
    return shapes.length ? def : undefined;
  }

  const model = newSink();
  const paper = newSink();
  read(ents, { xf: [unit, 0, 0, unit, 0, 0], depth: 0, layer: "", ltype: "", stack: [] }, model, paper);
  const empty = (s: DxfSink) => !s.shapes.length && !s.hatch.length && !s.texts.length && !s.inserts.length;
  const sink = empty(model) && !empty(paper) ? paper : model;
  const shapes = [...sink.shapes, ...hatchExtra(sink.shapes, sink.hatch)];
  const blocksUsed = outBlocks.filter((b) => sink.inserts.some((i) => i.block === b.name));
  // Capas de lo que quedó (las de las copias y de lo que hay dentro de los bloques también)
  const names = new Set<string>();
  for (const x of [...shapes, ...sink.texts, ...sink.inserts, ...blocksUsed.flatMap((b) => b.shapes)]) if (x.layer) names.add(x.layer);
  const layers: DxfLayer[] = [...names].map((name) => {
    const l = layerTable.get(name);
    return { name, ...(l?.hidden ? { hidden: true } : {}), ...(l?.locked ? { locked: true } : {}) };
  });
  return { shapes, skipped, layers, texts: sink.texts, blocks: blocksUsed, inserts: sink.inserts, dims: sink.dims };
}

// ─── DXF al sketch ────────────────────────────────────────────────────────

/**
 * Agrega lo leído de un DXF: sus capas (una que ya existe con ese nombre se
 * reusa; las apagadas o bloqueadas quedan así), las formas, y los bloques
 * con sus copias (lo que en el bloque no tiene capa toma la de la copia).
 * Devuelve las entidades nuevas y la capa de cada nombre.
 */
export function addDxf(s: Sketch, r: DxfResult): { made: number[]; layers: Map<string, number> } {
  const layers = new Map<string, number>();
  for (const l of r.layers) {
    let layer = (s.layers ?? []).find((x) => x.name === l.name);
    if (!layer) {
      const id = addLayer(s, l.name);
      layer = s.layers!.find((x) => x.id === id)!;
      if (l.hidden) layer.hidden = true;
      if (l.locked) layer.locked = true;
    }
    layers.set(l.name, layer.id);
  }
  const made = addShapes(s, r.shapes, false, layers);
  const blockIds = new Map<string, number>();
  for (const b of r.blocks) {
    const def: Sketch = { points: [{ id: 0, x: 0, y: 0 }], entities: [], constraints: [], origin: 0, next_id: 1 };
    addShapes(def, b.shapes, false, layers);
    const taken = new Set((s.blocks ?? []).map((x) => x.name));
    let name = b.name;
    for (let k = 2; taken.has(name); k++) name = `${b.name} ${k}`;
    const id = Math.max(0, ...(s.blocks ?? []).map((x) => x.id)) + 1;
    s.blocks = [...(s.blocks ?? []), { id, name, points: def.points, entities: def.entities, constraints: [] }];
    blockIds.set(b.name, id);
  }
  for (const ins of r.inserts) {
    const id = blockIds.get(ins.block);
    if (id === undefined) continue;
    const t = insertBlock(s, id, ins.at, 0, ins.scale, { anchor: addPoint(s, ins.at), id: sketchId(s), frame: ins.frame });
    if (typeof t === "string") continue;
    const layer = ins.layer !== undefined ? layers.get(ins.layer) : undefined;
    if (layer !== undefined) for (const e of s.entities) if (t.entities.includes(e.id) && e.layer == null) e.layer = layer;
    made.push(...t.entities);
  }
  return { made, layers };
}

/** Los textos del DXF como textos del sketch (curvas de `font`, rehacibles), girados y en su capa */
export function addDxfTexts(s: Sketch, texts: DxfText[], font: TextFont, fontName: string, layers: Map<string, number>): number[] {
  const made: number[] = [];
  for (const t of texts) {
    const r = (t.degrees * Math.PI) / 180;
    const turned = Math.abs(t.degrees) > 1e-9;
    const frame: [number, number, number, number] = [Math.cos(r), -Math.sin(r), Math.sin(r), Math.cos(r)];
    const f = (p: P2) => applyFrame(frame, t.at, p);
    let contours: Contour[] = layoutText(font, t.text, t.height, t.at, t.align);
    if (turned) contours = contours.map((c) => ("closed" in c ? { closed: c.closed.map(f) } : { pieces: c.pieces.map((q) => (q.kind === "line" ? { kind: "line", a: f(q.a), b: f(q.b) } : { kind: "spline", points: q.points.map(f) })) }));
    if (!contours.length) continue;
    const style = { ...(t.align !== "left" ? { align: t.align } : {}), ...(turned ? { frame: frame.map((v) => +v.toFixed(12)) as typeof frame } : {}) };
    const added = addText(s, contours, t.at, { text: t.text, size: t.height, font: fontName, ...(Object.keys(style).length ? { style } : {}) });
    const layer = t.layer !== undefined ? layers.get(t.layer) : undefined;
    if (layer !== undefined) for (const e of s.entities) if (added.entities.includes(e.id)) e.layer = layer;
    made.push(...added.entities);
  }
  return made;
}

/**
 * Las cotas del DXF que caen sobre lo importado (`within`) como cotas del
 * sketch, con el valor que tiene el dibujo (no el texto de la cota, que
 * puede estar cambiado). Devuelve las agregadas.
 */
export function addDxfDims(s: Sketch, dims: DxfDim[], within: number[]): SketchConstraint[] {
  const mine = new Set(within);
  const ents = s.entities.filter((e) => mine.has(e.id));
  const ids = new Set(ents.flatMap((e) => geometryPoints(e.geometry)));
  const pts = s.points.filter((p) => ids.has(p.id));
  if (!pts.length) return [];
  const xs = pts.map((p) => p.x);
  const ys = pts.map((p) => p.y);
  const tol = Math.max(Math.max(Math.max(...xs) - Math.min(...xs), Math.max(...ys) - Math.min(...ys)) * 1e-6, 1e-6);
  const near = (q: P2) => {
    let best: (typeof pts)[number] | undefined;
    let bestD = tol;
    for (const p of pts) {
      const d = Math.hypot(p.x - q[0], p.y - q[1]);
      if (d <= bestD) [best, bestD] = [p, d];
    }
    return best;
  };
  const pos = (id: number) => s.points.find((p) => p.id === id)!;
  const out: SketchConstraint[] = [];
  const seen = new Set<string>();
  const put = (c: SketchConstraint, key: string) => {
    if (seen.has(key)) return;
    seen.add(key);
    out.push(c);
  };
  for (const d of dims) {
    if ("c" in d) {
      const e = ents.find((x) => {
        const g = x.geometry;
        if (g.type !== "circle" && g.type !== "arc") return false;
        const c = pos(g.center);
        const r = g.type === "circle" ? g.radius : Math.hypot(pos(g.start).x - c.x, pos(g.start).y - c.y);
        return Math.hypot(c.x - d.c[0], c.y - d.c[1]) <= tol && Math.abs(r - d.r) <= tol + 1e-6 * d.r;
      });
      if (!e) continue;
      const g = e.geometry as { type: "circle"; center: number; radius: number } | { type: "arc"; center: number; start: number };
      const c = pos(g.center);
      const r = g.type === "circle" ? g.radius : Math.hypot(pos(g.start).x - c.x, pos(g.start).y - c.y);
      put({ type: d.kind, entity: e.id, value: d.kind === "radius" ? r : 2 * r }, `r${e.id}`);
      continue;
    }
    const [pa, pb] = [near(d.a), near(d.b)];
    if (!pa || !pb || pa.id === pb.id) continue;
    if (d.kind === "aligned") {
      const v = Math.hypot(pb.x - pa.x, pb.y - pa.y);
      if (v > tol) put({ type: "distance", a: pa.id, b: pb.id, value: v }, `d${Math.min(pa.id, pb.id)},${Math.max(pa.id, pb.id)}`);
      continue;
    }
    // Con signo (de a hacia b): se ordenan para que dé positiva
    const k = d.kind === "horizontal" ? "x" : "y";
    const [a, b] = pa[k] <= pb[k] ? [pa, pb] : [pb, pa];
    const v = b[k] - a[k];
    if (v > tol) put({ type: d.kind === "horizontal" ? "horizontal_distance" : "vertical_distance", a: a.id, b: b.id, value: v }, `${k}${a.id},${b.id}`);
  }
  s.constraints.push(...out);
  return out;
}

/** Tramos de una polilínea: rectos o arcos según la curvatura (bulge = tan(ángulo/4)) */
function polyline(verts: { p: P2; bulge: number }[], closed: boolean): Shape[] {
  const out: Shape[] = [];
  const n = verts.length;
  for (let i = 0; i < (closed ? n : n - 1); i++) {
    const { p: a, bulge } = verts[i];
    const b = verts[(i + 1) % n].p;
    const c = len(sub(b, a));
    if (c < 1e-12) continue;
    if (Math.abs(bulge) < 1e-12) {
      out.push({ kind: "line", a, b });
      continue;
    }
    const mid: P2 = [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
    const nrm: P2 = [-(b[1] - a[1]) / c, (b[0] - a[0]) / c];
    const k = ((1 - bulge * bulge) / (4 * bulge)) * c;
    const center: P2 = [mid[0] + nrm[0] * k, mid[1] + nrm[1] * k];
    out.push(bulge > 0 ? { kind: "arc", c: center, a, b } : { kind: "arc", c: center, a: b, b: a });
  }
  return out;
}

// ─── Exportar ─────────────────────────────────────────────────────────────

const num = (v: number) => (Math.abs(v) < 1e-12 ? "0" : String(+v.toFixed(6)));

/**
 * DXF (R12, mm) del sketch: líneas, círculos y arcos como tales; lo demás,
 * polilíneas. Capas: las del sketch y CONSTRUCCION (con línea de eje, así al
 * volver a importarlo sigue siendo construcción). Los bloques van como
 * bloques y sus copias como INSERT.
 */
export function sketchToDxf(s: Sketch): string {
  const out: string[] = [];
  const pair = (code: number, value: string | number) => out.push(String(code), typeof value === "number" ? num(value) : value);
  // R12 solo admite nombres ASCII (letras, números, _ y -): sin acentos (ñ → n) y sin repetir
  const ascii = (name: string, fallback: string, taken: Set<string>) => {
    const base = name.normalize("NFD").replace(/[\u0300-\u036f]/g, "").replace(/[^A-Za-z0-9_-]+/g, "_").toUpperCase().slice(0, 31) || fallback;
    let out2 = base;
    for (let k = 2; taken.has(out2); k++) out2 = `${base}_${k}`;
    taken.add(out2);
    return out2;
  };
  const names = new Map<number, string>();
  const taken = new Set(["0", "CONSTRUCCION"]);
  for (const l of s.layers ?? []) names.set(l.id, ascii(l.name, "CAPA", taken));
  const layerName = (id?: number | null) => (id != null && names.get(id)) || "0";
  const hidden = new Set((s.layers ?? []).filter((l) => l.hidden).map((l) => names.get(l.id)!));
  const layers = [...taken];
  // Bloques usados por alguna copia
  const copies = (s.texts ?? []).filter((t) => t.block != null && (s.blocks ?? []).some((b) => b.id === t.block));
  const blockNames = new Map<number, string>();
  const takenBlocks = new Set<string>();
  for (const b of s.blocks ?? []) if (copies.some((t) => t.block === b.id)) blockNames.set(b.id, ascii(b.name, "BLOQUE", takenBlocks));
  const inCopy = new Set(copies.flatMap((t) => t.entities));

  /** Una entidad, con los puntos de `src` (el sketch o la definición de un bloque) */
  const entity = (e: SketchEntity, src: Sketch) => {
    const at = (id: number): P2 => {
      const p = src.points.find((q) => q.id === id)!;
      return [p.x, p.y];
    };
    const g = e.geometry;
    const layer = e.construction ? "CONSTRUCCION" : layerName(e.layer);
    const head = (type: string) => {
      pair(0, type);
      pair(8, layer);
    };
    if (g.type === "line") {
      const [a, b] = [at(g.start), at(g.end)];
      head("LINE");
      pair(10, a[0]);
      pair(20, a[1]);
      pair(11, b[0]);
      pair(21, b[1]);
    } else if (g.type === "circle") {
      const c = at(g.center);
      head("CIRCLE");
      pair(10, c[0]);
      pair(20, c[1]);
      pair(40, g.radius);
    } else if (g.type === "arc" && len(sub(at(g.start), at(g.end))) <= 1e-9 * Math.max(1, len(sub(at(g.start), at(g.center))))) {
      // Vuelta entera (inicio = fin): un ARC de 0° a 0° no se dibuja en ningún lado
      const [c, a] = [at(g.center), at(g.start)];
      head("CIRCLE");
      pair(10, c[0]);
      pair(20, c[1]);
      pair(40, len(sub(a, c)));
    } else if (g.type === "arc") {
      const [c, a, b] = [at(g.center), at(g.start), at(g.end)];
      head("ARC");
      pair(10, c[0]);
      pair(20, c[1]);
      pair(40, len(sub(a, c)));
      pair(50, (Math.atan2(a[1] - c[1], a[0] - c[0]) * 180) / Math.PI);
      pair(51, (Math.atan2(b[1] - c[1], b[0] - c[0]) * 180) / Math.PI);
    } else if (g.type === "point") {
      const p = at(g.point);
      head("POINT");
      pair(10, p[0]);
      pair(20, p[1]);
    } else {
      const pts = polylineOf(src, g);
      if (pts.length < 2) return;
      head("POLYLINE");
      pair(66, 1);
      pair(10, 0);
      pair(20, 0);
      pair(70, 0);
      for (const p of pts) {
        pair(0, "VERTEX");
        pair(8, layer);
        pair(10, p[0]);
        pair(20, p[1]);
      }
      pair(0, "SEQEND");
      pair(8, layer);
    }
  };

  pair(0, "SECTION");
  pair(2, "HEADER");
  pair(9, "$ACADVER");
  pair(1, "AC1009");
  pair(9, "$INSUNITS");
  pair(70, 4);
  pair(0, "ENDSEC");
  pair(0, "SECTION");
  pair(2, "TABLES");
  // Tipos de línea: continua y de eje (la de construcción)
  pair(0, "TABLE");
  pair(2, "LTYPE");
  pair(70, 2);
  for (const [name, text, dashes] of [
    ["CONTINUOUS", "Solid line", []],
    ["CENTER", "Center ____ _ ____ _", [31.75, -6.35, 6.35, -6.35]],
  ] as [string, string, number[]][]) {
    pair(0, "LTYPE");
    pair(2, name);
    pair(70, 0);
    pair(3, text);
    pair(72, 65);
    pair(73, dashes.length);
    pair(40, dashes.reduce((a, d) => a + Math.abs(d), 0));
    for (const d of dashes) pair(49, d);
  }
  pair(0, "ENDTAB");
  pair(0, "TABLE");
  pair(2, "LAYER");
  pair(70, layers.length);
  for (const l of layers) {
    pair(0, "LAYER");
    pair(2, l);
    pair(70, 0);
    // Color negativo: capa apagada (las ocultas del sketch)
    const color = l === "CONSTRUCCION" ? 8 : 7;
    pair(62, hidden.has(l) ? -color : color);
    pair(6, l === "CONSTRUCCION" ? "CENTER" : "CONTINUOUS");
  }
  pair(0, "ENDTAB");
  pair(0, "ENDSEC");
  if (blockNames.size) {
    pair(0, "SECTION");
    pair(2, "BLOCKS");
    for (const b of s.blocks ?? []) {
      const name = blockNames.get(b.id);
      if (!name) continue;
      pair(0, "BLOCK");
      pair(8, "0");
      pair(2, name);
      pair(70, 0);
      pair(10, 0);
      pair(20, 0);
      pair(3, name);
      const def = { points: b.points, entities: b.entities, constraints: b.constraints } as Sketch;
      for (const e of b.entities) entity(e, def);
      pair(0, "ENDBLK");
      pair(8, "0");
    }
    pair(0, "ENDSEC");
  }
  pair(0, "SECTION");
  pair(2, "ENTITIES");
  for (const e of s.entities) if (!inCopy.has(e.id)) entity(e, s);
  for (const t of copies) {
    const a = s.points.find((p) => p.id === t.anchor);
    if (!a) continue;
    // Marco por filas: giro o giro con reflejo (escala x negativa)
    const [m0, , m2, m3] = t.style?.frame ?? [1, 0, 0, 1];
    const flip = m0 * m3 - (t.style?.frame?.[1] ?? 0) * m2 < 0;
    const deg = (Math.atan2(flip ? -m2 : m2, flip ? -m0 : m0) * 180) / Math.PI;
    const size = t.size || 1;
    pair(0, "INSERT");
    pair(8, layerName(s.entities.find((e) => t.entities.includes(e.id))?.layer));
    pair(2, blockNames.get(t.block!)!);
    pair(10, a.x);
    pair(20, a.y);
    pair(41, flip ? -size : size);
    pair(42, size);
    pair(50, deg);
  }
  pair(0, "ENDSEC");
  pair(0, "EOF");
  return out.join("\n") + "\n";
}

/** SVG del sketch en mm (y hacia arriba), la construcción punteada */
export function sketchToSvg(s: Sketch): string {
  const polys = s.entities.filter((e) => e.geometry.type !== "point").map((e) => ({ e, pts: polylineOf(s, e.geometry) })).filter((x) => x.pts.length >= 2);
  const all = polys.flatMap((x) => x.pts);
  if (!all.length) all.push([0, 0]);
  const xs = all.map((p) => p[0]);
  const ys = all.map((p) => p[1]);
  const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  const m = Math.max(x1 - x0, y1 - y0, 1) * 0.05;
  const [w, h] = [x1 - x0 + 2 * m, y1 - y0 + 2 * m];
  const P = (p: P2) => `${num(p[0] - x0 + m)},${num(y1 + m - p[1])}`;
  const body = polys
    .map(({ e, pts }) => `<polyline points="${pts.map(P).join(" ")}" fill="none" stroke="${e.construction ? "#888" : "#000"}" stroke-width="0.25"${e.construction ? ' stroke-dasharray="2 1.5"' : ""}/>`)
    .join("\n  ");
  return `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" width="${num(w)}mm" height="${num(h)}mm" viewBox="0 0 ${num(w)} ${num(h)}">
  ${body}
</svg>
`;
}

// ─── SVG ──────────────────────────────────────────────────────────────────

/** mm por unidad de largo de SVG (CSS: 96 px por pulgada) */
const SVG_UNITS: Record<string, number> = { "": 25.4 / 96, px: 25.4 / 96, pt: 25.4 / 72, pc: 25.4 / 6, mm: 1, cm: 10, in: 25.4, q: 0.25 };

/** Atributos de una etiqueta: nombre → valor (sin entidades XML salvo las comunes) */
function svgAttrs(raw: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of raw.matchAll(/([\w:-]+)\s*=\s*("([^"]*)"|'([^']*)')/g)) {
    out[m[1]] = (m[3] ?? m[4] ?? "").replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
  }
  // Lo que viene en `style` manda sobre el atributo
  for (const decl of (out.style ?? "").split(";")) {
    const [k, v] = decl.split(":").map((x) => x?.trim());
    if (k && v) out[k] = v;
  }
  return out;
}

const svgNumbers = (text: string): number[] => (text.match(/[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/g) ?? []).map(Number);

/** Largo con unidad → mm; `per` = mm por unidad del usuario (para los números sin unidad) */
function svgLength(v: string | undefined, per: number): number | undefined {
  const m = v?.trim().match(/^([-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?)\s*([a-zA-Z%]*)$/);
  if (!m || m[2] === "%") return undefined;
  const unit = m[2].toLowerCase();
  if (!unit) return Number(m[1]) * per;
  const mm = SVG_UNITS[unit];
  return mm === undefined ? undefined : Number(m[1]) * mm;
}

/** `transform="…"` → matriz (en el orden en que se escriben: la primera es la de afuera) */
function svgTransform(text: string | undefined): Xf {
  let m: Xf = [1, 0, 0, 1, 0, 0];
  for (const t of (text ?? "").matchAll(/(matrix|translate|scale|rotate|skewX|skewY)\s*\(([^)]*)\)/g)) {
    const n = svgNumbers(t[2]);
    let k: Xf;
    switch (t[1]) {
      case "matrix":
        k = n.length >= 6 ? (n.slice(0, 6) as Xf) : [1, 0, 0, 1, 0, 0];
        break;
      case "translate":
        k = [1, 0, 0, 1, n[0] ?? 0, n[1] ?? 0];
        break;
      case "scale":
        k = [n[0] ?? 1, 0, 0, n[1] ?? n[0] ?? 1, 0, 0];
        break;
      case "rotate": {
        const a = ((n[0] ?? 0) * Math.PI) / 180;
        const [c, s] = [Math.cos(a), Math.sin(a)];
        const [cx, cy] = [n[1] ?? 0, n[2] ?? 0];
        k = compose(compose([1, 0, 0, 1, cx, cy], [c, s, -s, c, 0, 0]), [1, 0, 0, 1, -cx, -cy]);
        break;
      }
      case "skewX":
        k = [1, 0, Math.tan(((n[0] ?? 0) * Math.PI) / 180), 1, 0, 0];
        break;
      default:
        k = [1, Math.tan(((n[0] ?? 0) * Math.PI) / 180), 0, 1, 0, 0];
    }
    m = compose(m, k);
  }
  return m;
}

/**
 * Arco elíptico de SVG (de `p0` a `p1`) como forma: arco si es circular,
 * arco de elipse si no. Coordenadas de SVG (sin dar vuelta la y).
 */
function svgArc(p0: P2, rx: number, ry: number, phiDeg: number, large: boolean, sweep: boolean, p1: P2): Shape | undefined {
  if (len(sub(p1, p0)) === 0) return undefined;
  rx = Math.abs(rx);
  ry = Math.abs(ry);
  if (!(rx > 0) || !(ry > 0)) return { kind: "line", a: p0, b: p1 };
  const phi = (phiDeg * Math.PI) / 180;
  const [cp, sp] = [Math.cos(phi), Math.sin(phi)];
  // Centro (SVG 1.1, apéndice F.6.5)
  const dx = (p0[0] - p1[0]) / 2;
  const dy = (p0[1] - p1[1]) / 2;
  const x1 = cp * dx + sp * dy;
  const y1 = -sp * dx + cp * dy;
  const lambda = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
  if (lambda > 1) {
    rx *= Math.sqrt(lambda);
    ry *= Math.sqrt(lambda);
  }
  const num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
  const den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
  const k = (large === sweep ? -1 : 1) * Math.sqrt(Math.max(0, num / den));
  const cx1 = (k * rx * y1) / ry;
  const cy1 = (-k * ry * x1) / rx;
  const c: P2 = [cp * cx1 - sp * cy1 + (p0[0] + p1[0]) / 2, sp * cx1 + cp * cy1 + (p0[1] + p1[1]) / 2];
  // Con sweep el ángulo crece: de p0 a p1 en sentido positivo
  const [a, b] = sweep ? [p0, p1] : [p1, p0];
  if (Math.abs(rx - ry) <= 1e-9 * Math.max(rx, ry)) return { kind: "arc", c, a, b };
  const [u, v]: [P2, P2] = [[rx * cp, rx * sp], [-ry * sp, ry * cp]];
  const [major, minor] = rx >= ry ? [u, v] : [v, u];
  return { kind: "ellipse", c, major: [c[0] + major[0], c[1] + major[1]], minor: [c[0] + minor[0], c[1] + minor[1]], start: a, end: b };
}

/** Los tramos de un `d` de SVG (coordenadas de SVG) */
function svgPath(d: string): Shape[] {
  const out: Shape[] = [];
  const tokens = d.match(/[a-zA-Z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?/g) ?? [];
  let i = 0;
  let cmd = "";
  let cur: P2 = [0, 0];
  let start: P2 = [0, 0];
  let lastCtrl: P2 | undefined;
  let lastKind = "";
  const isNum = () => i < tokens.length && !/^[a-zA-Z]$/.test(tokens[i]);
  const n = () => Number(tokens[i++]);
  // Las banderas de los arcos pueden venir pegadas ("a1 1 0 01 2 3")
  const flag = () => {
    const t = tokens[i];
    if (t.length > 1 && /^[01]/.test(t)) {
      tokens[i] = t.slice(1);
      return t[0] === "1";
    }
    i++;
    return t === "1";
  };
  const line = (p: P2) => {
    if (len(sub(p, cur)) > 0) out.push({ kind: "line", a: cur, b: p });
    cur = p;
  };
  const bezier = (poles: P2[]) => {
    out.push({ kind: "bspline", poles, degree: poles.length - 1 });
    cur = poles[poles.length - 1];
  };
  while (i < tokens.length) {
    if (!isNum()) cmd = tokens[i++];
    const rel = cmd === cmd.toLowerCase();
    const C = cmd.toUpperCase();
    const pt = (): P2 => {
      const p: P2 = [n(), n()];
      return rel ? [cur[0] + p[0], cur[1] + p[1]] : p;
    };
    if (C === "Z") {
      line(start);
      lastKind = "Z";
      if (!isNum()) continue;
      break;
    }
    if (!isNum()) break;
    switch (C) {
      case "M":
        cur = start = pt();
        // Los pares que siguen a un M son L
        cmd = rel ? "l" : "L";
        break;
      case "L":
        line(pt());
        break;
      case "H":
        line([rel ? cur[0] + n() : n(), cur[1]]);
        break;
      case "V":
        line([cur[0], rel ? cur[1] + n() : n()]);
        break;
      case "C": {
        const [c1, c2, p] = [pt(), pt(), pt()];
        const from = cur;
        bezier([from, c1, c2, p]);
        lastCtrl = c2;
        break;
      }
      case "S": {
        const c1: P2 = lastKind === "C" || lastKind === "S" ? [2 * cur[0] - lastCtrl![0], 2 * cur[1] - lastCtrl![1]] : cur;
        const [c2, p] = [pt(), pt()];
        bezier([cur, c1, c2, p]);
        lastCtrl = c2;
        break;
      }
      case "Q": {
        const [c1, p] = [pt(), pt()];
        bezier([cur, c1, p]);
        lastCtrl = c1;
        break;
      }
      case "T": {
        const c1: P2 = lastKind === "Q" || lastKind === "T" ? [2 * cur[0] - lastCtrl![0], 2 * cur[1] - lastCtrl![1]] : cur;
        const p = pt();
        bezier([cur, c1, p]);
        lastCtrl = c1;
        break;
      }
      case "A": {
        const [rx, ry, phi] = [n(), n(), n()];
        const [large, sweep] = [flag(), flag()];
        const p = pt();
        const sh = svgArc(cur, rx, ry, phi, large, sweep, p);
        if (sh) out.push(sh);
        cur = p;
        break;
      }
      default:
        return out;
    }
    lastKind = C;
  }
  return out;
}

/** Elementos que no se dibujan (y lo que tienen adentro) */
const SVG_HIDDEN = new Set(["defs", "clipPath", "mask", "symbol", "marker", "pattern", "linearGradient", "radialGradient", "filter", "metadata", "title", "desc", "style", "script"]);

/**
 * Formas de un SVG, en mm y con la y hacia arriba (el abajo-izquierda del
 * dibujo queda donde estaba el arriba-izquierda, corrido): trazados con
 * rectas, curvas de Bézier (B-splines con sus polos) y arcos; rectángulos
 * (con esquinas redondeadas), círculos, elipses, líneas, polilíneas y
 * polígonos, con sus transformaciones y las de sus grupos. El tamaño sale de
 * width/height y viewBox (sin unidades: 96 por pulgada). Texto, imágenes y
 * `use` se cuentan como salteados.
 */
export function parseSvg(text: string): { shapes: Shape[]; skipped: Record<string, number> } | string {
  if (!/<svg[\s>]/i.test(text)) return tr("No parece un SVG");
  const body = text.replace(/<!--[\s\S]*?-->/g, "").replace(/<!\[CDATA\[[\s\S]*?\]\]>/g, "");
  const shapes: Shape[] = [];
  const skipped: Record<string, number> = {};
  // Pila de transformaciones de los grupos abiertos (y si están ocultos)
  const stack: { tag: string; m: Xf; hidden: boolean }[] = [];
  let root: Xf | undefined;
  for (const tag of body.matchAll(/<(\/?)([\w:-]+)([^>]*?)(\/?)>/g)) {
    const [, closing, rawName, rawAttrs, selfClose] = tag;
    const name = rawName.replace(/^svg:/, "");
    if (name.startsWith("?") || name.startsWith("!")) continue;
    if (closing) {
      const k = stack.map((x) => x.tag).lastIndexOf(name);
      if (k >= 0) stack.length = k;
      continue;
    }
    const a = svgAttrs(rawAttrs);
    const parent = stack[stack.length - 1];
    const hidden = (parent?.hidden ?? false) || SVG_HIDDEN.has(name) || a.display === "none" || a.visibility === "hidden";
    let m = compose(parent?.m ?? [1, 0, 0, 1, 0, 0], svgTransform(a.transform));
    if (name === "svg" && !root) {
      // Unidades de usuario → mm, y la y hacia arriba
      const vb = svgNumbers(a.viewBox ?? "");
      const [vw, vh] = vb.length >= 4 ? [vb[2], vb[3]] : [undefined, undefined];
      const w = svgLength(a.width, SVG_UNITS.px);
      const h = svgLength(a.height, SVG_UNITS.px);
      const sx = vw && w ? w / vw : vw && h && vh ? h / vh : SVG_UNITS.px;
      const sy = vh && h ? h / vh : sx;
      const [ox, oy] = vb.length >= 4 ? [vb[0], vb[1]] : [0, 0];
      const height = vh ?? (h !== undefined ? h / SVG_UNITS.px : 0);
      root = [sx, 0, 0, -sy, -ox * sx, (oy + height) * sy];
      m = root;
    }
    if (!selfClose && !["path", "line", "rect", "circle", "ellipse", "polyline", "polygon", "image", "use"].includes(name)) stack.push({ tag: name, m, hidden });
    if (hidden) continue;
    const num = (k: string) => {
      const v = svgNumbers(a[k] ?? "")[0];
      return Number.isFinite(v) ? v : 0;
    };
    const local: Shape[] = [];
    switch (name) {
      case "path":
        local.push(...svgPath(a.d ?? ""));
        break;
      case "line":
        local.push({ kind: "line", a: [num("x1"), num("y1")], b: [num("x2"), num("y2")] });
        break;
      case "polyline":
      case "polygon": {
        const v = svgNumbers(a.points ?? "");
        const pts: P2[] = [];
        for (let k = 0; k + 1 < v.length; k += 2) pts.push([v[k], v[k + 1]]);
        if (name === "polygon" && pts.length > 2) pts.push(pts[0]);
        for (let k = 1; k < pts.length; k++) local.push({ kind: "line", a: pts[k - 1], b: pts[k] });
        break;
      }
      case "rect": {
        const [x, y, w, h] = [num("x"), num("y"), num("width"), num("height")];
        if (!(w > 0 && h > 0)) break;
        let rx = a.rx !== undefined ? num("rx") : a.ry !== undefined ? num("ry") : 0;
        let ry = a.ry !== undefined ? num("ry") : rx;
        rx = Math.min(Math.max(0, rx), w / 2);
        ry = Math.min(Math.max(0, ry), h / 2);
        if (rx > 0 && ry > 0) {
          const d = `M${x + rx},${y} H${x + w - rx} A${rx},${ry} 0 0 1 ${x + w},${y + ry} V${y + h - ry} A${rx},${ry} 0 0 1 ${x + w - rx},${y + h} H${x + rx} A${rx},${ry} 0 0 1 ${x},${y + h - ry} V${y + ry} A${rx},${ry} 0 0 1 ${x + rx},${y} Z`;
          local.push(...svgPath(d));
        } else local.push(...svgPath(`M${x},${y} H${x + w} V${y + h} H${x} Z`));
        break;
      }
      case "circle":
        if (num("r") > 0) local.push({ kind: "circle", c: [num("cx"), num("cy")], r: num("r") });
        break;
      case "ellipse": {
        const [cx, cy, rx, ry] = [num("cx"), num("cy"), num("rx"), num("ry")];
        if (rx > 0 && ry > 0) local.push(rx === ry ? { kind: "circle", c: [cx, cy], r: rx } : { kind: "ellipse", c: [cx, cy], major: rx >= ry ? [cx + rx, cy] : [cx, cy + ry], minor: rx >= ry ? [cx, cy + ry] : [cx + rx, cy] });
        break;
      }
      case "text":
      case "image":
      case "use":
      case "foreignObject":
        skipped[name] = (skipped[name] ?? 0) + 1;
        break;
    }
    for (const sh of local) {
      const t = transformShape(sh, m);
      if (usable(t)) shapes.push(t);
    }
  }
  if (!shapes.length && !Object.keys(skipped).length) return tr("El SVG no tiene trazados, líneas ni formas");
  return { shapes, skipped };
}
