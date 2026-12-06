// Diseño CAD paramétrico (backend: apps/desktop/src/cad.rs y libs/cad).
//
// El documento es una lista de operaciones con sus recetas. Se edita acá, se
// manda entero al backend y vuelve el resultado del recálculo. Deshacer y
// rehacer guardan copias del documento: son chicas (sin sólidos adentro).
//
// Coordenadas del documento: mm, Z arriba. El visor recibe la malla del
// sólido ya en Y arriba y en las unidades de la escena.

import { batch, createSignal } from "solid-js";
import { t as tr, tx } from "./i18n.ts";
import { invoke } from "@tauri-apps/api/core";
import type { Snap } from "./sketchSnap";
import type { Contour } from "./sketchText";
import type { PlanetaryPlan } from "./planetary";
import { breaks, ellipseArcPolyline, makeBSpline, sample, type BSpline } from "./sketchCurves.ts";
import { clipFormulas, pasteFormulas, swapTabHistory, tabFeature, type ClipFormulas, type TabHistory } from "./designTabs.ts";

export type P2 = [number, number];
export type P3 = [number, number, number];

// ─── Documento (mismo JSON que cad_model) ─────────────────────────────────

export interface Plane {
  origin: P3;
  normal: P3;
  x_dir: P3;
}

/** Origen de una cara: operación que la creó y qué parte ("fin", "lado:7", "+z"…) */
export interface FaceTag {
  feature: number;
  name: string;
}

export interface FaceRef {
  point: P3;
  normal: P3;
  /** Orígenes de la cara: se busca por ellos antes que por posición */
  tags?: FaceTag[];
}

export interface EdgeRef {
  point: P3;
  direction: P3;
  /** Orígenes de las dos caras que separa la arista */
  sides?: FaceTag[][];
}

export type PlaneSpec =
  | { type: "xy" }
  | { type: "xz" }
  | { type: "yz" }
  | { type: "face"; face: FaceRef }
  | { type: "custom"; plane: Plane }
  /** Un plano de referencia del historial */
  | { type: "reference"; feature: number }
  /** Un plano de un sistema de coordenadas: el perpendicular a `normal` */
  | { type: "frame"; feature: number; normal: FrameAxis };

/** Eje de un sistema de coordenadas */
export type FrameAxis = "x" | "y" | "z";

export type AxisSpec =
  | { type: "x" }
  | { type: "y" }
  | { type: "z" }
  | { type: "sketch_line"; sketch: number; line: number }
  | { type: "edge"; edge: EdgeRef }
  | { type: "custom"; origin: P3; direction: P3 }
  /** Un eje de referencia del historial */
  | { type: "reference"; feature: number }
  /** Un eje de un sistema de coordenadas */
  | { type: "frame"; feature: number; axis: FrameAxis };

/** Punto: coordenadas, centro de una arista, sobre una arista recta o de referencia */
export type PointSpec =
  | { type: "at"; point: P3 }
  | { type: "center"; edge: EdgeRef }
  | { type: "on_edge"; edge: EdgeRef; at: number }
  | { type: "reference"; feature: number }
  /** Un extremo de una arista (vértice del sólido): el final con `end` */
  | { type: "edge_end"; edge: EdgeRef; end?: boolean }
  /** Tomado del escaneo; `point` es lo último ajustado */
  | { type: "scan"; fit: ScanFit; point: P3 }
  /** Por clics: el tipo sale de lo elegido (vértice, medio o centro de una arista, cruce...) */
  | { type: "picked"; refs: RefPick[] };

/** Qué mide una cota (entre puntos con nombre; lo del escaneo lo completa la app) */
export type DimensionKind =
  | { type: "distance"; a: PointSpec; b: PointSpec; axis?: "x" | "y" | "z" | null }
  | { type: "angle"; a: PointSpec; vertex: PointSpec; b: PointSpec }
  | { type: "surface"; points: PointSpec[]; path?: P3[] }
  | { type: "diameter"; at: PointSpec; fit?: unknown }
  | { type: "thickness"; at: PointSpec; span?: [P3, P3] | null };

/** Cómo se arma una curva de referencia (usable como camino) */
export type CurveDef =
  /** Aristas del sólido y curvas del historial encadenadas */
  | { type: "composite"; edges: EdgeRef[]; curves: number[] }
  /** Curvas de un sketch (vacío = todas) proyectadas sobre caras a lo largo de la normal del sketch */
  | { type: "projected"; sketch: number; entities: number[]; faces: FaceRef[] }
  /** Donde se cruzan unas caras con otras */
  | { type: "intersection"; a: FaceRef[]; b: FaceRef[] }
  /** Spline por los puntos (cerrada con `closed`) */
  | { type: "points"; points: PointSpec[]; closed: boolean }
  /** Camino más corto sobre la piel del escaneo entre los puntos tocados (`points`: lo último trazado, mm) */
  | { type: "scan_path"; seeds: ScanSeed[]; closed: boolean; points?: P3[] }
  /** Curvas de un sketch llevadas a la piel del escaneo a lo largo de la normal del sketch (con `flip`, desde el otro lado) */
  | { type: "scan_projected"; sketch: number; entities: number[]; flip: boolean; offset: number };

/** Dónde se hizo clic sobre el escaneo (lo guarda la app; ver `ScanFit`) */
export interface ScanSeed {
  triangle: number;
  bary: [number, number, number];
  at: P3;
  topology: number;
}

/** Algo del modelo elegido con un clic para armar un plano, un eje o un punto de referencia */
export type RefPick =
  | { type: "plane"; plane: PlaneSpec }
  | { type: "face"; face: FaceRef }
  | { type: "edge"; edge: EdgeRef }
  | { type: "point"; point: PointSpec }
  | { type: "axis"; axis: AxisSpec };

/** Dónde se hizo clic sobre el escaneo (sigue al escaneo si se mueve o se rehace) */
export interface ScanSeed {
  triangle: number;
  bary: [number, number, number];
  at: P3;
  topology: number;
}

/** Referencia tomada del escaneo: el backend la vuelve a ajustar en cada recálculo */
export type ScanFit =
  | { type: "zone"; seed: ScanSeed }
  | { type: "points"; seeds: [ScanSeed, ScanSeed, ScanSeed] }
  | { type: "cylinder"; seed: ScanSeed }
  | { type: "point"; seed: ScanSeed }
  /** La normal de la piel en el punto (eje para apoyar piezas) */
  | { type: "normal"; seed: ScanSeed }
  /** Plano para dibujar sobre la piel en el punto: el de la zona plana o el tangente («Sketch aquí») */
  | { type: "surface"; seed: ScanSeed };

export type PlaneDef =
  | { type: "offset"; base: PlaneSpec; distance: number }
  | { type: "angle"; base: PlaneSpec; axis: AxisSpec; angle: number }
  | { type: "midplane"; a: PlaneSpec; b: PlaneSpec }
  | { type: "three_points"; points: [PointSpec, PointSpec, PointSpec] }
  | { type: "scan"; fit: ScanFit; plane: Plane }
  /** Por clics: el tipo sale de lo elegido; `offset` lo corre, `angle` lo gira alrededor de la línea elegida */
  | { type: "picked"; refs: RefPick[]; offset?: number; angle?: number; flip?: boolean };

export type AxisDef =
  | { type: "two_points"; a: PointSpec; b: PointSpec }
  | { type: "edge"; edge: EdgeRef }
  | { type: "face"; face: FaceRef }
  | { type: "planes"; a: PlaneSpec; b: PlaneSpec }
  | { type: "scan"; fit: ScanFit; origin: P3; direction: P3 }
  | { type: "picked"; refs: RefPick[] };

/** Geometría de referencia calculada; `how`: en las de clics, qué se dedujo de lo elegido */
export type RefView = { id: number; how?: string } & (
  | { kind: "plane"; plane: Plane }
  | { kind: "axis"; origin: P3; dir: P3 }
  | { kind: "point"; point: P3 }
  | { kind: "curve"; points: P3[] }
  /** Varias curvas (sketch 3D o envuelto): una polilínea por arista */
  | { kind: "curves"; lines: P3[][] }
  /** Sistema de coordenadas: origen y ejes unitarios */
  | { kind: "frame"; origin: P3; x: P3; y: P3; z: P3 }
  /** Cota: el valor (mm o °), lo que se dibuja y dónde va el número */
  | { kind: "dimension"; value: number; unit: string; lines: P3[][]; label: P3 }
);

// ─── Sketch 3D ─────────────────────────────────────────────────────────────

export interface Point3d {
  id: number;
  x: number;
  y: number;
  z: number;
}

export type Geometry3d =
  | { type: "line"; start: number; end: number }
  /** Arco por tres puntos */
  | { type: "arc"; start: number; mid: number; end: number }
  | { type: "spline"; points: number[] }
  | { type: "point"; point: number };

export interface Entity3d {
  id: number;
  construction?: boolean;
  geometry: Geometry3d;
}

export type WorldAxis = "x" | "y" | "z";

export type Constraint3d =
  | { type: "coincident"; a: number; b: number }
  | { type: "fixed"; point: number; at: P3 }
  | { type: "attach"; point: number; target: PointSpec }
  | { type: "on_plane"; point: number; plane: PlaneSpec; offset?: number }
  | { type: "along_axis"; line: number; axis: WorldAxis }
  | { type: "parallel"; a: number; b: number }
  | { type: "perpendicular"; a: number; b: number }
  | { type: "equal"; a: number; b: number }
  | { type: "tangent"; a: number; b: number }
  | { type: "midpoint"; point: number; line: number }
  | { type: "length"; line: number; value: number }
  | { type: "distance"; a: number; b: number; value: number }
  | { type: "angle"; a: number; b: number; degrees: number };

export interface Sketch3d {
  points: Point3d[];
  entities: Entity3d[];
  constraints: Constraint3d[];
  next_id: number;
}

export interface Report3d {
  status: "well_constrained" | "under_constrained" | "over_constrained" | "failed";
  dof: number;
  residual: number;
  conflicting: number[];
  missing?: number[];
  free_points: number[];
  free_entities: number[];
}

export interface Sketch3dView {
  id: number;
  sketch: Sketch3d;
  report: Report3d;
}

/** Unir funde con lo que toca (o crea pieza si no toca nada); `new` siempre crea pieza aparte */
export type BendRelief = "rectangle" | "obround" | "none";
export type CornerRelief = "round" | "square" | "none";
export type BodyOp = "join" | "cut" | "intersect" | "new";

export type RegionSelection = { type: "all" } | { type: "points"; points: P2[] };

export type Extent =
  | { type: "blind"; distance: number }
  | { type: "symmetric"; distance: number }
  | { type: "through_all" }
  /** `offset`: se queda a esa distancia antes de la cara (negativo, la pasa) */
  | { type: "up_to_face"; face: FaceRef; offset?: number }
  /** `distance` hacia la normal y `second` hacia atrás */
  | { type: "two_sides"; distance: number; second: number }
  /** Hasta la primera cara del sólido que encuentra */
  | { type: "up_to_next" }
  /** Hasta la piel del escaneo (aunque sea curva), dejando `offset` mm de separación */
  | { type: "up_to_scan"; offset: number }
  /** Hasta un punto (un vértice): lo que avanza el punto sobre la dirección */
  | { type: "up_to_vertex"; point: PointSpec };

export type SweepOrient = "follow" | "frenet" | "fixed";
/** Redondeo de cara: lo decide la geometría, canto convexo (saca) o rincón cóncavo (agrega) */
export type BlendSide = "auto" | "convex" | "concave";

/** Camino: entidades de un sketch (vacío = todas) o una curva del historial */
export type SweepPathSpec = { type: "sketch"; sketch: number; entities: number[] } | { type: "curve"; feature: number };

/** Cómo se reparte el giro de una revolución: todo a un lado, mitad a cada lado o `second` grados hacia atrás */
export type RevolveExtent =
  | { type: "one" }
  | { type: "symmetric" }
  | { type: "two_angles"; second: number }
  /** Hasta una cara (plana o curva), a menos de 350° del perfil */
  | { type: "up_to_face"; face: FaceRef };

/** Movimiento de piezas enteras (mover, girar, de un punto a otro) */
export type Motion =
  | { type: "translate"; vector: P3 }
  | { type: "rotate"; axis: AxisSpec; angle: number }
  | { type: "points"; from: PointSpec; to: PointSpec }
  /** Una cara plana apoyada en un plano (normal contra normal; `flip`, a favor) */
  | {
      type: "align";
      face: FaceRef;
      to: PlaneSpec;
      flip: boolean;
      /** Separación a lo largo de la normal (mm; 0 = en contacto) */
      offset?: number;
      /** Centrado: [punto de la pieza, punto del destino] */
      center?: [PointSpec, PointSpec] | null;
    };

export interface SketchPoint {
  id: number;
  x: number;
  y: number;
}

export type Geometry =
  | { type: "line"; start: number; end: number }
  | { type: "circle"; center: number; radius: number }
  | { type: "arc"; center: number; start: number; end: number }
  /**
   * Manijas opcionales (abierta): dirección de salida y de llegada, en el
   * sentido de avance; `handles`: `[i, h]` da la dirección en `points[i]`
   */
  | { type: "spline"; points: number[]; closed: boolean; start_handle?: number; end_handle?: number; handles?: [number, number][] }
  /** Punto suelto: no forma perfiles */
  | { type: "point"; point: number }
  /** Elipse: extremos de los semiejes (a 90°) */
  | { type: "ellipse"; center: number; major: number; minor: number }
  /** Arco de elipse antihorario de `start` a `end` (el solver los deja sobre la elipse) */
  | { type: "ellipse_arc"; center: number; major: number; minor: number; start: number; end: number }
  /**
   * B-spline por polos: abierta pasa por el primero y el último; cerrada es
   * periódica. Con `weights`, racional (cónicas); `knots` vacío = uniforme
   */
  | { type: "bspline"; poles: number[]; degree: number; closed?: boolean; weights?: number[]; knots?: number[] }
  /** De una versión más nueva: no se dibuja ni forma perfiles */
  | { type: "unknown" };

export interface SketchEntity {
  id: number;
  construction?: boolean;
  /** Línea infinita (de construcción): se dibuja de punta a punta de la vista */
  infinite?: boolean;
  /** Línea central: eje de revolución y de los diámetros, tomado sin elegirlo */
  axis?: boolean;
  /** Capa (`Sketch.layers`) */
  layer?: number | null;
  geometry: Geometry;
}

export type SketchConstraint =
  | { type: "coincident"; a: number; b: number }
  | { type: "fixed"; point: number; x: number; y: number }
  | { type: "horizontal"; line: number }
  | { type: "vertical"; line: number }
  | { type: "horizontal_points"; a: number; b: number }
  | { type: "vertical_points"; a: number; b: number }
  | { type: "parallel"; a: number; b: number }
  | { type: "collinear"; a: number; b: number }
  | { type: "perpendicular"; a: number; b: number }
  | { type: "equal"; a: number; b: number }
  | { type: "tangent"; a: number; b: number }
  | { type: "concentric"; a: number; b: number }
  | { type: "point_on_line"; point: number; line: number }
  | { type: "point_on_circle"; point: number; circle: number }
  | { type: "midpoint"; point: number; line: number }
  | { type: "symmetric"; a: number; b: number; line: number }
  | { type: "equal_offset"; a1: number; a2: number; b1: number; b2: number }
  | { type: "equal_rotation"; center: number; a1: number; a2: number; b1: number; b2: number }
  | ({ type: "distance"; a: number; b: number; value: number } & Dim)
  | ({ type: "horizontal_distance"; a: number; b: number; value: number } & Dim)
  | ({ type: "vertical_distance"; a: number; b: number; value: number } & Dim)
  | ({ type: "length"; line: number; value: number } & Dim)
  | ({ type: "radius"; entity: number; value: number } & Dim)
  | ({ type: "diameter"; entity: number; value: number } & Dim)
  /**
   * De `a` (la referencia) a `b` (la que gira): + antihorario, − horario; con
   * `supplementary`, hasta `b` invertida (180° − el ángulo). Arcos y curvas:
   * su tangente en el extremo `a_end`/`b_end`; elipses: su eje mayor
   */
  | ({ type: "angle"; a: number; b: number; degrees: number; supplementary?: boolean; a_end?: AngleEnd; b_end?: AngleEnd } & Dim)
  /** Distancia de un punto a la recta de una línea (entre paralelas: un extremo de una y la otra) */
  | ({ type: "point_line_distance"; point: number; line: number; value: number } & Dim)
  /** Cota simétrica respecto de un eje: el doble de la distancia (diámetro en perfiles de revolución) */
  | ({ type: "axis_diameter"; point: number; line: number; value: number } & Dim)
  | ({ type: "arc_length"; arc: number; value: number } & Dim)
  /** Largo total de una cadena de líneas, arcos y círculos */
  | ({ type: "curve_length"; entities: number[]; value: number } & Dim)
  /**
   * Distancia mínima (o máxima con `max`) entre un círculo o arco y otro, un
   * punto o una línea (`a` y `b`: ids de punto o de entidad)
   */
  | ({ type: "circle_distance"; a: number; b: number; max?: boolean; value: number } & Dim)
  /**
   * Equidistante: cada par `[original, copia]` queda a `value` (línea y su
   * paralela, círculos/arcos por diferencia de radios, o un punto y el arco
   * alrededor de él). Una sola cota para toda la equidistante
   */
  | ({ type: "offset"; pairs: [number, number][]; value: number } & Dim)
  /** Mismo centro y mismo radio */
  | { type: "coradial"; a: number; b: number }
  /** Dos entidades del mismo tipo simétricas respecto de una línea */
  | { type: "symmetric_entities"; a: number; b: number; line: number }
  /** Punto sobre cualquier curva (también elipse y spline) */
  | { type: "point_on_curve"; point: number; curve: number }
  /** Punto en la intersección de dos curvas */
  | { type: "intersection"; point: number; a: number; b: number }
  /** Entidad bloqueada entera (puntos y radio) */
  | { type: "lock"; entity: number }
  /** Continuidad de curvatura (G2) en el extremo común; una de las dos es una spline por polos */
  | { type: "curvature"; a: number; b: number }
  /** De una versión más nueva: no restringe (queda en su lugar) */
  | { type: "unknown" }
  /** Perforación: el punto va donde la curva de la operación `curve` cruza el plano (`at` lo pone el historial) */
  | { type: "pierce"; point: number; curve: number; at: P2 };

/** Lo común a las cotas: de referencia (no restringe) y opciones de cómo se ven */
export interface Dim {
  reference?: boolean;
  opts?: DimOpts;
}

export interface DimOpts {
  /** No se edita por error ni la cambia transformar */
  locked?: boolean;
  /** Lugar del texto respecto del que le toca (mm del plano) */
  offset?: [number, number];
  /** Cota de ordenadas: el valor junto al punto medido */
  ordinate?: boolean;
}

export interface Sketch {
  points: SketchPoint[];
  entities: SketchEntity[];
  constraints: SketchConstraint[];
  next_id?: number;
  /** Punto origen, fijo en (0, 0): no se borra */
  origin?: number;
  /** Textos insertados como curvas: se mueven en bloque con su ancla y se pueden rehacer */
  texts?: SketchText[];
  /** Entidades ligadas al modelo: siguen a su fuente proyectada (para el solver, fijas) */
  uses?: SketchUse[];
  /** Dirección horizontal del sketch: la de este eje o arista proyectada al plano */
  x_axis?: AxisSpec | null;
  /** Normal invertida (se mira y se extruye desde el otro lado) */
  flip_normal?: boolean;
  /** Capas: ocultar o bloquear por grupo (solo al editar) */
  layers?: SketchLayer[];
  /** Bloques: dibujos con su origen que se insertan varias veces (cada copia es un `SketchText` con `block`) */
  blocks?: SketchBlock[];
  /** Imágenes de calco (solo se ven al dibujar) */
  images?: SketchImage[];
  /** Patrones que se pueden volver a editar (lib/sketchPatterns.ts) */
  patterns?: SketchPatternRecord[];
}

/** Cómo se armó un patrón del sketch (para rehacerlo) */
export type PatternSpec =
  | { kind: "linear"; count: number; offset: P2; rows: number; offset2: P2 }
  | { kind: "circular"; count: number; center: number; span: number; rotate: boolean }
  | { kind: "curve"; count: number; path: number; rotate: boolean }
  | { kind: "table"; offsets: P2[] };

/**
 * Un patrón anotado: `source` lo repetido, `owned` todo lo que armó (copias y
 * guías), `copies` las entidades de cada copia (en el orden del original) y
 * `skip` las copias omitidas (quedan de construcción)
 */
export interface SketchPatternRecord {
  id: number;
  spec: PatternSpec;
  source: number[];
  owned: number[];
  copies: number[][];
  skip: number[];
}

export interface SketchLayer {
  id: number;
  name: string;
  hidden?: boolean;
  locked?: boolean;
}

/** Definición de un bloque: un sketch chico con su origen (punto 0 en (0, 0)) */
export interface SketchBlock {
  id: number;
  name: string;
  points: SketchPoint[];
  entities: SketchEntity[];
  constraints: SketchConstraint[];
}

/** Imagen de referencia: esquina de abajo a la izquierda en `at`, tamaño en mm, giro en grados alrededor de `at` */
export interface SketchImage {
  id: number;
  name: string;
  /** URL de datos (data:image/...) */
  data: string;
  at: P2;
  width: number;
  height: number;
  angle?: number;
  opacity?: number;
}

/** Entidad ligada: a una arista del sólido (`edge`) o a otra fuente */
export interface SketchUse {
  edge?: EdgeRef;
  source?: UseSource;
  entity: number;
}

export type UseSource =
  /** Una de las curvas donde el plano del sketch corta el sólido */
  | { type: "section" }
  /** Una de las curvas del contorno del sólido visto desde la normal del plano */
  | { type: "silhouette" }
  /** Una entidad de un sketch anterior */
  | { type: "sketch"; feature: number; entity: number };

/** Curva del modelo llevada al plano del sketch (arcos antihorario) */
export type Projected =
  | { kind: "point"; at: P2 }
  | { kind: "line"; start: P2; end: P2 }
  | { kind: "circle"; center: P2; radius: number }
  | { kind: "arc"; center: P2; start: P2; end: P2 }
  | { kind: "ellipse"; center: P2; major: P2; minor: P2 }
  | { kind: "spline"; points: P2[]; closed: boolean; handles?: [P2, P2] };

/** Arista del sólido proyectada al plano de un sketch, con su referencia */
export type ProjectedEdge = Projected & { ref: EdgeRef };

/**
 * Agrega curvas proyectadas al sketch, cada una ligada con `link(i)`. Los
 * extremos que caen en el mismo lugar comparten punto. Devuelve las entidades.
 */
export function addProjected(s: Sketch, curves: Projected[], link: (i: number) => Omit<SketchUse, "entity">): number[] {
  const made: { id: number; p: P2 }[] = [];
  const pt = (p: P2, share = true): number => {
    const tol = 1e-6 * Math.max(1, Math.hypot(p[0], p[1]));
    const old = share ? made.find((m) => Math.hypot(m.p[0] - p[0], m.p[1] - p[1]) <= tol) : undefined;
    if (old) return old.id;
    const id = addPoint(s, p);
    if (share) made.push({ id, p });
    return id;
  };
  const ids = curves.map((c, i) => {
    const g: Geometry =
      c.kind === "point"
        ? { type: "point", point: pt(c.at) }
        : c.kind === "line"
          ? { type: "line", start: pt(c.start), end: pt(c.end) }
          : c.kind === "circle"
            ? { type: "circle", center: pt(c.center, false), radius: c.radius }
            : c.kind === "arc"
              ? { type: "arc", center: pt(c.center, false), start: pt(c.start), end: pt(c.end) }
              : c.kind === "ellipse"
                ? { type: "ellipse", center: pt(c.center, false), major: pt(c.major, false), minor: pt(c.minor, false) }
                : {
                    type: "spline",
                    points: c.points.map((q, k) => pt(q, !c.closed && (k === 0 || k === c.points.length - 1))),
                    closed: c.closed,
                    ...(c.handles ? { start_handle: pt(c.handles[0], false), end_handle: pt(c.handles[1], false) } : {}),
                  };
    const entity = addEntity(s, g);
    s.uses = [...(s.uses ?? []), { ...link(i), entity }];
    return entity;
  });
  return ids;
}

/** Quita el vínculo de esas entidades: quedan donde están, propias y editables */
export function breakLinks(s: Sketch, entities: number[]): number {
  const before = s.uses?.length ?? 0;
  s.uses = (s.uses ?? []).filter((u) => !entities.includes(u.entity));
  if (s.uses.length === 0) delete s.uses;
  return before - (s.uses?.length ?? 0);
}

/**
 * Repara una entidad ligada cuya referencia se perdió o cambió de forma: toma
 * la forma de `c` (proyectada desde la referencia nueva) y su vínculo pasa a
 * ser `link`. De la misma clase, se mueven sus puntos; si no, la geometría
 * cambia en el lugar (mismo id; los extremos siguen siendo los mismos puntos,
 * así lo unido a ellos sigue unido) y las relaciones que nombran a la entidad
 * quedan afuera. Devuelve cuántas relaciones se quitaron (undefined si la
 * entidad no está).
 */
export function relinkProjected(s: Sketch, entity: number, c: Projected, link: Omit<SketchUse, "entity">): number | undefined {
  const e = s.entities.find((x) => x.id === entity);
  if (!e) return undefined;
  const pos = new Map(s.points.map((p) => [p.id, p]));
  const at = (id: number): P2 | undefined => {
    const p = pos.get(id);
    return p ? [p.x, p.y] : undefined;
  };
  const set = (id: number, q: P2) => {
    const p = pos.get(id);
    if (p) [p.x, p.y] = q;
  };
  const d2 = (a: P2 | undefined, b: P2) => (a ? (a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2 : Infinity);
  const g = e.geometry;
  let dropped = 0;
  if (g.type === "point" && c.kind === "point") set(g.point, c.at);
  else if (g.type === "line" && c.kind === "line") {
    const [s0, e0] = [at(g.start), at(g.end)];
    const keep = d2(s0, c.start) + d2(e0, c.end) <= d2(s0, c.end) + d2(e0, c.start);
    set(g.start, keep ? c.start : c.end);
    set(g.end, keep ? c.end : c.start);
  } else if (g.type === "circle" && c.kind === "circle") {
    set(g.center, c.center);
    g.radius = c.radius;
  } else if (g.type === "arc" && c.kind === "arc") {
    set(g.center, c.center);
    set(g.start, c.start);
    set(g.end, c.end);
  } else if (g.type === "ellipse" && c.kind === "ellipse") {
    // Del mismo lado que estaban (la elipse es igual con el semieje dado vuelta)
    const near = (q: number, p: P2): P2 => {
      const flip: P2 = [2 * c.center[0] - p[0], 2 * c.center[1] - p[1]];
      return d2(at(q), p) > d2(at(q), flip) ? flip : p;
    };
    set(g.center, c.center);
    set(g.major, near(g.major, c.major));
    set(g.minor, near(g.minor, c.minor));
  } else {
    // Otra clase (o una spline, que puede traer otra cantidad de puntos): se
    // rehace con los extremos de antes en los extremos nuevos más cercanos
    const oldEnds: number[] =
      g.type === "line" || g.type === "arc" || g.type === "ellipse_arc"
        ? [g.start, g.end]
        : g.type === "spline" && !g.closed && g.points.length > 1
          ? [g.points[0], g.points[g.points.length - 1]]
          : g.type === "bspline" && !g.closed && g.poles.length > 1
            ? [g.poles[0], g.poles[g.poles.length - 1]]
            : g.type === "point"
              ? [g.point]
              : [];
    const newEnds: P2[] =
      c.kind === "line" || c.kind === "arc"
        ? [c.start, c.end]
        : c.kind === "spline" && !c.closed && c.points.length > 1
          ? [c.points[0], c.points[c.points.length - 1]]
          : c.kind === "point"
            ? [c.at]
            : [];
    // Pares extremo nuevo ↔ punto viejo, del más cercano al más lejano
    const pairs = newEnds.flatMap((q, k) => oldEnds.map((id) => ({ k, id, d: d2(at(id), q) }))).sort((a, b) => a.d - b.d);
    const reuse = new Map<number, number>();
    for (const p of pairs) if (!reuse.has(p.k) && ![...reuse.values()].includes(p.id)) reuse.set(p.k, p.id);
    const end = (k: number, q: P2) => {
      const id = reuse.get(k);
      if (id === undefined) return addPoint(s, q);
      set(id, q);
      return id;
    };
    const fresh = (q: P2) => addPoint(s, q);
    const last = (n: number) => n - 1;
    e.geometry =
      c.kind === "point"
        ? { type: "point", point: end(0, c.at) }
        : c.kind === "line"
          ? { type: "line", start: end(0, c.start), end: end(1, c.end) }
          : c.kind === "circle"
            ? { type: "circle", center: fresh(c.center), radius: c.radius }
            : c.kind === "arc"
              ? { type: "arc", center: fresh(c.center), start: end(0, c.start), end: end(1, c.end) }
              : c.kind === "ellipse"
                ? { type: "ellipse", center: fresh(c.center), major: fresh(c.major), minor: fresh(c.minor) }
                : {
                    type: "spline",
                    points: c.points.map((q, k) => (c.closed ? fresh(q) : k === 0 ? end(0, q) : k === last(c.points.length) ? end(1, q) : fresh(q))),
                    closed: c.closed,
                    ...(c.handles ? { start_handle: fresh(c.handles[0]), end_handle: fresh(c.handles[1]) } : {}),
                  };
    // Lo que nombraba a la entidad vieja no tiene por qué servir con la nueva
    const before = s.constraints.length;
    s.constraints = s.constraints.filter((x) => !constraintMentions(x, [entity]));
    dropped = before - s.constraints.length;
    const now = new Set(geometryPoints(e.geometry));
    for (const p of geometryPoints(g)) if (!now.has(p)) removeLoosePoint(s, p);
  }
  s.uses = [...(s.uses ?? []).filter((u) => u.entity !== entity), { ...link, entity }];
  return dropped;
}

/** Texto del sketch: el ancla es el comienzo de la línea base */
export interface SketchText {
  id: number;
  text: string;
  size: number;
  font: string;
  anchor: number;
  entities: number[];
  points: number[];
  style?: TextStyle;
  /** Copia de un bloque (`Sketch.blocks`) en vez de un texto: se rehace desde él */
  block?: number | null;
}

/** Negrita, cursiva, alineación respecto del ancla y curva que siguen las letras */
export interface TextStyle {
  bold?: boolean;
  italic?: boolean;
  align?: "left" | "center" | "right";
  path?: number;
  /** Giro o reflejo que recibió (matriz 2×2 por filas, respecto del ancla): al rehacerlo se aplica igual */
  frame?: [number, number, number, number];
}

export type PrimitiveShape =
  /**
   * `centered`: centrada en X e Y sobre el origen (las cajas viejas van desde la
   * esquina); `centered_z`: también en Z (el centro de la caja en el origen)
   */
  | { type: "box"; dx: number; dy: number; dz: number; centered?: boolean; centered_z?: boolean }
  | { type: "cylinder"; radius: number; height: number }
  | { type: "cone"; r1: number; r2: number; height: number }
  | { type: "sphere"; radius: number }
  | { type: "torus"; major: number; minor: number }
  /** Tornillo métrico: largo bajo la cabeza (el total en el avellanado) */
  | { type: "bolt"; size: string; length: number; head?: BoltHead; modeled?: boolean }
  | { type: "nut"; size: string; modeled?: boolean }
  | { type: "washer"; size: string }
  | ({ type: "gear" } & GearPart)
  /** Pieza de la biblioteca maker (motor, perfil, placa, imán…) */
  | ({ type: "library" } & LibraryPart);

/** Qué se arma de una pieza de la biblioteca: ella, sus agujeros o sus soportes */
export type LibraryRole = "part" | "holes" | "mounts";

/** Pieza de la biblioteca maker en un diseño */
export interface LibraryPart {
  item: string;
  variant?: string;
  /** Largo de las que se cortan a medida (perfiles, varillas, tornillos) */
  length?: number;
  role?: LibraryRole;
  /** Agujeros: hasta dónde entran en el material (0 = lo de la pieza) */
  depth?: number;
  /** Agujeros y bolsillos: holgura extra en el diámetro */
  clearance?: number;
  /** Placas: alto de los postes */
  lift?: number;
  /** Ladrillos: medidas y encaje propios (mandan sobre la variante) */
  brick?: { system: unknown; fit: unknown };
}

export type LibraryCategory = "motors" | "profiles" | "boards" | "magnets" | "fasteners" | "motion" | "modules" | "bricks";

/** Una pieza del catálogo de la biblioteca */
export interface CatalogItem {
  id: string;
  category: LibraryCategory;
  name: string;
  description: string;
  variants: { id: string; label: string }[];
  length?: { default: number; min: number; max: number };
  holes: boolean;
  mounts: boolean;
  color: string;
}

export type GearKind = "external" | "internal" | "rack" | "bevel" | "worm" | "pulley" | "sprocket";

/** Forma del diente: evolvente, cicloidal, o la correa (poleas) / cadena (piñones) */
export type ToothForm =
  | "involute"
  | "cycloidal"
  | "gt2_2mm"
  | "gt2_3mm"
  | "gt2_5mm"
  | "htd_3m"
  | "htd_5m"
  | "mxl"
  | "xl"
  | "t2_5"
  | "t5"
  | "chain_25"
  | "chain_35"
  | "chain_40"
  | "chain_50"
  | "chain_06b"
  | "chain_08b"
  | "chain_10b";

/** Una forma de diente para elegir */
export interface ToothFormInfo {
  form: ToothForm;
  name: string;
  family: "gear" | "belt" | "chain";
  pitch: number | null;
  /** Ancho por defecto (mm) */
  width: number;
}

/** Correa o cadena para dos ruedas: dientes (o eslabones) y los centros exactos */
export interface DriveLength {
  count: number;
  center_distance: number;
  length: number;
  notes: string[];
}

export interface GearSpec {
  kind: GearKind;
  /** Módulo normal (mm) */
  module: number;
  teeth: number;
  /** Ángulo de presión normal (°) */
  pressure_angle: number;
  helix_angle: number;
  /** Corrección de perfil x */
  shift: number;
  backlash: number;
  addendum: number;
  dedendum: number;
  root_fillet: number;
  /** Cónico: semiángulo del cono primitivo y ángulo entre los ejes del par (°) */
  cone_angle: number;
  shaft_angle: number;
  /** Cónico espiral: ángulo de espiral (°; + mano derecha, − izquierda; 0: recto). El segundo del par toma el contrario */
  spiral_angle: number;
  /** Forma del diente (evolvente, cicloidal, o la correa / cadena de una polea / un piñón) */
  form: ToothForm;
  /** Cicloidal: radio de los círculos generadores (× módulo); igual en los dos del par */
  cycloid_circle: number;
  /** Sin fin: diámetro primitivo (0: 10·módulo), mano izquierda; «dientes» son las entradas */
  worm_diameter: number;
  left_hand: boolean;
}

/** Engrane de evolvente (`PrimitiveShape` «gear»): eje Z, cara de abajo en Z=0 */
export interface GearPart {
  spec: GearSpec;
  width: number;
  bore: number;
  hub_diameter: number;
  hub_length: number;
  keyway: boolean;
  /** Corona: diámetro exterior; cremallera: alto del cuerpo */
  outer: number;
  hole_count: number;
  hole_diameter: number;
  hole_circle: number;
  /** Rayos en vez de agujeros: cantidad, ancho de cada uno y grosor del aro bajo el pie */
  spokes?: number;
  spoke_width?: number;
  rim?: number;
  /** Prisionero: Ø del agujero radial en el cubo (0: sin él) */
  set_screw?: number;
  print_clearance: number;
  /** La holgura de impresión sale de la impresora del diseño (ajuste justo) y se ignora la de arriba */
  auto_clearance?: boolean;
  /** Polea: diámetro de las dos bridas que guían la correa (mm; 0: sin bridas) */
  flange?: number;
  /** Doble helicoidal (espina de pescado), con un canal central opcional */
  herringbone?: boolean;
  groove?: number;
  /** El módulo de la receta es el transversal, no el normal (con hélice) */
  transverse_module?: boolean;
  /** Cónico: caras de atrás y de adelante cónicas (perpendiculares al cono primitivo), no planas */
  cone_ends?: boolean;
  /** Rueda de sin fin: distancia entre centros (la pone el engrane enlazado) */
  throat?: number;
  /** Engranar con otro engrane anterior */
  link?: GearLink | null;
}

/** Engrane coordinado con otro: módulo y ángulo del otro, distancia entre centros y fase */
export interface GearLink {
  feature: number;
  /** Dirección de este engrane visto desde el otro (°, desde su X) */
  angle: number;
  /** Corrimiento axial (mm) */
  offset: number;
  /** Distancia entre centros pedida: ajusta la corrección de perfil */
  distance?: number | null;
  /** Con una cremallera como fuente: posición del piñón a lo largo de ella, desde su centro (mm) */
  along?: number;
}

/** Engrane calculado (para engranar otros con él) */
export interface GearAxis {
  feature: number;
  part: GearPart;
  origin: P3;
  z: P3;
  x: P3;
  pitch_radius: number;
  /** Distancia al engrane con el que engrana (0: ninguno) */
  center_distance: number;
}

/** Material con sus límites de fatiga (MPa) para la resistencia de los engranes */
export interface GearMaterial {
  id: string;
  name: string;
  e_modulus: number;
  poisson: number;
  sigma_f_lim: number;
  sigma_h_lim: number;
}

export interface GearStrengthInput {
  /** Par en el primer engrane (N·mm) */
  torque: number;
  rpm: number;
  /** Factor de aplicación K_A */
  service: number;
  material_a: string;
  material_b: string;
  /** Factor de impresión de cada uno (multiplica sus límites) */
  factor_a: number;
  factor_b: number;
}

export interface GearBending {
  y_f: number;
  y_s: number;
  s_fn: number;
  h_fe: number;
  rho_f: number;
  sigma_f: number;
  allowable: number;
  safety: number;
}

export interface GearStrength {
  tangential_force: number;
  speed: number;
  dynamic: number;
  contact_ratio: number;
  bending_a: GearBending | null;
  bending_b: GearBending | null;
  sigma_h: number;
  allowable_h: number;
  safety_h: number;
  notes: string[];
}

export interface GearInfo {
  pitch_diameter: number;
  base_diameter: number;
  tip_diameter: number;
  root_diameter: number;
  module_t: number;
  pressure_angle_t: number;
  min_teeth: number;
  warnings: string[];
  /** Cota sobre dientes y sobre bolas (0: no aplica) */
  span_teeth: number;
  span: number;
  pin_diameter: number;
  over_pins: number;
  error: string | null;
}

export const defaultGear = (kind: GearKind = "external"): GearPart => ({
  spec: { kind, module: 2, teeth: kind === "rack" ? 6 : kind === "worm" ? 1 : 20, pressure_angle: 20, helix_angle: 0, shift: 0, backlash: 0, addendum: 1, dedendum: 1.25, root_fillet: 0.25, cone_angle: 45, shaft_angle: 90, spiral_angle: 0, form: "involute", cycloid_circle: 1.5, worm_diameter: 0, left_hand: false },
  width: kind === "bevel" ? 6 : kind === "worm" ? 40 : 10,
  bore: kind === "external" || kind === "bevel" || kind === "worm" ? 8 : 0,
  hub_diameter: 0,
  hub_length: 0,
  keyway: false,
  outer: kind === "internal" ? 100 : kind === "rack" ? 8 : 0,
  hole_count: 0,
  hole_diameter: 0,
  hole_circle: 0,
  spokes: 0,
  spoke_width: 0,
  rim: 0,
  set_screw: 0,
  print_clearance: 0,
  herringbone: false,
  groove: 0,
});

/** Hexagonal (ISO 4017), Allen (ISO 4762) o avellanada Allen (ISO 10642) */
export type BoltHead = "hex" | "socket" | "countersunk";

export const BOLT_HEADS: { value: BoltHead; label: string }[] = [
  { value: "socket", get label() { return tr("Allen (ISO 4762)"); } },
  { value: "hex", get label() { return tr("Hexagonal (ISO 4017)"); } },
  { value: "countersunk", get label() { return tr("Avellanada (ISO 10642)"); } },
];

/** Largos normales de tornillos (mm) */
export const BOLT_LENGTHS = [3, 4, 5, 6, 8, 10, 12, 16, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 80, 90, 100, 110, 120];

/** Dónde apoyar una pieza estándar en el borde de un agujero (`cad_edge_seat`) */
export interface Seat {
  origin: P3;
  z: P3;
  x: P3;
  diameter: number;
  size: string;
  /** Material atravesado al lado del agujero */
  depth?: number | null;
}

export type PatternKind =
  /** Con `second`, también en una segunda dirección (grilla) */
  | { type: "linear"; direction: P3; count: number; spacing: number; second?: { direction: P3; count: number; spacing: number } | null }
  /** Con `rings`, también en anillos más lejos del eje (una corona de agujeros) */
  | { type: "circular"; axis: AxisSpec; count: number; angle: number; rings?: { count: number; spacing: number } | null }
  /** Copias repartidas de punta a punta de un camino */
  | { type: "curve"; path: { type: "sketch"; sketch: number; entities: number[] } | { type: "curve"; feature: number }; count: number }
  /** Espiral plana: cada copia gira `angle`° y se aleja `step` mm del eje */
  | { type: "spiral"; axis: AxisSpec; count: number; angle: number; step: number }
  /** Grilla `count_u` × `count_v` sobre una cara curva, cada copia apoyada en su normal */
  | { type: "surface"; face: FaceRef; count_u: number; count_v: number }
  /** Eslabones a `spacing` mm sobre un camino, girando con su tangente; `count` 0 llena el camino */
  | { type: "chain"; path: { type: "sketch"; sketch: number; entities: number[] } | { type: "curve"; feature: number }; spacing: number; count: number }
  /** Copias trasladadas según una tabla de desplazamientos (mm) */
  | { type: "table"; offsets: P3[] }
  /** Copias en grilla (cuadrada o hexagonal) que llenan regiones de un sketch */
  | { type: "fill"; sketch: number; regions: RegionSelection; spacing: number; hex: boolean; margin: number }
  /** Una copia en cada punto suelto de un sketch (o en `points`), desde el punto más cercano al original */
  | { type: "points"; sketch: number; points: number[] }
  /** Una copia en cada punto de referencia (P1, P2… sobre la piel), desde el más cercano al original */
  | { type: "at_points"; points: PointSpec[] };

/** Con qué se parte: un plano u otra pieza (una superficie curva, por ejemplo) */
export type SplitTool = { type: "plane"; plane: PlaneSpec } | { type: "part"; part: PartId };

export type FeatureKind =
  | { type: "sketch"; plane: PlaneSpec; offset: number; sketch: Sketch }
  /** Sketch 3D: curvas en el espacio (caminos de barrido) */
  | { type: "sketch3d"; sketch: Sketch3d }
  /** Sketch envuelto sobre una cara (se dibuja en el plano tangente en su centro) */
  | { type: "surface_sketch"; face: FaceRef; sketch: Sketch }
  | {
      type: "extrude";
      sketch: number;
      regions: RegionSelection;
      extent: Extent;
      reverse: boolean;
      op: BodyOp;
      /** Desmolde de las paredes (grados; positivo = se angosta) */
      draft?: number;
      /** Extrusión delgada: espesor de la pared */
      thin?: number | null;
      /** Dirección propia (un eje, una arista o una línea) en vez de la normal del plano */
      direction?: AxisSpec | null;
      /** Arranca a esta distancia del plano del sketch */
      start?: number;
    }
  /** `thin`: revolución delgada, una pared de ese espesor siguiendo el contorno */
  | { type: "revolve"; sketch: number; regions: RegionSelection; axis: AxisSpec; angle: number; op: BodyOp; extent?: RevolveExtent; thin?: number | null }
  /** `link`: tornillo o tuerca puesto en otra rosca (el marco de arriba no se usa) */
  /** `on`: apoyada en un eje (la normal de la piel): `origin[0]` = giro (°), `origin[2]` = separación a lo largo del eje */
  | { type: "primitive"; shape: PrimitiveShape; origin: P3; z: P3; x: P3; op: BodyOp; link?: ThreadLink | null; on?: AxisSpec | null }
  /** Con `radius2`, variable de `radius` al comienzo de cada arista a `radius2` al final */
  /** `points`: radios en el medio de cada arista (`at`, fracción del largo de 0 a 1) */
  | { type: "fillet"; edges: EdgeRef[]; radius: number; radius2?: number | null; points?: { at: number; radius: number }[] }
  /** Con `second`, asimétrico: otra distancia o un ángulo (`distance` va sobre una cara; `flip`, la otra) */
  | { type: "chamfer"; edges: EdgeRef[]; distance: number; second?: ChamferSecond | null }
  /** `overrides`: caras con su propio espesor */
  | { type: "shell"; faces: FaceRef[]; thickness: number; overrides?: { face: FaceRef; thickness: number }[] }
  /** Saca caras y cierra el hueco extendiendo las vecinas */
  | { type: "delete_face"; faces: FaceRef[] }
  | { type: "draft"; faces: FaceRef[]; neutral: PlaneSpec; angle: number }
  /** `skip`: copias que no se hacen (1 es la primera copia) */
  /** Con `vary`, la copia k crece `scale` % por copia (en todas las direcciones o solo a lo largo de `axis`) */
  | { type: "pattern"; features: number[]; pattern: PatternKind; skip?: number[]; vary?: { scale: number; axis?: P3 | null } | null }
  /** `op` "new": con todo el cuerpo, cada reflejo queda como pieza aparte */
  | { type: "mirror"; features: number[]; plane: PlaneSpec; op?: BodyOp }
  /** Mueve o gira piezas enteras (vacío = todas); `copy` deja las originales y agrega las copias */
  | { type: "transform"; parts: PartId[]; motion: Motion; copy: boolean }
  | { type: "split"; plane: PlaneSpec; flip: boolean }
  | { type: "import"; format: "step" | "brep" | "iges" | "mesh"; data: number[]; op: BodyOp }
  /** Piezas de otra pestaña de diseño (`parts` vacío = todas), en la configuración por nombre; se rehacen cuando cambia el original */
  | { type: "derived"; studio: number; parts?: PartId[]; configuration?: string | null; op: BodyOp }
  /**
   * El escaneo elegido como sólido (rehecho por vóxeles con la holgura, a unos `faces` triángulos).
   * `thickness` ≠ 0: carcasa de ese espesor (negativo, hacia adentro); `region`: solo el parche
   * bajo esas regiones de un sketch
   */
  | {
      type: "scan_body";
      offset: number;
      faces: number;
      op: BodyOp;
      thickness?: number;
      region?: { sketch: number; regions: RegionSelection } | null;
      /** Solo lo pintado con el pincel (manda sobre `region`); la app completa `point` y `normal` */
      paint?: { radius: number; dabs: ScanDab[] } | null;
      /** Detalle completo: el STL tal cual (malla cerrada), sin vóxeles; sin holgura ni espesor */
      exact?: boolean;
    }
  /**
   * Relieve (o grabado, `inward`) de las regiones de un sketch sobre la piel del escaneo.
   * `mode`: pareja sobre la piel, tope plano en el plano del sketch, tope plano automático
   * (a `height` del punto más alto) o la piel corrida `height` por la normal del sketch.
   * La app completa la piel.
   */
  | {
      type: "relief";
      sketch: number;
      regions: RegionSelection;
      /** Proyectar (medidas en el plano) o envolver (medidas sobre la piel; centro en `anchor`, girado `angle`°) */
      map?: { type: "project" } | { type: "wrap"; anchor?: ScanSeed | null; angle: number };
      /** Sobre qué: auto (el escaneo si hay; si no, el sólido), la piel del escaneo o el sólido del diseño */
      target?: "auto" | "scan" | "body";
      height: number;
      mode: ReliefMode;
      inward?: boolean;
      op: BodyOp;
      faces?: number;
    }
  /**
   * Superficie libre ajustada a la zona suave del escaneo bajo `seed`; sola es una superficie, con
   * `thickness` una cáscara y con `close` (clic en una cara plana del escaneo) un sólido cerrado contra ese plano.
   * La app completa `boundary`, `interior` y `close_plane`
   */
  | {
      type: "scan_surface";
      seed: ScanSeed;
      angle: number;
      thickness?: number;
      close?: ScanSeed | null;
      op: BodyOp;
      boundary?: P3[];
      interior?: P3[];
      close_plane?: Plane | null;
    }
  /** Entre piezas: unir todas en la primera, restar `tools` de `targets` o dejar lo común */
  | { type: "boolean"; op: "union" | "subtract" | "intersect"; targets: PartId[]; tools: PartId[]; keep_tools: boolean }
  /** Separa los sólidos sueltos de cada pieza (vacío = todas) */
  | { type: "split_parts"; parts: PartId[] }
  | { type: "delete_parts"; parts: PartId[] }
  /** Perfil (regiones de un sketch) a lo largo de un camino (entidades de otro sketch; vacío = todas) */
  | {
      type: "sweep";
      sketch: number;
      regions: RegionSelection;
      path: { type: "sketch"; sketch: number; entities: number[] } | { type: "curve"; feature: number };
      op: BodyOp;
      /** Cómo gira el perfil: sigue el camino, Frenet o fijo (no gira) */
      orient?: SweepOrient;
      /** Barrido circular: un círculo de este radio al comienzo del camino (sin sketch de perfil) */
      circle?: number | null;
      /** Barrido delgado: espesor de la pared */
      thin?: number | null;
      /** Curva guía: el perfil gira y se escala para tocarla */
      guide?: SweepPathSpec | null;
      /** Torsión: grados que gira el perfil alrededor del camino de punta a punta */
      twist?: number | null;
    }
  /** Grabado (o relieve con `emboss`): las regiones de un sketch envuelto, `depth` mm siguiendo la cara */
  | { type: "wrap"; sketch: number; depth: number; emboss: boolean }
  /** Línea de partición: parte caras donde las cruza un plano o una curva, sin separar la pieza */
  | { type: "split_faces"; faces: FaceRef[]; tool: { type: "plane"; plane: PlaneSpec } | { type: "curve"; feature: number } | { type: "silhouette"; direction: AxisSpec } }
  /** Curva de referencia hecha de otras */
  | { type: "curve"; def: CurveDef }
  /** Superficies extendidas `distance` más allá de bordes libres */
  | { type: "surface_extend"; edges: EdgeRef[]; distance: number }
  /** Curvas de un sketch llevadas a lo largo de un camino: superficie */
  | {
      type: "surface_sweep";
      sketch: number;
      entities: number[];
      path: { type: "sketch"; sketch: number; entities: number[] } | { type: "curve"; feature: number };
      orient?: SweepOrient;
    }
  /** Hélice de referencia (camino de resortes y roscas) */
  /**
   * `radius2`: cónica (el radio pasa de `radius` a `radius2`); `flat`: espiral plana (sin avance);
   * `pitch2`: paso variable (de `pitch` a `pitch2`); `end_turns`/`end_pitch`: extremos cerrados de
   * un resorte (esas vueltas, en cada punta, con ese paso; además de `turns`)
   */
  | {
      type: "helix";
      axis: AxisSpec;
      radius: number;
      pitch: number;
      turns: number;
      left: boolean;
      radius2?: number | null;
      flat?: boolean;
      pitch2?: number | null;
      end_turns?: number;
      end_pitch?: number | null;
    }
  /** Las regiones cerradas de un sketch como superficie plana */
  | { type: "surface_planar"; sketch: number; regions: RegionSelection }
  /** Copia desfasada de superficies (o de la piel de sólidos), como pieza nueva */
  | { type: "surface_offset"; parts: PartId[]; distance: number }
  /** Espesor a caras del sólido */
  | { type: "thicken"; faces: FaceRef[]; thickness: number; op: BodyOp }
  /** Caras planas giradas alrededor de un eje (bisagra) */
  | { type: "rotate_face"; faces: FaceRef[]; axis: AxisSpec; angle: number }
  /** Corta la esquina de un vértice de tres aristas a `distance` sobre cada una */
  | { type: "vertex_chamfer"; vertex: PointSpec; distance: number }
  /** La cara del medio entre dos laterales paralelas, como medio cilindro */
  | { type: "full_round"; side_a: FaceRef; middle: FaceRef; side_b: FaceRef }
  | { type: "face_blend"; a: FaceRef[]; b: FaceRef[]; radius: number; side?: BlendSide }
  /** Caras planas movidas a lo largo de su normal (afuera suma, adentro resta) */
  | { type: "move_face"; faces: FaceRef[]; distance: number }
  /** Pared desde las líneas de un sketch hasta el sólido, centrada en su plano */
  /** `scan`: hasta la piel del escaneo (a `offset` mm) en vez del sólido */
  | { type: "rib"; sketch: number; thickness: number; flip: boolean; scan?: { offset: number } | null }
  /** Caras planas llevadas hasta un plano (cara plana o plano de referencia) */
  /** Con `surface`, las caras llegan hasta esas caras (una superficie, extendida si es una) en vez del plano */
  | { type: "replace_face"; faces: FaceRef[]; target: PlaneSpec; surface?: FaceRef[] }
  /** Caras planas hasta la piel del escaneo (a `offset` mm): suma si está afuera, resta si está adentro */
  | { type: "face_to_scan"; faces: FaceRef[]; offset: number }
  /** Escala por eje alrededor de un punto */
  | { type: "scale"; factor: P3; center: PointSpec }
  /** Sólido que pasa por varias secciones, una región por sketch */
  /**
   * `start_point`/`end_point`: termina en una punta; `closed`: vuelve a la primera; `thin`: pared;
   * `path`: línea central (con `guide`, curva guía)
   */
  | {
      type: "loft";
      sections: { sketch: number; regions: RegionSelection }[];
      ruled: boolean;
      op: BodyOp;
      start_point?: PointSpec | null;
      end_point?: PointSpec | null;
      closed?: boolean;
      thin?: number | null;
      path?: SweepPathSpec | null;
      guide?: SweepPathSpec | null;
      /** Sale perpendicular a la primera sección; el peso es el largo de la tangente (en veces la distancia a la siguiente) */
      start_tangent?: number | null;
      /** Llega perpendicular a la última sección */
      end_tangent?: number | null;
      /** Con tangencia al comienzo: sigue estas caras vecinas sin quiebre (en vez de salir perpendicular) */
      start_faces?: FaceRef[];
      /** Lo mismo al final */
      end_faces?: FaceRef[];
    }
  /** Superficie que pasa por curvas de varios sketches */
  | { type: "surface_loft"; sections: { sketch: number; entities: number[] }[]; ruled: boolean }
  /** Agujeros en los puntos de un sketch (o sus círculos); `reverse`: a favor de la normal del plano (sin elegir, hacia el material) */
  | {
      type: "hole";
      sketch: number;
      points: number[];
      diameter: number;
      depth: { type: "blind"; depth: number } | { type: "through_all" };
      /** `tapered`: el agujero se angosta hacia el fondo; `angle` es el de la pared con el eje (NPT 1°47' = 1,7833) */
      style:
        | { type: "simple" }
        | { type: "counterbore"; diameter: number; depth: number }
        | { type: "countersink"; diameter: number; angle: number }
        | { type: "tapered"; angle: number };
      tip_angle: number;
      thread?: string | null;
      /** Rosca modelada (el filete de verdad, para imprimir) */
      modeled?: ThreadSpec | null;
      /** Medida de otra rosca, con el filete alineado en el centro que está en su eje */
      link?: ThreadLink | null;
      reverse?: boolean | null;
      /** El diámetro es el que se quiere medir al imprimir: se agranda lo que la impresora achica los agujeros */
      compensate?: boolean;
    }
  /** Rosca sobre una cara cilíndrica: exterior en un eje, interior en un agujero */
  | { type: "thread"; face: FaceRef; pitch: number; length: number; flip: boolean; left: boolean; clearance: number; link?: ThreadLink | null }
  /** Chapa metálica: regiones de un sketch al espesor; radio interior de doblez y factor K para pestañas y desarrollo */
  | { type: "sheet_metal"; sketch: number; regions: RegionSelection; thickness: number; radius: number; k_factor: number; flip: boolean; op: BodyOp }
  /** El desarrollo de una pieza de chapa (`part` vacío: la última) como pieza nueva, al espesor y a un lado del modelo */
  | { type: "flat_solid"; part?: PartId | null }
  /** Los cortes hechos sobre un desarrollo plano (`flat`: su operación; sin ella, la última) pasan a la pieza doblada; sin `keep`, la plana deja de estar */
  | { type: "refold"; flat?: number | null; keep?: boolean }
  /** Cota guardada en el diseño, dibujada en el visor (no cambia el sólido) */
  | { type: "dimension"; measure: DimensionKind; parameter?: string | null }
  /** Pestaña: pared doblada desde una arista del borde de la chapa (`length` después del doblez) */
  | {
      type: "flange";
      edge?: EdgeRef | null;
      length: number;
      angle: number;
      flip: boolean;
      radius?: number | null;
      /** Ranura donde la chapa sigue al lado del doblez (esquina hacia adentro) */
      relief?: BendRelief;
      relief_width?: number | null;
      /** Donde se junta con el doblez de otra pestaña */
      corner_relief?: CornerRelief;
      corner_size?: number | null;
      /** Esquina cerrada con otra pestaña a 90° hacia el mismo lado */
      closed_corner?: boolean;
      corner_gap?: number | null;
    }
  /** Superficie (sin espesor) de curvas de un sketch; `entities` vacío = todas */
  | { type: "surface_extrude"; sketch: number; entities: number[]; extent: Extent; reverse: boolean }
  | { type: "surface_revolve"; sketch: number; entities: number[]; axis: AxisSpec; angle: number }
  /** Superficie que cierra un borde de aristas */
  | { type: "fill"; edges: EdgeRef[]; tangent: boolean }
  /** Une superficies por sus bordes; con `solid`, lo cerrado queda sólido */
  | { type: "sew"; parts: PartId[]; solid: boolean; tolerance: number }
  /** Partir piezas (vacío = todos los sólidos): cada pedazo queda como pieza */
  | { type: "split_by"; parts: PartId[]; tool: SplitTool }
  | { type: "plane"; def: PlaneDef }
  | { type: "axis"; def: AxisDef }
  | { type: "point"; def: PointSpec }
  /** Sistema de coordenadas: origen, eje Z y hacia dónde va X (sin `x`, el X del mundo) */
  | { type: "frame"; origin: PointSpec; z: AxisSpec; x?: AxisSpec; flip_z?: boolean; flip_x?: boolean };

export type ChamferSecond = { type: "distance"; distance: number; flip: boolean } | { type: "angle"; degrees: number; flip: boolean };

/** Rosca métrica ISO (60°); `clearance` agranda las interiores y achica las exteriores (mm en el diámetro) */
export interface ThreadSpec {
  nominal: number;
  pitch: number;
  clearance: number;
  left: boolean;
}

/**
 * Coordinación entre roscas: toma la medida de otra rosca anterior y alinea el
 * filete con el suyo. En tornillos y tuercas también la posición: van en su
 * eje desde la boca (`flip`: la otra), `offset` mm hacia adentro.
 */
export interface ThreadLink {
  feature: number;
  index: number;
  flip?: boolean;
  offset?: number;
}

/** Rosca calculada (agujero roscado, rosca, tornillo o tuerca) */
export interface ThreadAxis {
  feature: number;
  /** Cuál de la operación (un agujero tiene una por centro) */
  index: number;
  spec: ThreadSpec;
  /** Hembra (agujero, tuerca) o macho (eje, tornillo) */
  internal: boolean;
  modeled: boolean;
  /** Hélice: el filete pasa por origin + r·x y avanza hacia dir */
  origin: P3;
  dir: P3;
  x: P3;
  /** Boca (sobre el eje) y hacia afuera */
  mouth: P3;
  out: P3;
  length: number;
  blind: boolean;
  /** Marco del tornillo o la tuerca: origen, Z, X */
  placed?: [P3, P3, P3] | null;
  link?: ThreadLink | null;
}

export interface Feature {
  id: number;
  name: string;
  suppressed?: boolean;
  kind: FeatureKind;
  /** Con qué piezas une, resta o interseca (vacío = las que toca) */
  scope?: PartId[];
  /** Al restar, la herramienta no desaparece: queda además como pieza aparte */
  keep_tool?: boolean;
  /** Al restar, la herramienta se agranda (o achica, negativo) esta distancia solo para cortar */
  tool_offset?: number;
}

/** Parámetro con nombre: `ancho = 40`, `alto = ancho / 2` */
export interface Parameter {
  name: string;
  expr: string;
}

/** Desarrollo de chapa (`cad_flat_pattern`), en mm con la esquina en (0, 0) */
export interface FlatPattern {
  outline: P2[][];
  bends: { line: [P2, P2]; angle: number; radius: number; up: boolean }[];
  thickness: number;
  k_factor: number;
  min: P2;
  max: P2;
}

export interface CadDocument {
  features: Feature[];
  rollback?: number | null;
  next_id?: number;
  parameters?: Parameter[];
  /** Campos calculados por fórmula: ruta (`<id>.kind.…`) → expresión */
  bindings?: Record<string, string>;
  /** Material del sólido (densidad en kg/m³), para la masa */
  material?: Material | null;
  /** Impresora y material del diseño: de aquí sale la holgura de lo que se marca «según la impresora» */
  fabrication?: Fabrication | null;
  /** Carpetas del árbol (solo presentación) */
  folders?: Folder[];
  /** Nombre, color y visibilidad de las piezas */
  parts?: PartProps[];
  /** Ensamble de las piezas */
  assembly?: Assembly | null;
  /** Planos 2D (ver lib/drawingDoc.ts; la forma vieja de un solo plano también se lee) */
  drawing?: import("./drawingDoc").DrawingData | null;
  /** Variantes: parámetro → expresión que lo reemplaza y operaciones suprimidas */
  configurations?: Configuration[];
  /** La que se calcula (ninguna: lo de base) */
  active_configuration?: number | null;
  /** Instantáneas con nombre (el documento de ese momento, sin sus versiones) */
  versions?: NamedVersion[];
  /** Objeto de la escena elegido como escaneo de referencia */
  scan_object?: number | null;
}

export interface NamedVersion {
  name: string;
  /** Fecha ISO 8601 */
  created: string;
  note?: string | null;
  document: CadDocument;
}

/** Diferencias del diseño actual con una versión (mallas en coordenadas del visor) */
export interface VersionComparison {
  version: number;
  /** mm³ que están ahora y no estaban */
  added: number;
  /** mm³ que estaban y ya no están */
  removed: number;
  addedMesh: CadMesh | null;
  removedMesh: CadMesh | null;
}

/** Bytes de `cad_compare`: volúmenes (f64), largo de la primera malla y las dos mallas */
/**
 * Pedido de a uno que viaja en lote: las llamadas hechas en el mismo instante
 * (antes de que corra la próxima microtarea) se juntan en una sola invocación
 * de `command` con la lista en `key`; cada una recibe su resultado o, si el
 * backend devolvió `null` para ella, el error `missing`.
 */
function batchedRefs<T>(command: string, key: string, missing: string): (index: number) => Promise<T> {
  let pending: { index: number; resolve: (v: T) => void; reject: (e: unknown) => void }[] = [];
  return (index) =>
    new Promise<T>((resolve, reject) => {
      pending.push({ index, resolve, reject });
      if (pending.length > 1) return;
      queueMicrotask(async () => {
        const batch = pending;
        pending = [];
        try {
          const out = await invoke<(T | null)[]>(command, { [key]: batch.map((b) => b.index) });
          batch.forEach((b, k) => (out[k] == null ? b.reject(missing) : b.resolve(out[k] as T)));
        } catch (e) {
          batch.forEach((b) => b.reject(e));
        }
      });
    });
}

export function decodeComparison(buffer: ArrayBuffer, version: number): VersionComparison {
  const v = new DataView(buffer);
  const added = v.getFloat64(0, true);
  const removed = v.getFloat64(8, true);
  const len = v.getUint32(16, true);
  return {
    version,
    added,
    removed,
    addedMesh: decodeCadMesh(buffer.slice(20, 20 + len)),
    removedMesh: decodeCadMesh(buffer.slice(20 + len)),
  };
}

/** Siguiente nombre libre "v1", "v2"… */
export function nextVersionName(versions: NamedVersion[] | undefined): string {
  const used = new Set((versions ?? []).map((v) => v.name));
  let n = (versions?.length ?? 0) + 1;
  while (used.has(`v${n}`)) n++;
  return `v${n}`;
}

export interface Configuration {
  name: string;
  values?: Record<string, string>;
  suppressed?: number[];
}

// ─── Ensamble ─────────────────────────────────────────────────────────────

/**
 * Quita lo que apunta a cosas que ya no están (como `Assembly::prune`): uniones de instancias
 * borradas, acoplamientos de uniones borradas, grupos de menos de dos, patrones sin original y
 * pasos de animación o explosión colgando
 */
export function pruneAssembly(a: Assembly) {
  const ids = new Set(a.instances.map((i) => i.id));
  a.mates = a.mates.filter((m) => ids.has(m.a.instance) && ids.has(m.b.instance) && (!m.c || ids.has(m.c.instance)));
  const mates = new Set(a.mates.map((m) => m.id));
  const used = (r: Relation): number[] =>
    r.type === "gear"
      ? [r.a, r.b, ...(r.carrier != null ? [r.carrier] : [])]
      : r.type === "rack_pinion" || r.type === "cam"
        ? [r.revolute, r.slider]
        : r.type === "screw"
          ? [r.cylindrical]
          : [r.a, r.b];
  if (a.relations) a.relations = a.relations.filter((r) => used(r).every((m) => mates.has(m)));
  if (a.groups) a.groups = a.groups.map((g) => ({ ...g, members: g.members.filter((m) => ids.has(m)) })).filter((g) => g.members.length > 1);
  if (a.patterns)
    a.patterns = a.patterns
      .filter((p) => ids.has(p.source) && (p.kind.type !== "points" || ids.has(p.kind.reference)))
      .map((p) => {
        const keep = p.copies.map((c) => ids.has(c));
        const kind = p.kind.type === "points" ? { ...p.kind, offsets: p.kind.offsets.filter((_, k) => keep[k]) } : p.kind;
        return { ...p, kind, copies: p.copies.filter((c) => ids.has(c)) };
      })
      .filter((p) => p.copies.length > 0);
  if (a.motion) a.motion = a.motion.filter((s) => mates.has(s.mate));
  if (a.explode) a.explode = a.explode.map((s) => ({ ...s, instances: s.instances.filter((i) => ids.has(i)) })).filter((s) => s.instances.length > 0);
}

export interface Assembly {
  instances: AsmInstance[];
  mates: Mate[];
  /** Acoplamientos entre uniones (engranes, piñón-cremallera, tornillo, lineal, correa, leva) */
  relations?: Relation[];
  /** Piezas que se mueven juntas sin uniones */
  groups?: AsmGroup[];
  /** Copias que siguen a su original (fila, círculo, agujeros) */
  patterns?: AsmPattern[];
  /** Pasos de la animación */
  motion?: MotionStep[];
  /** Pasos de la vista explosionada */
  explode?: ExplodeStep[];
  next_id: number;
}

/** Acopla el movimiento de dos uniones: la que tiene el ángulo o la distancia impuestos manda */
export type Relation =
  | { type: "gear"; a: number; b: number; ratio: number; phase?: number; carrier?: number; carrier_ratio?: number }
  | { type: "rack_pinion"; revolute: number; slider: number; per_turn: number; phase?: number }
  | { type: "screw"; cylindrical: number; pitch: number; phase?: number }
  | { type: "linear"; a: number; b: number; ratio: number; phase?: number }
  | { type: "belt"; a: number; b: number; ratio: number; phase?: number }
  | { type: "cam"; revolute: number; slider: number; lift: [number, number][]; phase?: number };

/** Una pieza puesta en el ensamble: posición (mm) y giro como vector (eje × ángulo en rad) */
export interface AsmInstance {
  id: number;
  /** Pestaña de diseño de su pieza (en una pestaña de ensamble; ver `instanceStudio`) */
  studio?: number;
  /** Configuración de su diseño, por nombre (ninguna = la de base) */
  configuration?: string | null;
  part: PartId;
  name: string;
  position: P3;
  rotation: P3;
  fixed: boolean;
  /** Se resuelve pero no se dibuja */
  hidden?: boolean;
  /** Translúcida: se ve transparente y no se elige (para ver y tocar lo de atrás) */
  ghost?: boolean;
  /** Como si no estuviera */
  suppressed?: boolean;
  /** Color propio en el ensamble ("#rrggbb") */
  color?: string | null;
  /** Opacidad propia en el ensamble, 0–1 (acrílico, vidrio); sin ella, la de su pieza. Se sigue eligiendo */
  opacity?: number | null;
  /** Reflejada en el plano por su origen con esta normal (coordenadas de la pieza) */
  mirror?: P3 | null;
  /** Subensamble flexible: sus uniones entran al solver de arriba */
  flexible?: boolean;
}

export interface AsmGroup {
  id: number;
  name: string;
  members: number[];
}

export type AsmPatternKind =
  | { type: "linear"; dir: P3; step: number }
  | { type: "circular"; origin: P3; axis: P3; angle: number }
  | { type: "points"; reference: number; offsets: P3[] };

export interface AsmPattern {
  id: number;
  source: number;
  kind: AsmPatternKind;
  copies: number[];
}

export interface MotionStep {
  mate: number;
  var: "angle" | "distance";
  from: number;
  to: number;
  seconds: number;
}

export interface ExplodeStep {
  instances: number[];
  dir: P3;
  distance: number;
}

/** De qué cara, borde o vértice sale un conector (así sigue a la pieza) */
export type ConnectorRef =
  | { type: "face"; face: FaceRef }
  | { type: "edge_center"; edge: EdgeRef }
  | { type: "edge_mid"; edge: EdgeRef }
  | { type: "vertex"; point: P3; normal?: P3 };

/** Sistema de coordenadas sobre una instancia, en coordenadas de su pieza */
export interface Connector {
  instance: number;
  origin: P3;
  z: P3;
  x: P3;
  /** Radio de la cara cilíndrica o del borde redondo (unión tangente) */
  radius?: number;
  at?: ConnectorRef | null;
  /** Corrimiento a lo largo de Z (mm) */
  offset?: number;
  /** Giro de X alrededor de Z (°) */
  spin?: number;
  /** Z al revés */
  reverse?: boolean;
}

export type MateKind = "fastened" | "revolute" | "slider" | "cylindrical" | "planar" | "spherical" | "parallel" | "pin_slot" | "tangent" | "width" | "angle";

export const MATE_LABELS: Record<MateKind, string> = {
  get fastened() { return tr("Fija"); },
  get revolute() { return tr("Bisagra (gira)"); },
  get slider() { return tr("Deslizante"); },
  get cylindrical() { return tr("Cilíndrica (gira y desliza)"); },
  get planar() { return tr("Plana (apoyada)"); },
  get spherical() { return tr("Rótula (gira en todo)"); },
  get parallel() { return tr("Paralela (ejes paralelos)"); },
  get pin_slot() { return tr("Pasador en ranura"); },
  get tangent() { return tr("Tangente (cilindro contra plano o cilindro)"); },
  get width() { return tr("Centrada entre dos caras"); },
  get angle() { return tr("Ángulo entre caras"); },
};

export interface Mate {
  id: number;
  name: string;
  kind: MateKind;
  a: Connector;
  b: Connector;
  /** Segunda cara de A (centrada) */
  c?: Connector | null;
  flip: boolean;
  /** Ángulo impuesto (grados) en bisagras y cilíndricas; el ángulo de la unión «ángulo» */
  angle?: number | null;
  /** Distancia impuesta (mm) en deslizantes y cilíndricas; separación en planas y pegadas */
  distance?: number | null;
  /** Topes del ángulo (°) */
  angle_limits?: [number, number] | null;
  /** Topes de la distancia (mm) */
  distance_limits?: [number, number] | null;
  suppressed?: boolean;
}

export interface AssemblySolutionView {
  poses: [number, P3, P3][];
  residual: number;
  converged: boolean;
  dof: number;
  /** Uniones que no se cumplen: [unión, desvío] */
  mate_errors?: [number, number][];
  /** Uniones que no agregan nada */
  redundant?: number[];
  /** Instancias que todavía se mueven: [instancia, grados libres] */
  instance_dof?: [number, number][];
}

export interface AssemblyView {
  solution: AssemblySolutionView;
  version: number;
  /** Conectores de cada unión rehechos desde sus caras */
  connectors?: { id: number; a: Connector; b: Connector; c?: Connector }[];
  /** Conectores cuya cara, borde o vértice ya no está */
  lost?: { mate: number; instance: number; message: string }[];
}

/**
 * Desde acá, los números de instancias, uniones y grupos son de un subensamble flexible abierto
 * en este ensamble (EN13): se ven y se mueven, pero no se guardan ni se editan aquí
 */
export const INLINE_BASE = 1 << 20;

/** El ensamble con los conectores como los rehízo el backend (siguen a sus caras) */
export function resolvedAssembly(asm: Assembly, view: AssemblyView | null | undefined): Assembly {
  const list = view?.connectors;
  if (!list?.length) return asm;
  return {
    ...asm,
    mates: asm.mates.map((m) => {
      const r = list.find((x) => x.id === m.id);
      return r ? { ...m, a: r.a, b: r.b, c: r.c ?? m.c } : m;
    }),
  };
}

/** Pieza: la operación que la creó y su número dentro de ella */
export interface PartId {
  feature: number;
  index: number;
}

export const samePart = (a: PartId, b: PartId) => a.feature === b.feature && a.index === b.index;

export interface PartProps {
  part: PartId;
  name?: string;
  /** "#rrggbb" */
  color?: string;
  /** Opacidad 0–1 (acrílico, vidrio); sin ella, opaca */
  opacity?: number | null;
  hidden?: boolean;
  /** Material propio (si no, el del diseño) */
  material?: Material | null;
  /** Comprada (no se fabrica): marcada a mano; sin marcar, lo son las piezas de la biblioteca */
  purchased?: boolean | null;
}

export interface PartView {
  id: PartId;
  name: string;
  /** Caras y aristas [desde, hasta) del cuerpo */
  faces: [number, number];
  edges: [number, number];
  volume: number;
  area: number;
  center: P3;
  /** Superficie (sin volumen) en vez de sólido */
  surface?: boolean;
  /** Salió de un corte o una unión: hereda color, material y visibilidad de esa pieza */
  inherit?: PartId;
  /** Se compra (pieza de la biblioteca o marcada): no se fabrica ni se manda a imprimir */
  purchased?: boolean;
  /** De contexto de un ensamble: solo de referencia (no se fabrica, no se exporta, no se ensambla) */
  context?: boolean;
}

/** Piezas que reemplazó una operación (un corte que las partió o una unión): se ven tachadas */
export interface ReplacedParts {
  feature: number;
  from: { id: PartId; name: string }[];
  into: PartId[];
}

/** Ajustes de la pieza: los propios o los de la pieza de la que salió */
function partEntry(doc: CadDocument | null | undefined, p: PartView) {
  return doc?.parts?.find((x) => samePart(x.part, p.id)) ?? (p.inherit ? doc?.parts?.find((x) => samePart(x.part, p.inherit!)) : undefined);
}

/**
 * Colores de pieza por defecto (la primera, el de siempre). Ninguno cerca del
 * ámbar de pasar el mouse, del violeta de lo elegido ni del celeste/naranja de
 * las aristas: si no, esas marcas no se verían sobre la pieza
 */
export const PART_COLORS = ["#9aa4b8", "#8fb98b", "#c48b9f", "#7fa7c9", "#6f9e86", "#b5a6a0"];

/** Color de la pieza `i`: el elegido o uno de la paleta */
export function partColor(doc: CadDocument | null | undefined, p: PartView, i: number): string {
  // Las de contexto de un ensamble, en gris claro: son solo de referencia
  if (p.context) return "#c3c9d4";
  return partEntry(doc, p)?.color ?? PART_COLORS[i % PART_COLORS.length];
}

/** Opacidad de la pieza, 0–1 (1 = opaca) */
export function partOpacity(doc: CadDocument | null | undefined, p: PartView): number {
  if (p.context) return 1;
  const o = partEntry(doc, p)?.opacity;
  return typeof o === "number" ? Math.min(1, Math.max(0, o)) : 1;
}

/** Material de la pieza: el propio o el del diseño */
export function partMaterial(doc: CadDocument | null | undefined, p: PartView): Material | null {
  return partEntry(doc, p)?.material ?? doc?.material ?? null;
}

/** Masa en gramos (mm³ × kg/m³ × 1e−6), o null sin material */
export function partMass(doc: CadDocument | null | undefined, p: PartView): number | null {
  const m = partMaterial(doc, p);
  return m ? p.volume * m.density * 1e-6 : null;
}

/**
 * Masa del diseño: suma de las piezas con su material, y centro de masa
 * ponderado. `mass` es null si alguna pieza no tiene material; `uniform` dice
 * si todas tienen la misma densidad (entonces la inercia del cuerpo vale).
 */
export function designMass(doc: CadDocument | null | undefined, r: CadResult | null | undefined): { mass: number | null; center: P3 | null; uniform: boolean } {
  const body = r?.body;
  const parts = r?.parts ?? [];
  if (!body) return { mass: null, center: null, uniform: true };
  const masses = parts.map((p) => partMass(doc, p));
  const densities = parts.map((p) => partMaterial(doc, p)?.density ?? null);
  const uniform = densities.every((d) => d === densities[0]);
  if (!parts.length || masses.some((m) => m === null)) return { mass: null, center: body.center, uniform };
  const total = masses.reduce<number>((a, m) => a + (m ?? 0), 0);
  if (total <= 0) return { mass: total, center: body.center, uniform };
  const center = [0, 1, 2].map((k) => parts.reduce((a, p, i) => a + p.center[k] * masses[i]!, 0) / total) as P3;
  return { mass: total, center, uniform };
}

export function partHidden(doc: CadDocument | null | undefined, p: PartView): boolean {
  return !!partEntry(doc, p)?.hidden;
}

/** Carpeta: las operaciones de `first` a `last` en el orden actual */
export interface Folder {
  name: string;
  first: number;
  last: number;
  collapsed?: boolean;
}

/** Posiciones [desde, hasta] de una carpeta en el documento (null si sus extremos ya no están) */
export function folderRange(doc: CadDocument, f: Folder): [number, number] | null {
  const a = doc.features.findIndex((x) => x.id === f.first);
  const b = doc.features.findIndex((x) => x.id === f.last);
  if (a < 0 || b < 0) return null;
  return a <= b ? [a, b] : [b, a];
}

/**
 * Ajusta las carpetas tras sacar o mover la operación `id` (`next` = orden
 * nuevo de ids, sin ella si se borró): si sale del tramo deja la carpeta; si
 * cae entre dos de sus operaciones, entra. Una carpeta que se queda vacía se va,
 * salvo que se mueva sola con ella.
 */
export function fixFolders(doc: CadDocument, id: number, next: number[]): Folder[] {
  const before = doc.features.map((f) => f.id);
  const out: Folder[] = [];
  for (const f of doc.folders ?? []) {
    const r = folderRange(doc, f);
    if (!r) continue;
    const members = before.slice(r[0], r[1] + 1);
    const others = members.filter((x) => x !== id);
    if (!others.length) {
      if (next.includes(id)) out.push({ ...f, first: id, last: id });
      continue;
    }
    const pos = others.map((x) => next.indexOf(x));
    out.push({ ...f, first: next[Math.min(...pos)], last: next[Math.max(...pos)] });
  }
  return out;
}

/** Cómo se va a fabricar (la misma impresora y material de Fabricar) */
export interface Fabrication {
  printer: { name: string; build_volume: [number, number, number]; nozzle: number; layer_height: number; fit_clearance?: number; hole_comp?: number };
  material: { name: string; density: number; max_overhang_deg: number; shrink?: [number, number, number]; clearance_factor?: number };
  fit?: "tight" | "normal" | "loose";
  /** Compensar para imprimir todo lo hueco del diseño (agujeros, roscas interiores, tuercas, chaveteros) */
  compensate_all?: boolean;
}

export interface Material {
  name: string;
  density: number;
}

/** Materiales comunes (densidad típica en kg/m³) */
export const MATERIALS: Material[] = [
  { name: "PLA", density: 1240 },
  { name: "PETG", density: 1270 },
  { name: "ABS", density: 1040 },
  { name: "Nailon", density: 1140 },
  { name: "Resina", density: 1180 },
  { name: "Aluminio", density: 2700 },
  { name: "Acero", density: 7850 },
  { name: "Acero inoxidable", density: 8000 },
  { name: "Latón", density: 8500 },
  { name: "Madera de pino", density: 500 },
];

/** Valor calculado de un parámetro (key = nombre) o de un campo vinculado (key = ruta) */
export interface ResolvedValue {
  key: string;
  value: number | null;
  error: string | null;
}

// ─── Resultados ───────────────────────────────────────────────────────────

/** Referencia que no se encontró: campo de la operación y posición en su lista */
export interface MissingRef {
  field: "edges" | "faces" | "regions" | "plane" | "neutral" | "axis" | "extent" | "targets" | "tools" | "parts" | "scope" | "base" | "a" | "b" | "edge" | "face" | "points" | "def" | "target" | "uses" | "uses_shape" | "start_faces" | "end_faces" | "surface";
  index: number;
}

export type FeatureState =
  | { state: "ok" }
  | { state: "error"; message: string; missing?: MissingRef[] }
  /** Se calculó con parte de lo elegido: el resto ya no está */
  | { state: "warning"; message: string; missing: MissingRef[] }
  | { state: "suppressed" }
  | { state: "rolled_back" };

/** `ms`: lo que tardó la última vez que se calculó */
/** `auto_scope`: piezas que eligió sola, sin alcance elegido (la más cercana a un agujero) */
export type FeatureStatus = { id: number; ms?: number; auto_scope?: PartId[]; handles?: FeatureHandle[]; note?: string } & FeatureState;

/** Altura del relieve sobre la piel */
export type ReliefMode = "even" | "flat_top" | "flat_auto" | "along";

/**
 * Flecha de una operación en el visor (extrusión, chapa, agujero...): desde
 * `origin` hacia `dir` hasta `length` mm. `reversed`: el sentido con que se
 * calculó (el `reverse`/`flip` de la operación). Con `axis` es un arco (giros):
 * centro `origin`, arranca hacia `dir` a `length` del centro y la punta está a
 * `angle` grados. `slot`: qué número cambia si hay varias (desplazar: X, Y, Z).
 * `move`: flecha que va con la pieza; arrastrar suma a lo que había.
 */
export interface FeatureHandle {
  origin: P3;
  dir: P3;
  length: number;
  reversed: boolean;
  kind: "blind" | "symmetric" | "two_sides" | "fixed" | "move";
  axis?: P3;
  angle?: number;
  slot?: number;
}

/** Campo que cambia al arrastrar la flecha (ruta para los vínculos), o nada */
export function handleField(k: FeatureKind, h: FeatureHandle): string | undefined {
  if (h.kind === "fixed") return undefined;
  if (k.type === "extrude") return "kind.extent.distance";
  if (k.type === "hole") return "kind.depth.depth";
  if (k.type === "sheet_metal" || k.type === "thicken" || k.type === "shell") return "kind.thickness";
  if (k.type === "move_face" || k.type === "chamfer") return "kind.distance";
  if (k.type === "fillet") return "kind.radius";
  if (k.type === "pattern" && k.pattern.type === "linear") return h.slot === 1 ? "kind.pattern.second.spacing" : "kind.pattern.spacing";
  if (k.type === "pattern" && k.pattern.type === "circular") return "kind.pattern.angle";
  if (k.type === "revolve" || k.type === "rotate_face") return "kind.angle";
  if (k.type === "transform" && k.motion.type === "rotate") return "kind.motion.angle";
  if (k.type === "transform" && k.motion.type === "translate") return `kind.motion.vector.${h.slot ?? 0}`;
  return undefined;
}

/** Valor del campo de la flecha antes de arrastrarla (las que van con la pieza suman a esto) */
export function handleValue(k: FeatureKind, h: FeatureHandle): number {
  if (k.type === "transform" && k.motion.type === "translate") return k.motion.vector[h.slot ?? 0];
  return h.axis ? (h.angle ?? 0) : h.reversed ? -h.length : h.length;
}

/** Clic en la flecha: hacia el otro lado (en los arcos, girar al revés) */
export function flipByHandle(k: FeatureKind, h: FeatureHandle) {
  if (h.kind === "move") return;
  if (k.type === "extrude" || k.type === "hole") k.reverse = !h.reversed;
  else if (k.type === "sheet_metal") k.flip = !h.reversed;
  else if (k.type === "move_face") k.distance = -k.distance;
  else if (k.type === "thicken") k.thickness = -k.thickness;
  else if (k.type === "pattern" && k.pattern.type === "linear" && h.slot === 1 && k.pattern.second)
    k.pattern.second.direction = k.pattern.second.direction.map((c) => -c || 0) as P3;
  else if (k.type === "pattern" && k.pattern.type === "linear") k.pattern.direction = k.pattern.direction.map((c) => -c || 0) as P3;
  else if (k.type === "pattern" && k.pattern.type === "circular") k.pattern.angle = -k.pattern.angle;
  else if ((k.type === "revolve" && h.kind === "blind") || k.type === "rotate_face") k.angle = -k.angle;
  else if (k.type === "transform" && k.motion.type === "rotate") k.motion.angle = -k.motion.angle;
}

/**
 * Arrastrar la flecha `h` (la del comienzo) hasta `t` a lo largo de ella: mm
 * (el largo nuevo; pasando del origen, se da vuelta salvo simétrica y dos
 * direcciones), grados en los arcos, o el valor nuevo en las que van con la pieza.
 */
export function dragByHandle(k: FeatureKind, h: FeatureHandle, t: number) {
  const len = Math.max(Math.abs(t), 0.01);
  const reversed = h.reversed !== t < 0;
  if (h.axis) {
    // Grados: con signo salvo la simétrica; nunca más de una vuelta
    const deg = Math.max(-360, Math.min(360, t)) || 1;
    if (k.type === "revolve") k.angle = h.kind === "symmetric" ? Math.min(2 * Math.abs(deg), 360) : h.kind === "two_sides" ? Math.abs(deg) : deg;
    else if (k.type === "pattern" && k.pattern.type === "circular") k.pattern.angle = deg;
    else if (k.type === "rotate_face") k.angle = deg;
    else if (k.type === "transform" && k.motion.type === "rotate") k.motion.angle = deg;
    return;
  }
  if (k.type === "transform" && k.motion.type === "translate") k.motion.vector[h.slot ?? 0] = t;
  else if (k.type === "extrude" && "distance" in k.extent) {
    if (h.kind === "symmetric") k.extent.distance = 2 * len;
    else if (h.kind === "two_sides") k.extent.distance = len;
    else {
      k.extent.distance = len;
      k.reverse = reversed;
    }
  } else if (k.type === "hole" && k.depth.type === "blind") {
    k.depth.depth = len;
    k.reverse = reversed;
  } else if (k.type === "sheet_metal") {
    k.thickness = len;
    k.flip = reversed;
  } else if (k.type === "move_face") k.distance = reversed ? -len : len;
  else if (k.type === "thicken") k.thickness = reversed ? -len : len;
  else if (k.type === "shell") k.thickness = len;
  else if (k.type === "fillet") k.radius = len;
  else if (k.type === "chamfer") k.distance = len;
  else if (k.type === "pattern" && k.pattern.type === "linear" && h.slot === 1 && k.pattern.second) k.pattern.second.spacing = len;
  else if (k.type === "pattern" && k.pattern.type === "linear") k.pattern.spacing = len;
}

export interface Loop {
  pieces: { entity: number; reversed: boolean }[];
  polygon: P2[];
  area: number;
}

export interface Region {
  outer: Loop;
  holes: Loop[];
  depth: number;
  sample: P2;
}

export interface SolveReport {
  status: "well_constrained" | "under_constrained" | "over_constrained" | "failed";
  dof: number;
  residual: number;
  conflicting: number[];
  free_points: number[];
  /** Entidades a las que les falta definir (algún punto o el radio libre) */
  free_entities?: number[];
  /** Puntos con un solo grado libre y hacia dónde se mueven (los otros libres van a cualquier lado) */
  free_dirs?: [number, P2][];
  /** Grados libres de cada entidad libre */
  entity_dof?: [number, number][];
  /** Círculos con el radio libre */
  free_radius?: number[];
  /** Hubo conflicto: se resolvió todo menos las que chocan */
  partial?: boolean;
  /** Arrastre cumplido sin diagnóstico: lo libre viene vacío (se conserva el del último completo) */
  quick?: boolean;
  /** Restricciones que no se pudieron usar (índice y por qué); también van en `conflicting` */
  invalid?: [number, string][];
  /** Solo en la interfaz: el último pedido al solver dio error (queda en los avisos hasta que uno salga bien) */
  error?: string;
}

/** Restricción que le falta al sketch y por qué */
export interface SketchSuggestion {
  constraint: SketchConstraint;
  why: string;
}

export interface SketchView {
  id: number;
  plane: Plane;
  sketch: Sketch;
  report: SolveReport;
  regions: Region[];
}

export interface BodyInfo {
  volume: number;
  area: number;
  bbox_min: P3;
  bbox_max: P3;
  faces: number;
  edges: number;
  valid: boolean;
  /** Centro de masa (mm) */
  center: P3;
  /** Momentos principales de inercia con densidad 1 (mm⁵) y sus ejes */
  inertia: P3;
  axes: [P3, P3, P3];
}

export interface CadResult {
  status: FeatureStatus[];
  sketches: SketchView[];
  /** Sketches 3D resueltos */
  sketches3d?: Sketch3dView[];
  body: BodyInfo | null;
  parameters: ResolvedValue[];
  bindings: ResolvedValue[];
  version: number;
  /** Operaciones calculadas en este recálculo (las demás salieron de la caché) */
  recomputed: number;
  parts: PartView[];
  /** Piezas reemplazadas por cortes que las partieron o uniones */
  replaced?: ReplacedParts[];
  references: RefView[];
  assembly: AssemblyView | null;
  /** Roscas, para coordinarlas */
  threads?: ThreadAxis[];
  /** Engranes, para engranar otros con ellos */
  gears?: GearAxis[];
}

export interface CadStatus {
  available: boolean;
  occt_version: string;
  has_document: boolean;
}

/** Pestaña del proyecto: un diseño o un ensamble (ver libs/cad/PLAN_PESTANAS.md) */
export interface CadTab {
  id: number;
  name: string;
  kind: "design" | "assembly";
  /** Ensambles que usan piezas de esta pestaña */
  used_by: number[];
}

/** Las pestañas en el orden de la barra y la activa (`null`: no hay ninguna) */
export interface CadTabs {
  tabs: CadTab[];
  active: number | null;
}

export interface SolvedSketch {
  sketch: Sketch;
  report: SolveReport;
  regions: Region[];
}

/** Qué se arrastra en el sketch (`cad_sketch_drag`) */
export type DragOp = { kind: "point"; point: number; target: P2 } | { kind: "entity"; entity: number; delta: P2; radius?: number };

/** Lo que cambió en un paso de arrastre: puntos, radios y valores de cotas (más el informe) */
export interface DragDelta {
  points: [number, number, number][];
  radii: [number, number][];
  values: [number, number][];
  report: SolveReport;
  /** Solo con sketches chicos; con grandes, al soltar */
  regions?: Region[];
}

/**
 * El sketch con un paso de arrastre aplicado, sin copiar lo que no cambió
 * (con miles de entidades, clonar todo en cada movimiento pesa): arreglos
 * nuevos y objetos nuevos solo para lo tocado. Las fórmulas de las cotas quedan.
 */
export function applyDragDelta(sk: Sketch, d: Pick<DragDelta, "points" | "radii" | "values">): Sketch {
  const next: Sketch = { ...sk };
  if (d.points.length) {
    const at = new Map(d.points.map(([id, x, y]) => [id, [x, y] as P2]));
    next.points = sk.points.map((p) => {
      const q = at.get(p.id);
      return q ? { ...p, x: q[0], y: q[1] } : p;
    });
  }
  if (d.radii.length) {
    const r = new Map(d.radii);
    next.entities = sk.entities.map((e) => (e.geometry.type === "circle" && r.has(e.id) ? { ...e, geometry: { ...e.geometry, radius: r.get(e.id)! } } : e));
  }
  if (d.values.length) {
    const v = new Map(d.values);
    next.constraints = sk.constraints.map((c, i) => {
      if (!v.has(i)) return c;
      // El ángulo va en grados con su signo (como lo da el solver)
      if (c.type === "angle") return { ...c, degrees: v.get(i)! };
      return "value" in c ? ({ ...c, value: v.get(i)! } as SketchConstraint) : c;
    });
  }
  return next;
}

/** Malla del sólido para el visor (`cad_mesh`) */
// ─── Desviación escaneo ↔ diseño ──────────────────────────────────────────

export interface ScanDeviation {
  stats: { mean: number; meanAbs: number; rms: number; p95: number; maxAbs: number; within: number; tolerance: number };
  /** Por triángulo del escaneo (mismo orden que su malla), mm; + afuera del sólido */
  perFace: Float32Array;
}

// ─── Calce pieza ↔ escaneo ────────────────────────────────────────────────

/** Holgura pedida (mm): de `min` a `max` entre la pieza y la piel del escaneo */
export interface FitRange {
  min: number;
  max: number;
}

/** Choca (el escaneo entra en el material), apretado (menos que `min`), en rango o suelto (más que `max`) */
export type FitClass = "interference" | "tight" | "ok" | "loose";

/** La desviación firmada (+ afuera del sólido = holgura) clasificada contra el rango pedido */
export function fitClass(d: number, r: FitRange): FitClass {
  if (d < 0) return "interference";
  if (d < r.min) return "tight";
  return d <= r.max ? "ok" : "loose";
}

export const FIT_COLORS: Record<FitClass, [number, number, number]> = {
  interference: [0.9, 0.2, 0.15],
  tight: [0.95, 0.6, 0.2],
  ok: [0.25, 0.75, 0.35],
  loose: [0.3, 0.55, 0.95],
};

export interface FitReport {
  /** Fracción del área del escaneo en cada clase */
  share: Record<FitClass, number>;
  /** La menor holgura (negativa = choque) y la mayor, con el centro del triángulo donde están (mm) */
  min: { value: number; at: P3 };
  max: { value: number; at: P3 };
  /** Triángulos del escaneo que chocan */
  interference: number[];
}

/** Resumen del calce: por triángulo del escaneo su desviación, su área y su centro */
export function fitReport(perFace: ArrayLike<number>, areas: ArrayLike<number>, centroids: P3[], r: FitRange): FitReport | null {
  const n = Math.min(perFace.length, areas.length, centroids.length);
  if (n === 0) return null;
  const share: Record<FitClass, number> = { interference: 0, tight: 0, ok: 0, loose: 0 };
  const interference: number[] = [];
  let total = 0;
  let [lo, hi] = [0, 0];
  for (let t = 0; t < n; t++) {
    const c = fitClass(perFace[t], r);
    share[c] += areas[t];
    total += areas[t];
    if (c === "interference") interference.push(t);
    if (perFace[t] < perFace[lo]) lo = t;
    if (perFace[t] > perFace[hi]) hi = t;
  }
  if (total <= 0) return null;
  for (const k of Object.keys(share) as FitClass[]) share[k] /= total;
  return { share, min: { value: perFace[lo], at: centroids[lo] }, max: { value: perFace[hi], at: centroids[hi] }, interference };
}

/** Color de una desviación: verde dentro de ±tol; azul hacia adentro, rojo hacia afuera hasta `range` */
export function deviationColor(v: number, tol: number, range: number): [number, number, number] {
  const green: [number, number, number] = [0.25, 0.75, 0.35];
  if (Math.abs(v) <= tol) return green;
  const t = Math.min(1, (Math.abs(v) - tol) / Math.max(range - tol, 1e-9));
  const end: [number, number, number] = v > 0 ? [0.9, 0.2, 0.15] : [0.2, 0.35, 0.95];
  const mid: [number, number, number] = v > 0 ? [0.95, 0.8, 0.2] : [0.3, 0.75, 0.9];
  // Verde → amarillo/celeste → rojo/azul
  const lerp = (a: number[], b: number[], k: number) => a.map((x, i) => x + (b[i] - x) * k) as [number, number, number];
  return t < 0.5 ? lerp(green, mid, t * 2) : lerp(mid, end, (t - 0.5) * 2);
}

// ─── Medir ────────────────────────────────────────────────────────────────

export type MeasureItem = { kind: "face"; index: number } | { kind: "edge"; index: number } | { kind: "vertex"; point: P3 };

export interface ItemMeasure {
  /** "plane", "cylinder"… (caras); "line", "circle"… (aristas); "vertex" */
  kind: string;
  area: number | null;
  length: number | null;
  radius: number | null;
  center: P3;
  direction: P3 | null;
  /** Función de la cara en su pieza («flanco», «agujero»…) cuando la pieza las nombra */
  role?: string | null;
}

export interface Measurement {
  items: ItemMeasure[];
  distance: { value: number; a: P3; b: P3; delta: P3 } | null;
  center_distance: number | null;
  angle: number | null;
}

export interface CadMesh {
  positions: Float32Array;
  normals: Float32Array;
  indices: Uint32Array;
  /** Cara B-Rep de cada triángulo */
  triangleFace: Uint32Array;
  /** Fin (acumulado, en puntos) de cada arista */
  edgeEnds: Uint32Array;
  edgePoints: Float32Array;
}

export function decodeCadMesh(buffer: ArrayBuffer): CadMesh | null {
  const [vertices, triangles, edges, points] = new Uint32Array(buffer, 0, 4);
  if (vertices === 0) return null;
  let offset = 16;
  const floats = (n: number) => {
    const v = new Float32Array(buffer, offset, n);
    offset += n * 4;
    return v;
  };
  const uints = (n: number) => {
    const v = new Uint32Array(buffer, offset, n);
    offset += n * 4;
    return v;
  };
  const positions = floats(vertices * 3);
  const normals = floats(vertices * 3);
  const indices = uints(triangles * 3);
  const triangleFace = uints(triangles);
  const edgeEnds = uints(edges);
  const edgePoints = floats(points * 3);
  return { positions, normals, indices, triangleFace, edgeEnds, edgePoints };
}

/** Por instancia del ensamble: [id, desde, hasta) en caras y [desde, hasta) en aristas */
export type AssemblyRange = [number, number, number, number, number];

/**
 * Vista explosionada sin volver a teselar: cada instancia se corre desde el
 * centro del conjunto en la dirección de su propio centro, `explode` veces la
 * distancia que los separa (lo mismo que `explode_shapes` del backend, con los
 * centros de su malla). Devuelve otra malla; la de entrada no cambia.
 */
export function explodeAssemblyMesh(mesh: CadMesh, ranges: AssemblyRange[], explode: number): CadMesh {
  if (explode <= 0 || ranges.length < 2) return mesh;
  const n = mesh.positions.length / 3;
  // Instancia de cada vértice (por sus triángulos) y de cada arista
  const faceInstance = (face: number) => ranges.findIndex((r) => face >= r[1] && face < r[2]);
  const vertexInstance = new Int32Array(n).fill(-1);
  let lastFace = -1;
  let lastInstance = -1;
  for (let t = 0; t < mesh.triangleFace.length; t++) {
    const face = mesh.triangleFace[t];
    if (face !== lastFace) {
      lastFace = face;
      lastInstance = faceInstance(face);
    }
    for (let k = 0; k < 3; k++) vertexInstance[mesh.indices[t * 3 + k]] = lastInstance;
  }
  // Centro de la caja de cada instancia
  const lo = new Float64Array(ranges.length * 3).fill(Infinity);
  const hi = new Float64Array(ranges.length * 3).fill(-Infinity);
  for (let v = 0; v < n; v++) {
    const i = vertexInstance[v];
    if (i < 0) continue;
    for (let k = 0; k < 3; k++) {
      const x = mesh.positions[v * 3 + k];
      if (x < lo[i * 3 + k]) lo[i * 3 + k] = x;
      if (x > hi[i * 3 + k]) hi[i * 3 + k] = x;
    }
  }
  const centers = ranges.map((_, i) => [0, 1, 2].map((k) => (lo[i * 3 + k] + hi[i * 3 + k]) / 2));
  const valid = centers.filter((c) => c.every(Number.isFinite));
  if (valid.length < 2) return mesh;
  const mid = [0, 1, 2].map((k) => valid.reduce((sum, c) => sum + c[k], 0) / valid.length);
  const offset = centers.map((c) => (c.every(Number.isFinite) ? c.map((x, k) => (x - mid[k]) * explode) : [0, 0, 0]));

  const positions = Float32Array.from(mesh.positions);
  for (let v = 0; v < n; v++) {
    const i = vertexInstance[v];
    if (i < 0) continue;
    positions[v * 3] += offset[i][0];
    positions[v * 3 + 1] += offset[i][1];
    positions[v * 3 + 2] += offset[i][2];
  }
  const edgePoints = Float32Array.from(mesh.edgePoints);
  ranges.forEach(([, , , e0, e1], i) => {
    const from = e0 > 0 ? mesh.edgeEnds[e0 - 1] : 0;
    const to = e1 > 0 ? mesh.edgeEnds[Math.min(e1, mesh.edgeEnds.length) - 1] : 0;
    for (let p = from; p < to; p++) {
      edgePoints[p * 3] += offset[i][0];
      edgePoints[p * 3 + 1] += offset[i][1];
      edgePoints[p * 3 + 2] += offset[i][2];
    }
  });
  return { ...mesh, positions, edgePoints };
}

// ─── Escaneo → CAD ────────────────────────────────────────────────────────

export interface PlanePick {
  kind: "plane";
  plane: Plane;
  rms: number;
  faces: number[];
  area: number;
  boundary: P2[][];
  depth: number | null;
}

export interface CylinderPick {
  kind: "cylinder";
  origin: P3;
  direction: P3;
  radius: number;
  length: number;
  rms: number;
  faces: number[];
  hole: boolean;
  coverage: number;
}

export interface ConePick {
  kind: "cone";
  apex: P3;
  /** Hacia donde se abre */
  direction: P3;
  /** Semiángulo (radianes) */
  half_angle: number;
  /** Distancias del vértice a donde empieza y termina la zona, a lo largo del eje */
  start: number;
  end: number;
  rms: number;
  faces: number[];
  hole: boolean;
}

export interface TorusPick {
  kind: "torus";
  center: P3;
  axis: P3;
  major: number;
  minor: number;
  rms: number;
  faces: number[];
}

export type ScanPick = PlanePick | CylinderPick | ConePick | TorusPick;

export interface Detection {
  shape:
    | { type: "plane"; plane: Plane }
    | { type: "cylinder"; origin: P3; direction: P3; radius: number }
    | { type: "sphere"; center: P3; radius: number }
    | { type: "cone"; apex: P3; direction: P3; half_angle: number }
    | { type: "torus"; center: P3; axis: P3; major: number; minor: number }
    /** Tramo de cilindro tangente a dos planos: el radio de un redondeo (`angle` en grados) */
    | { type: "fillet"; origin: P3; direction: P3; radius: number; angle: number };
  faces: number[];
  area: number;
  rms: number;
}

/** Corte del escaneo por un plano: polilíneas (coordenadas del plano) y el contorno como sketch */
export interface ScanOutline {
  sections: { points: P2[]; closed: boolean }[];
  sketch: Sketch;
}

export type ScanFeature =
  | { kind: "plane_outline"; triangle: number; extrude: boolean; depth?: number | null; op?: BodyOp }
  | { kind: "cylinder"; triangle: number }
  | { kind: "cone"; triangle: number }
  | { kind: "torus"; triangle: number }
  | { kind: "slice"; plane: Plane }
  | { kind: "work_plane"; triangle: number }
  /** Referencias ligadas al escaneo (`at`: el punto del clic, mm) */
  | { kind: "ref_plane"; triangle: number; at: P3 }
  | { kind: "ref_plane_points"; points: [number, P3][] }
  | { kind: "ref_axis"; triangle: number; at: P3 }
  | { kind: "ref_point"; triangle: number; at: P3 }
  | { kind: "ref_normal"; triangle: number; at: P3 }
  /** Plano para dibujar sobre la piel en el punto («Sketch aquí») */
  | { kind: "ref_surface"; triangle: number; at: P3 }
  /** Curva por el camino más corto sobre la piel entre los puntos tocados (triángulo y punto de cada uno) */
  | { kind: "path_curve"; points: [number, P3][]; closed: boolean }
  /** Superficie libre de la zona suave bajo el clic; `close`: clic en la cara plana contra la que cerrar el sólido */
  | { kind: "free_surface"; triangle: number; at: P3; angle: number; thickness: number; close: [number, P3] | null };

// ─── Utilidades del documento ─────────────────────────────────────────────

const clone = <T>(v: T): T => structuredClone(v);

export const FEATURE_LABELS: Record<FeatureKind["type"], string> = {
  get sketch() { return tr("Sketch"); },
  get extrude() { return tr("Extrusión"); },
  get revolve() { return tr("Revolución"); },
  get primitive() { return tr("Primitiva"); },
  get fillet() { return tr("Redondeo"); },
  get chamfer() { return tr("Chaflán"); },
  get shell() { return tr("Vaciado"); },
  get draft() { return tr("Desmolde"); },
  get pattern() { return tr("Patrón"); },
  get mirror() { return tr("Simetría"); },
  get split() { return tx("cad", "Corte"); },
  get import() { return tr("Importado"); },
  get derived() { return tr("Pieza derivada"); },
  get scan_body() { return tr("Espesor sobre piel"); },
  get scan_surface() { return tr("Superficie libre del escaneo"); },
  get relief() { return tr("Relieve sobre la piel"); },
  get boolean() { return tr("Booleana"); },
  get split_parts() { return tr("Separar piezas"); },
  get delete_parts() { return tr("Borrar pieza"); },
  get plane() { return tr("Plano"); },
  get axis() { return tr("Eje"); },
  get point() { return tr("Punto"); },
  get frame() { return tr("Sistema de coordenadas"); },
  get sweep() { return tr("Barrido"); },
  get loft() { return tr("Transición"); },
  get hole() { return tr("Agujero"); },
  get helix() { return tr("Hélice"); },
  get sketch3d() { return tr("Sketch 3D"); },
  get surface_sketch() { return tr("Sketch envuelto"); },
  get thicken() { return tr("Engrosar"); },
  get move_face() { return tr("Mover cara"); },
  get rib() { return tr("Nervio"); },
  get thread() { return tr("Rosca"); },
  get sheet_metal() { return tr("Chapa"); },
  get flange() { return tr("Pestaña"); },
  get flat_solid() { return tr("Desarrollo plano"); },
  get refold() { return tr("Volver a doblar"); },
  get dimension() { return tr("Cota"); },
  get surface_extrude() { return tr("Superficie extruida"); },
  get surface_revolve() { return tr("Superficie de revolución"); },
  get fill() { return tr("Relleno"); },
  get sew() { return tr("Coser"); },
  get split_by() { return tr("Partir"); },
  get replace_face() { return tr("Reemplazar cara"); },
  get face_to_scan() { return tr("Cara al escaneo"); },
  get scale() { return tr("Escala"); },
  get transform() { return tr("Mover cuerpo"); },
  get surface_planar() { return tr("Superficie plana"); },
  get delete_face() { return tr("Eliminar cara"); },
  get rotate_face() { return tr("Girar cara"); },
  get vertex_chamfer() { return tr("Chaflán de vértice"); },
  get full_round() { return tr("Redondeo completo"); },
  get face_blend() { return tr("Redondeo de cara"); },
  get surface_sweep() { return tr("Superficie por barrido"); },
  get surface_loft() { return tr("Superficie por transición"); },
  get surface_extend() { return tr("Extender superficie"); },
  get curve() { return tr("Curva"); },
  get wrap() { return tr("Grabado"); },
  get split_faces() { return tr("Línea de partición"); },
  get surface_offset() { return tr("Superficie desfasada"); },
};

/**
 * Tornillos métricos ISO: broca para roscar, agujero pasante (ajuste medio),
 * caja para cabeza cilíndrica (ISO 4762) y avellanado a 90° (ISO 10642).
 */
/** Tornillos métricos ISO: paso grueso, broca para roscar, pasante, caja y avellanado */
export const METRIC_HOLES: { size: string; nominal: number; pitch: number; tap: number; clearance: number; cbore: number; cboreDepth: number; csink: number }[] = [
  { size: "M2", nominal: 2, pitch: 0.4, tap: 1.6, clearance: 2.4, cbore: 4.4, cboreDepth: 2, csink: 4.4 },
  { size: "M2.5", nominal: 2.5, pitch: 0.45, tap: 2.05, clearance: 2.9, cbore: 5.5, cboreDepth: 2.5, csink: 5.5 },
  { size: "M3", nominal: 3, pitch: 0.5, tap: 2.5, clearance: 3.4, cbore: 6.5, cboreDepth: 3, csink: 6.3 },
  { size: "M4", nominal: 4, pitch: 0.7, tap: 3.3, clearance: 4.5, cbore: 8, cboreDepth: 4, csink: 8.4 },
  { size: "M5", nominal: 5, pitch: 0.8, tap: 4.2, clearance: 5.5, cbore: 10, cboreDepth: 5, csink: 10.4 },
  { size: "M6", nominal: 6, pitch: 1, tap: 5, clearance: 6.6, cbore: 11, cboreDepth: 6, csink: 12.4 },
  { size: "M8", nominal: 8, pitch: 1.25, tap: 6.8, clearance: 9, cbore: 15, cboreDepth: 8, csink: 16.4 },
  { size: "M10", nominal: 10, pitch: 1.5, tap: 8.5, clearance: 11, cbore: 18, cboreDepth: 10, csink: 20.4 },
  { size: "M12", nominal: 12, pitch: 1.75, tap: 10.2, clearance: 13.5, cbore: 20, cboreDepth: 12, csink: 24.4 },
  { size: "M16", nominal: 16, pitch: 2, tap: 14, clearance: 17.5, cbore: 26, cboreDepth: 16, csink: 32.4 },
];

export type HoleSize = (typeof METRIC_HOLES)[number] & { csinkAngle?: number };

/**
 * Roscas unificadas en pulgadas (UNC gruesa y UNF fina, de #2 a 1/2"), en mm:
 * broca para roscar, pasante (ajuste normal), caja para cabeza cilíndrica y
 * avellanado a 82°. Los nombres son los del backend ("1/4-20 UNC").
 */
export const INCH_HOLES: HoleSize[] = (
  [
  ["#2", 0.086, 56, 64, 0.07, 0.07, 0.096, 0.188, 0.086, 0.172],
  ["#4", 0.112, 40, 48, 0.089, 0.0935, 0.12, 0.219, 0.112, 0.225],
  ["#6", 0.138, 32, 40, 0.1065, 0.113, 0.144, 0.281, 0.138, 0.279],
  ["#8", 0.164, 32, 36, 0.136, 0.136, 0.17, 0.312, 0.164, 0.332],
  ["#10", 0.19, 24, 32, 0.1495, 0.159, 0.196, 0.375, 0.19, 0.385],
  ["1/4", 0.25, 20, 28, 0.201, 0.213, 0.266, 0.438, 0.25, 0.507],
  ["5/16", 0.3125, 18, 24, 0.257, 0.272, 0.328, 0.531, 0.312, 0.635],
  ["3/8", 0.375, 16, 24, 0.3125, 0.332, 0.397, 0.625, 0.375, 0.762],
  ["7/16", 0.4375, 14, 20, 0.368, 0.3906, 0.469, 0.719, 0.438, 0.812],
  ["1/2", 0.5, 13, 20, 0.4219, 0.4531, 0.531, 0.812, 0.5, 0.875],
  ] as [string, number, number, number, number, number, number, number, number, number][]
).flatMap(([name, d, unc, unf, tapC, tapF, clear, cbore, cboreDepth, csink]) =>
  (
    [
      [unc, "UNC", tapC],
      [unf, "UNF", tapF],
    ] as [number, string, number][]
  ).map(([tpi, series, tap]) => ({
    size: `${name}-${tpi} ${series}`,
    nominal: d * 25.4,
    pitch: 25.4 / tpi,
    tap: +(tap * 25.4).toFixed(3),
    clearance: +(clear * 25.4).toFixed(3),
    cbore: +(cbore * 25.4).toFixed(3),
    cboreDepth: +(cboreDepth * 25.4).toFixed(3),
    csink: +(csink * 25.4).toFixed(3),
    csinkAngle: 82,
  })),
);

/** Alto de la tuerca hexagonal ISO 4032 por medida */
export const NUT_HEIGHT: Record<string, number> = { M2: 1.6, "M2.5": 2, M3: 2.4, M4: 3.2, M5: 4.7, M6: 5.2, M8: 6.8, M10: 8.4, M12: 10.8, M16: 14.8 };

/**
 * Largo de tornillo para atravesar `depth` mm: con tuerca (pasante) suma la
 * tuerca y dos pasos; si no, el largo normal más cercano por arriba.
 */
/** "M6", "M8×1", "M6 izq.", "1/4-20 UNC" */
export function threadName(s: ThreadSpec): string {
  const inch = INCH_HOLES.find((m) => Math.abs(m.nominal - s.nominal) < 1e-6 && Math.abs(m.pitch - s.pitch) < 1e-6);
  if (inch) return (s.left ? tr("{name} izq.", { name: inch.size }) : inch.size);
  const coarse = METRIC_HOLES.find((m) => Math.abs(m.nominal - s.nominal) < 1e-6 && Math.abs(m.pitch - s.pitch) < 1e-9);
  const d = String(+s.nominal.toFixed(3)).replace(".", ",");
  const name = coarse ? coarse.size : `M${d}×${String(s.pitch).replace(".", ",")}`;
  return s.left ? tr("{name} izq.", { name }) : name;
}

const v3 = {
  sub: (a: P3, b: P3): P3 => [a[0] - b[0], a[1] - b[1], a[2] - b[2]],
  dot: (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2],
  len: (a: P3) => Math.hypot(a[0], a[1], a[2]),
};

/** Distancia del punto al eje de la rosca */
export function distanceToThreadAxis(t: ThreadAxis, p: P3): number {
  const d = v3.len(t.dir) || 1;
  const v = v3.sub(p, t.origin);
  const a = v3.dot(v, t.dir) / d;
  return Math.sqrt(Math.max(0, v3.dot(v, v) - a * a));
}

/** ¿Las dos roscas están en el mismo eje? (paralelas y a menos de un cuarto del diámetro) */
export function coaxialThreads(a: ThreadAxis, b: ThreadAxis): boolean {
  const cos = Math.abs(v3.dot(a.dir, b.dir)) / ((v3.len(a.dir) || 1) * (v3.len(b.dir) || 1));
  return cos > 0.999 && distanceToThreadAxis(a, b.origin) < 0.25 * Math.max(a.spec.nominal, 0.4);
}

/** Qué rosca necesita una operación para coordinarse: tornillos, interiores; tuercas, exteriores */
export type ThreadWant = "internal" | "external" | "any";

/** Roscas anteriores a la operación `id` con las que se puede coordinar */
export function threadCandidates(doc: CadDocument | null | undefined, threads: ThreadAxis[], id: number, want: ThreadWant): ThreadAxis[] {
  const order = new Map((doc?.features ?? []).map((f, i) => [f.id, i]));
  const at = order.get(id) ?? Infinity;
  return threads.filter(
    (t) => t.feature !== id && (order.get(t.feature) ?? Infinity) < at && (want === "any" || t.internal === (want === "internal")),
  );
}

/** "Agujero 1 · centro 2 · M6" */
export function threadLabel(doc: CadDocument | null | undefined, threads: ThreadAxis[], t: ThreadAxis): string {
  const f = doc?.features.find((x) => x.id === t.feature);
  const many = threads.filter((x) => x.feature === t.feature).length > 1;
  return [f?.name ?? `#${t.feature}`, many ? tr("centro {n}", { n: t.index + 1 }) : "", threadName(t.spec)].filter(Boolean).join(" · ");
}

/** La rosca de una cara elegida: la de la operación que la hizo (por sus orígenes) o la más cercana a su eje */
export function threadOfFace(face: FaceRef, threads: ThreadAxis[]): ThreadAxis | undefined {
  const owners = new Set((face.tags ?? []).map((t) => t.feature));
  const near = (list: ThreadAxis[]) =>
    list
      .map((t) => ({ t, d: distanceToThreadAxis(t, face.point) }))
      .filter(({ t, d }) => d < t.spec.nominal)
      .sort((a, b) => a.d - b.d)[0]?.t;
  return near(threads.filter((t) => owners.has(t.feature))) ?? near(threads);
}

export function boltLengthFor(size: string, depth: number, withNut: boolean): number {
  const m = METRIC_HOLES.find((h) => h.size === size);
  const need = depth + (withNut && m ? (NUT_HEIGHT[size] ?? m.nominal) + 2 * m.pitch : 0);
  return BOLT_LENGTHS.find((l) => l >= need - 1e-6) ?? Math.ceil(need);
}

export const OP_LABELS: Record<BodyOp, string> = { get join() { return tr("Unir"); }, get cut() { return tr("Restar"); }, get intersect() { return tr("Intersecar"); }, get new() { return tr("Nueva pieza"); } };

/** Planos base (Z arriba) */
export const BASE_PLANES: Record<"xy" | "xz" | "yz", Plane> = {
  xy: { origin: [0, 0, 0], normal: [0, 0, 1], x_dir: [1, 0, 0] },
  xz: { origin: [0, 0, 0], normal: [0, -1, 0], x_dir: [1, 0, 0] },
  yz: { origin: [0, 0, 0], normal: [1, 0, 0], x_dir: [0, 1, 0] },
};

export const PLANE_LABELS: Record<"xy" | "xz" | "yz", string> = {
  get xy() { return tr("Planta (XY)"); },
  get xz() { return tr("Frente (XZ)"); },
  get yz() { return tr("Lateral (YZ)"); },
};

/** Plano base desplazado a lo largo de su normal */
export function offsetPlane(base: "xy" | "xz" | "yz", offset: number): Plane {
  const p = BASE_PLANES[base];
  return { ...p, origin: [p.normal[0] * offset, p.normal[1] * offset, p.normal[2] * offset] };
}

/** Claves con el id de otra operación (un número) en lo que guarda una operación */
const FEATURE_ID_KEYS = new Set(["sketch", "feature", "curve"]);

/**
 * Cambia, en el lugar, los ids de operaciones según `map` en todo lo que
 * cuelga de `v` (sketch, feature, curve y las listas `features`): al pegar
 * operaciones, lo que se referían entre sí apunta a las copias; lo demás queda.
 */
export function remapFeatureIds(v: unknown, map: Map<number, number>): void {
  if (!v || typeof v !== "object") return;
  if (Array.isArray(v)) return v.forEach((x) => remapFeatureIds(x, map));
  const o = v as Record<string, unknown>;
  for (const [k, x] of Object.entries(o)) {
    if (typeof x === "number" && FEATURE_ID_KEYS.has(k)) {
      if (map.has(x)) o[k] = map.get(x)!;
    } else if (k === "features" && Array.isArray(x)) {
      o[k] = x.map((i) => (typeof i === "number" && map.has(i) ? map.get(i)! : i));
    } else remapFeatureIds(x, map);
  }
}

/**
 * La operación base que hace del STL o escaneo la pieza del diseño
 * (PLAN_ESCANEO N1): el modelo entero como cuerpo nuevo, sin carcasa, sin
 * holgura y sin zona. Con ella, el diseño se trabaja sobre la pieza como sobre
 * cualquier sólido
 */
export function isScanPieceBase(kind: FeatureKind): boolean {
  return kind.type === "scan_body" && !kind.region && !kind.paint && !(kind.thickness ?? 0) && !kind.offset && kind.op === "new";
}

/** El diseño tiene la pieza escaneada (activa) */
export function hasScanPiece(doc: CadDocument | null | undefined): boolean {
  return !!doc?.features.some((f) => !f.suppressed && isScanPieceBase(f.kind));
}

/** Agrega la pieza escaneada al principio de un documento (ver `isScanPieceBase`) */
export function insertScanPiece(doc: CadDocument, name: string, exact: boolean): void {
  const id = nextFeatureId(doc);
  doc.features.unshift({ id, name, suppressed: false, kind: { type: "scan_body", offset: 0, thickness: 0, faces: exact ? 20000 : 60000, op: "new", region: null, exact } });
  doc.next_id = id + 1;
  if (doc.rollback != null) doc.rollback += 1;
}

function nextFeatureId(doc: CadDocument): number {
  const max = doc.features.reduce((m, f) => Math.max(m, f.id + 1), 0);
  return Math.max(max, doc.next_id ?? 0);
}

const PRIMITIVE_LABELS: Record<PrimitiveShape["type"], string> = {
  get box() { return tr("Caja"); },
  get cylinder() { return tr("Cilindro"); },
  get cone() { return tr("Cono"); },
  get sphere() { return tr("Esfera"); },
  get torus() { return tr("Toro"); },
  get bolt() { return tr("Tornillo"); },
  get nut() { return tr("Tuerca"); },
  get washer() { return tr("Arandela"); },
  get gear() { return tr("Engrane"); },
  get library() { return tr("Pieza de biblioteca"); },
};

/** Un paso del árbol que propone el asistente de reconstrucción */
export interface ReconstructStep {
  id: number;
  kind: "base" | "hole" | "boss" | "cone" | "torus" | "fillet";
  label: string;
  detail: string;
  /** Triángulos del escaneo que explica */
  faces: number[];
  area: number;
  on: boolean;
  /** Crea operaciones (los redondeos solo informan) */
  creates: boolean;
}

export interface ReconstructProposal {
  steps: ReconstructStep[];
  /** Fracción del área del escaneo que explican los pasos que crean algo */
  covered: number;
  notes: string[];
}

/** Cómo se arma el molde (eje 0 = X, 1 = Y, 2 = Z; `at` de 0 a 1; mm) */
export interface MoldOptions {
  axis: number;
  at: number;
  wall: number;
  gap: number;
  keys: boolean;
  sprue: number;
}

/** Un toque del pincel sobre el escaneo (lo que la app devuelve de `cad_scan_dabs`) */
export interface ScanDab {
  seed: ScanSeed;
  point?: P3;
  normal?: P3;
}

/** Operación que se edita con el editor de sketch (en un plano, o envuelto sobre una cara) */
export function editsAsSketch(kind: FeatureKind): kind is Extract<FeatureKind, { type: "sketch" | "surface_sketch" }> {
  return kind.type === "sketch" || kind.type === "surface_sketch";
}

/** Nombre del tipo de operación (las primitivas, por su forma) */
export function kindLabel(kind: FeatureKind): string {
  if (kind.type === "curve" && kind.def.type === "scan_path") return tr("Curva sobre el escaneo");
  if (kind.type === "curve" && kind.def.type === "scan_projected") return tr("Curva proyectada al escaneo");
  if (kind.type === "scan_surface") return kind.close || kind.thickness ? tr("Sólido libre del escaneo") : tr("Superficie libre del escaneo");
  if (kind.type === "scan_body" && (kind.region || kind.paint)) return tr("Parche del escaneo");
  if (kind.type === "scan_body" && kind.thickness) return tr("Carcasa del escaneo");
  return kind.type === "primitive" ? PRIMITIVE_LABELS[kind.shape.type] : FEATURE_LABELS[kind.type];
}

function defaultName(doc: CadDocument, kind: FeatureKind): string {
  const label = kindLabel(kind);
  const n = doc.features.filter((f) => kindLabel(f.kind) === label).length + 1;
  return `${label} ${n}`;
}

/** Plano, eje o punto de referencia tomado del escaneo */
export const isScanReference = (kind: FeatureKind) =>
  (kind.type === "plane" || kind.type === "axis" || kind.type === "point") && kind.def.type === "scan";

/** La operación sale del escaneo: se rehace cuando el escaneo cambia */
export const usesScan = (kind: FeatureKind) =>
  isScanReference(kind) ||
  kind.type === "scan_body" ||
  kind.type === "relief" ||
  kind.type === "face_to_scan" ||
  (kind.type === "extrude" && kind.extent.type === "up_to_scan") ||
  (kind.type === "rib" && !!kind.scan);

/** Operaciones de las que depende `kind` (mismo criterio que el backend) */
export function dependencies(kind: FeatureKind): number[] {
  const axis = (a: AxisSpec) => (a.type === "sketch_line" ? [a.sketch] : a.type === "reference" || a.type === "frame" ? [a.feature] : []);
  const plane = (p: PlaneSpec) => (p.type === "reference" || p.type === "frame" ? [p.feature] : []);
  const pick = (r: RefPick): number[] =>
    r.type === "plane" ? plane(r.plane) : r.type === "point" ? point(r.point) : r.type === "axis" ? axis(r.axis) : [];
  const point = (p: PointSpec): number[] => (p.type === "reference" ? [p.feature] : p.type === "picked" ? p.refs.flatMap(pick) : []);
  switch (kind.type) {
    case "sketch":
      return [
        ...plane(kind.plane),
        ...(kind.sketch.x_axis ? axis(kind.sketch.x_axis) : []),
        ...kind.sketch.constraints.flatMap((c) => (c.type === "pierce" ? [c.curve] : [])),
      ];
    case "sketch3d":
      return kind.sketch.constraints.flatMap((c) => (c.type === "attach" ? point(c.target) : c.type === "on_plane" ? plane(c.plane) : []));
    case "draft":
      return plane(kind.neutral);
    case "plane": {
      const d = kind.def;
      if (d.type === "offset") return plane(d.base);
      if (d.type === "angle") return [...plane(d.base), ...axis(d.axis)];
      if (d.type === "midplane") return [...plane(d.a), ...plane(d.b)];
      if (d.type === "scan") return [];
      if (d.type === "picked") return d.refs.flatMap(pick);
      return d.points.flatMap(point);
    }
    case "axis": {
      const d = kind.def;
      if (d.type === "two_points") return [...point(d.a), ...point(d.b)];
      if (d.type === "planes") return [...plane(d.a), ...plane(d.b)];
      if (d.type === "picked") return d.refs.flatMap(pick);
      return [];
    }
    case "point":
      return point(kind.def);
    case "frame":
      return [...point(kind.origin), ...axis(kind.z), ...(kind.x ? axis(kind.x) : [])];
    case "sweep":
      return [kind.sketch, kind.path.type === "sketch" ? kind.path.sketch : kind.path.feature, ...(kind.guide ? [kind.guide.type === "sketch" ? kind.guide.sketch : kind.guide.feature] : [])];
    case "surface_sweep":
      return [kind.sketch, kind.path.type === "sketch" ? kind.path.sketch : kind.path.feature];
    case "wrap":
      return [kind.sketch];
    case "split_faces":
      return kind.tool.type === "plane" ? plane(kind.tool.plane) : kind.tool.type === "silhouette" ? axis(kind.tool.direction) : [kind.tool.feature];
    case "helix":
    case "rotate_face":
      return axis(kind.axis);
    case "vertex_chamfer":
      return point(kind.vertex);
    case "dimension": {
      const m = kind.measure;
      const pts = m.type === "distance" ? [m.a, m.b] : m.type === "angle" ? [m.a, m.vertex, m.b] : m.type === "surface" ? m.points : [m.at];
      return pts.flatMap(point);
    }
    case "refold":
      return kind.flat != null ? [kind.flat] : [];
    case "curve": {
      const d = kind.def;
      return d.type === "composite" ? d.curves : d.type === "projected" || d.type === "scan_projected" ? [d.sketch] : d.type === "points" ? d.points.flatMap(point) : [];
    }
    case "loft": {
      const p = (s?: SweepPathSpec | null) => (s ? [s.type === "sketch" ? s.sketch : s.feature] : []);
      return [...kind.sections.map((x) => x.sketch), ...(kind.start_point ? point(kind.start_point) : []), ...(kind.end_point ? point(kind.end_point) : []), ...p(kind.path), ...p(kind.guide)];
    }
    case "surface_loft":
      return kind.sections.map((x) => x.sketch);
    case "hole":
      return [kind.sketch, ...(kind.link ? [kind.link.feature] : [])];
    case "rib":
      return [kind.sketch];
    case "thread":
      return kind.link ? [kind.link.feature] : [];
    case "primitive": {
      const gear = kind.shape.type === "gear" ? kind.shape.link : null;
      return [...(kind.link ? [kind.link.feature] : []), ...(gear ? [gear.feature] : []), ...(kind.on ? axis(kind.on) : [])];
    }
    case "split":
      return plane(kind.plane);
    case "replace_face":
      return plane(kind.target);
    case "surface_extrude":
      return [kind.sketch];
    case "surface_revolve":
      return [kind.sketch, ...axis(kind.axis)];
    case "sew":
      return kind.parts.map((p) => p.feature);
    case "split_by":
      return [...kind.parts.map((p) => p.feature), ...(kind.tool.type === "plane" ? plane(kind.tool.plane) : [kind.tool.part.feature])];
    case "extrude":
      return [kind.sketch, ...(kind.extent.type === "up_to_vertex" ? point(kind.extent.point) : []), ...(kind.direction ? axis(kind.direction) : [])];
    case "surface_planar":
      return [kind.sketch];
    case "surface_offset":
      return kind.parts.map((p) => p.feature);
    case "sheet_metal":
      return [kind.sketch];
    case "revolve":
      return [kind.sketch, ...axis(kind.axis)];
    case "pattern": {
      const p = kind.pattern;
      const extra =
        p.type === "circular"
          ? axis(p.axis)
          : p.type === "curve" || p.type === "chain"
            ? [p.path.type === "sketch" ? p.path.sketch : p.path.feature]
            : p.type === "fill" || p.type === "points"
              ? [p.sketch]
              : p.type === "at_points"
                ? p.points.flatMap(point)
                : [];
      return [...kind.features, ...extra];
    }
    case "scale":
      return point(kind.center);
    case "mirror":
      return [...kind.features, ...plane(kind.plane)];
    case "transform": {
      const m = kind.motion;
      const extra = m.type === "rotate" ? axis(m.axis) : m.type === "points" ? [...point(m.from), ...point(m.to)] : m.type === "align" ? [...plane(m.to), ...(m.center ? [...point(m.center[0]), ...point(m.center[1])] : [])] : [];
      return [...kind.parts.map((p) => p.feature), ...extra];
    }
    case "boolean":
      return [...kind.targets, ...kind.tools].map((p) => p.feature);
    case "relief":
      return [kind.sketch];
    case "scan_body":
      return kind.region ? [kind.region.sketch] : [];
    case "split_parts":
    case "delete_parts":
      return kind.parts.map((p) => p.feature);
    default:
      return [];
  }
}

/**
 * Lleva por `f` los puntos con que las operaciones eligen regiones del
 * sketch `sketch` (extrusión, revolución, transición, relleno...): si el
 * dibujo se gira o se refleja, siguen en la misma región.
 */
export function moveRegionPoints(doc: CadDocument, sketch: number, f: (p: P2) => P2): void {
  const visit = (v: unknown) => {
    if (!v || typeof v !== "object") return;
    if (Array.isArray(v)) return v.forEach(visit);
    const o = v as { sketch?: unknown; regions?: RegionSelection };
    if (o.sketch === sketch && o.regions?.type === "points") o.regions.points = o.regions.points.map(f);
    Object.values(o).forEach(visit);
  };
  for (const ft of doc.features) if (ft.kind.type !== "sketch") visit(ft.kind);
}

/** Dependencias de una operación, incluidas las piezas de su alcance */
export function featureDeps(f: Feature): number[] {
  return [...dependencies(f.kind), ...(f.scope ?? []).map((p) => p.feature)];
}

export function emptySketch(): Sketch {
  return { points: [{ id: 0, x: 0, y: 0 }], entities: [], constraints: [], next_id: 1, origin: 0 };
}

/** Agrega el punto origen a un sketch que no lo tiene (los de antes) */
export function ensureOrigin(s: Sketch): number {
  if (s.origin !== undefined && s.points.some((p) => p.id === s.origin)) return s.origin;
  s.origin = addPoint(s, [0, 0]);
  return s.origin;
}

/** Id nuevo dentro de un sketch (puntos y entidades comparten numeración) */
export function sketchId(s: Sketch): number {
  const max = Math.max(-1, ...s.points.map((p) => p.id), ...s.entities.map((e) => e.id));
  const id = Math.max(max + 1, s.next_id ?? 0);
  s.next_id = id + 1;
  return id;
}

export function addPoint(s: Sketch, p: P2): number {
  const id = sketchId(s);
  s.points.push({ id, x: p[0], y: p[1] });
  return id;
}

export function addEntity(s: Sketch, geometry: Geometry): number {
  const id = sketchId(s);
  s.entities.push({ id, geometry });
  return id;
}

/**
 * Pasa a la entidad `to` las marcas de `from` (construcción, capa, eje,
 * infinita): el tramo nuevo de un recorte o un corte es como el original
 */
export function inheritMarks(s: Sketch, from: SketchEntity, to: number): void {
  const e = s.entities.find((x) => x.id === to);
  if (!e || e === from) return;
  if (from.construction) e.construction = true;
  if (from.axis) e.axis = true;
  if (from.infinite) e.infinite = true;
  if (from.layer != null) e.layer = from.layer;
}

/** Rectángulo con esquinas compartidas y restricciones horizontal/vertical */
export function addRectangle(s: Sketch, a: P2, b: P2): number[] {
  const [x0, x1] = [Math.min(a[0], b[0]), Math.max(a[0], b[0])];
  const [y0, y1] = [Math.min(a[1], b[1]), Math.max(a[1], b[1])];
  const p = [addPoint(s, [x0, y0]), addPoint(s, [x1, y0]), addPoint(s, [x1, y1]), addPoint(s, [x0, y1])];
  const l = [0, 1, 2, 3].map((i) => addEntity(s, { type: "line", start: p[i], end: p[(i + 1) % 4] }));
  s.constraints.push({ type: "horizontal", line: l[0] }, { type: "horizontal", line: l[2] });
  s.constraints.push({ type: "vertical", line: l[1] }, { type: "vertical", line: l[3] });
  return l;
}

/** Contorno de una elipse de centro `c` y semiejes hasta `a` y `b` */
export function ellipsePolyline(c: P2, a: P2, b: P2, n = 64): P2[] {
  const u: P2 = [a[0] - c[0], a[1] - c[1]];
  const v: P2 = [b[0] - c[0], b[1] - c[1]];
  return Array.from({ length: n + 1 }, (_, i) => {
    const t = (i / n) * 2 * Math.PI;
    return [c[0] + u[0] * Math.cos(t) + v[0] * Math.sin(t), c[1] + u[1] * Math.cos(t) + v[1] * Math.sin(t)] as P2;
  });
}

/**
 * Tangentes de la spline por puntos en cada punto (Catmull-Rom): `t0`/`t1`
 * son las direcciones de las manijas de las puntas y `dirs[i]` la de una
 * manija en el punto `i` (el largo queda el de Catmull-Rom).
 */
export function splineTangents(p: P2[], closed: boolean, t0?: P2, t1?: P2, dirs?: (P2 | undefined)[]): P2[] {
  const n = p.length;
  const sub = (a: P2, b: P2): P2 => [a[0] - b[0], a[1] - b[1]];
  const len = (v: P2) => Math.hypot(v[0], v[1]) || 1;
  const along = (dir: P2, ref: P2): P2 => [(dir[0] / len(dir)) * len(ref), (dir[1] / len(dir)) * len(ref)];
  const at = (i: number) => p[((i % n) + n) % n];
  return p.map((_, i) => {
    let base: P2;
    if (closed) base = sub(at(i + 1), at(i - 1)).map((v) => v / 2) as P2;
    else if (i === 0) base = t0 ? along(t0, sub(p[1], p[0])) : sub(p[1], p[0]);
    else if (i === n - 1) base = t1 ? along(t1, sub(p[n - 1], p[n - 2])) : sub(p[n - 1], p[n - 2]);
    else base = sub(p[i + 1], p[i - 1]).map((v) => v / 2) as P2;
    const d = dirs?.[i];
    return d && Math.hypot(d[0], d[1]) > 1e-12 ? along(d, base) : base;
  });
}

/**
 * Curva suave por los puntos (Catmull-Rom, como se ve antes de recalcular).
 * `t0`/`t1`: dirección de salida y de llegada impuestas por las manijas;
 * `dirs`: direcciones en puntos intermedios.
 */
export function splinePolyline(p: P2[], closed: boolean, t0?: P2, t1?: P2, steps = 16, dirs?: (P2 | undefined)[]): P2[] {
  const n = p.length;
  if (n < 2) return p.slice();
  const tg = splineTangents(p, closed, t0, t1, dirs);
  const at = (i: number) => p[((i % n) + n) % n];
  const out: P2[] = [];
  const segs = closed ? n : n - 1;
  for (let i = 0; i < segs; i++) {
    const [a, b, ma, mb] = [at(i), at(i + 1), tg[i], tg[(i + 1) % n]];
    for (let k = 0; k < steps; k++) {
      const t = k / steps;
      const [h00, h10, h01, h11] = [2 * t ** 3 - 3 * t ** 2 + 1, t ** 3 - 2 * t ** 2 + t, -2 * t ** 3 + 3 * t ** 2, t ** 3 - t ** 2];
      out.push([h00 * a[0] + h10 * ma[0] + h01 * b[0] + h11 * mb[0], h00 * a[1] + h10 * ma[1] + h01 * b[1] + h11 * mb[1]]);
    }
  }
  out.push(closed ? p[0] : p[n - 1]);
  return out;
}

/** Puntos, tangentes de las puntas y direcciones intermedias de una spline del sketch */
export function splineParts(
  g: Extract<Geometry, { type: "spline" }>,
  point: (id: number) => P2 | undefined,
): { p: P2[]; t0?: P2; t1?: P2; dirs: (P2 | undefined)[] } | undefined {
  const pts = g.points.map(point);
  if (pts.some((p) => !p)) return undefined;
  const p = pts as P2[];
  const h0 = g.start_handle !== undefined ? point(g.start_handle) : undefined;
  const h1 = g.end_handle !== undefined ? point(g.end_handle) : undefined;
  const t0: P2 | undefined = h0 && [h0[0] - p[0][0], h0[1] - p[0][1]];
  const t1: P2 | undefined = h1 && [h1[0] - p[p.length - 1][0], h1[1] - p[p.length - 1][1]];
  const dirs: (P2 | undefined)[] = p.map(() => undefined);
  for (const [i, h] of g.handles ?? []) {
    const q = point(h);
    if (q && p[i]) dirs[i] = [q[0] - p[i][0], q[1] - p[i][1]];
  }
  return { p, t0, t1, dirs };
}

/** Contorno de una spline del sketch (con sus manijas) */
export function splineOf(g: Extract<Geometry, { type: "spline" }>, point: (id: number) => P2 | undefined): P2[] | undefined {
  const sp = splineParts(g, point);
  return sp && splinePolyline(sp.p, g.closed, sp.t0, sp.t1, 16, sp.dirs);
}

/** B-spline del sketch lista para evaluar */
export function bsplineOf(g: Extract<Geometry, { type: "bspline" }>, point: (id: number) => P2 | undefined): BSpline | undefined {
  const poles = g.poles.map(point);
  if (poles.some((p) => !p)) return undefined;
  return makeBSpline({ poles: poles as P2[], degree: g.degree, closed: g.closed, weights: g.weights, knots: g.knots });
}

/** Polilínea de un arco de elipse o una B-spline (las curvas de `sketchCurves`) */
export function curvePolyline(g: Geometry, point: (id: number) => P2 | undefined): P2[] | undefined {
  if (g.type === "bspline") {
    const s = bsplineOf(g, point);
    if (!s) return undefined;
    const spans = breaks(s).length - 1;
    const pl = sample(s, Math.max(16, Math.ceil(64 / Math.max(1, spans))));
    // Abierta: las puntas exactas en el primer y el último polo (para unirse con lo que comparte el punto)
    if (!g.closed) [pl[0], pl[pl.length - 1]] = [point(g.poles[0])!, point(g.poles[g.poles.length - 1])!];
    return pl;
  }
  if (g.type === "ellipse_arc") {
    const [c, a, b, p, q] = [point(g.center), point(g.major), point(g.minor), point(g.start), point(g.end)];
    if (!c || !a || !b || !p || !q) return undefined;
    const pl = ellipseArcPolyline(c, a, b, p, q);
    [pl[0], pl[pl.length - 1]] = [p, q];
    return pl;
  }
  return undefined;
}

/** Manijas en los extremos de una spline abierta (o las quita si ya tiene) */
export function toggleSplineHandles(s: Sketch, id: number): string | undefined {
  const e = s.entities.find((x) => x.id === id);
  if (e?.geometry.type !== "spline") return tr("Elegir una spline");
  const g = e.geometry;
  if (g.closed) return tr("Las manijas son para splines abiertas");
  if (g.start_handle !== undefined || g.end_handle !== undefined) {
    const hs = [g.start_handle, g.end_handle].filter((x): x is number => x !== undefined);
    delete g.start_handle;
    delete g.end_handle;
    s.points = s.points.filter((q) => !hs.includes(q.id) || s.entities.some((x) => geometryPoints(x.geometry).includes(q.id)));
    s.constraints = s.constraints.filter((k) => !constraintIds(k).some((v) => hs.includes(v)));
    return undefined;
  }
  const p = g.points.map((q) => pointOf(s, q));
  const n = p.length;
  // A un tercio del tramo vecino, en el sentido de avance
  g.start_handle = addPoint(s, [p[0][0] + (p[1][0] - p[0][0]) / 3, p[0][1] + (p[1][1] - p[0][1]) / 3]);
  g.end_handle = addPoint(s, [p[n - 1][0] + (p[n - 1][0] - p[n - 2][0]) / 3, p[n - 1][1] + (p[n - 1][1] - p[n - 2][1]) / 3]);
  return undefined;
}

/**
 * Agrega al sketch los contornos de un texto (ver `sketchText.outlineContours`):
 * los tramos de un mismo contorno comparten sus extremos. Devuelve las
 * entidades creadas.
 */
export function addTextContours(s: Sketch, contours: Contour[]): number[] {
  const out: number[] = [];
  for (const c of contours) {
    if ("closed" in c) {
      if (c.closed.length < 3) continue;
      out.push(addEntity(s, { type: "spline", points: c.closed.map((p) => addPoint(s, p)), closed: true }));
      continue;
    }
    const ids = new Map<string, number>();
    const at = (p: P2) => {
      const k = `${p[0].toFixed(9)},${p[1].toFixed(9)}`;
      if (!ids.has(k)) ids.set(k, addPoint(s, p));
      return ids.get(k)!;
    };
    for (const piece of c.pieces) {
      if (piece.kind === "line") out.push(addEntity(s, { type: "line", start: at(piece.a), end: at(piece.b) }));
      else {
        const pts = piece.points;
        const ids2 = pts.map((p, i) => (i === 0 || i === pts.length - 1 ? at(p) : addPoint(s, p)));
        out.push(addEntity(s, { type: "spline", points: ids2, closed: false }));
      }
    }
  }
  return out;
}

/** Inserta un texto (sus contornos ya armados en `at`) como bloque rígido con ancla en `at` */
export function addText(s: Sketch, contours: Contour[], at: P2, meta: { text: string; size: number; font: string; style?: TextStyle }, anchor?: number, id?: number): SketchText {
  const ents = addTextContours(s, contours);
  const used = new Set(ents.flatMap((e) => geometryPoints(s.entities.find((x) => x.id === e)!.geometry)));
  const t: SketchText = { id: id ?? sketchId(s), ...meta, anchor: anchor ?? addPoint(s, at), entities: ents, points: [...used] };
  s.texts = [...(s.texts ?? []), t];
  return t;
}

/** El texto al que pertenece una entidad o un punto (su ancla incluida) */
export function textOf(s: Sketch, id: number): SketchText | undefined {
  return s.texts?.find((t) => t.anchor === id || t.entities.includes(id) || t.points.includes(id));
}

/** Saca un texto entero: sus curvas, sus puntos y (salvo `keepAnchor`) el ancla */
export function removeText(s: Sketch, t: SketchText, keepAnchor = false): void {
  s.texts = (s.texts ?? []).filter((x) => x.id !== t.id);
  for (const e of t.entities) removeEntity(s, e);
  if (!keepAnchor) {
    s.points = s.points.filter((p) => p.id !== t.anchor);
    s.constraints = s.constraints.filter((c) => !constraintMentions(c, [t.anchor]));
  }
}

/** Puntos que usa una geometría */
export function geometryPoints(g: Geometry): number[] {
  switch (g.type) {
    case "line":
      return [g.start, g.end];
    case "circle":
      return [g.center];
    case "arc":
      return [g.center, g.start, g.end];
    case "spline":
      return [
        ...g.points,
        ...(g.start_handle !== undefined ? [g.start_handle] : []),
        ...(g.end_handle !== undefined ? [g.end_handle] : []),
        ...(g.handles ?? []).map((h) => h[1]),
      ];
    case "point":
      return [g.point];
    case "ellipse":
      return [g.center, g.major, g.minor];
    case "ellipse_arc":
      return [g.center, g.major, g.minor, g.start, g.end];
    case "bspline":
      return [...g.poles];
    case "unknown":
      return [];
  }
}

/**
 * Copia de la geometría con sus puntos pasados por `map`; `flip` da vuelta el
 * sentido de los arcos (una simetría lo invierte).
 */
export function mapGeometry(g: Geometry, map: (p: number) => number, flip = false): Geometry {
  switch (g.type) {
    case "line":
      return { type: "line", start: map(g.start), end: map(g.end) };
    case "circle":
      return { type: "circle", center: map(g.center), radius: g.radius };
    case "arc":
      return flip ? { type: "arc", center: map(g.center), start: map(g.end), end: map(g.start) } : { type: "arc", center: map(g.center), start: map(g.start), end: map(g.end) };
    case "spline":
      return {
        type: "spline",
        points: g.points.map(map),
        closed: g.closed,
        ...(g.start_handle !== undefined ? { start_handle: map(g.start_handle) } : {}),
        ...(g.end_handle !== undefined ? { end_handle: map(g.end_handle) } : {}),
        ...(g.handles?.length ? { handles: g.handles.map(([i, h]) => [i, map(h)] as [number, number]) } : {}),
      };
    case "ellipse":
      return { type: "ellipse", center: map(g.center), major: map(g.major), minor: map(g.minor) };
    case "ellipse_arc": {
      const [a, b] = flip ? [g.end, g.start] : [g.start, g.end];
      return { type: "ellipse_arc", center: map(g.center), major: map(g.major), minor: map(g.minor), start: map(a), end: map(b) };
    }
    case "bspline":
      return { ...structuredClone(g), poles: g.poles.map(map) };
    case "point":
      return { type: "point", point: map(g.point) };
    case "unknown":
      return { type: "unknown" };
  }
}

/**
 * Copia de las entidades con sus puntos pasados por `map` (los que devuelve
 * igual se comparten). Los círculos copiados quedan con el mismo radio;
 * `flip` invierte los arcos (la simetría cambia el sentido).
 */
/** Mientras corre `collectCopies`: las entidades de cada copia que se hace */
let copyLog: number[][] | undefined;

/** Corre `run` anotando las entidades de cada copia que haga (patrones, simetría…) */
export function collectCopies<T>(run: () => T): { result: T; copies: number[][] } {
  const outer = copyLog;
  copyLog = [];
  try {
    const result = run();
    return { result, copies: copyLog };
  } finally {
    copyLog = outer;
  }
}

function copyEntities(s: Sketch, ids: number[], map: (p: number) => number, flip = false): number[] {
  const out: number[] = [];
  copyLog?.push(out);
  for (const id of ids) {
    const e = s.entities.find((x) => x.id === id);
    if (!e) continue;
    const g = e.geometry;
    const c = addEntity(s, mapGeometry(g, map, flip));
    if (e.construction) s.entities.find((x) => x.id === c)!.construction = true;
    if (g.type === "circle") s.constraints.push({ type: "equal", a: id, b: c });
    out.push(c);
  }
  return out;
}

/** Puntos de las entidades, sin repetir, en orden */
function pointsOfEntities(s: Sketch, ids: number[]): number[] {
  const out: number[] = [];
  for (const id of ids) {
    const e = s.entities.find((x) => x.id === id);
    for (const p of e ? geometryPoints(e.geometry) : []) if (!out.includes(p)) out.push(p);
  }
  return out;
}

/**
 * Simetría: copia las entidades reflejadas respecto de la línea `axis`. Cada
 * punto copiado queda simétrico de su original; los que están sobre el eje
 * se comparten. Devuelve un mensaje si no se puede.
 */
export function mirrorEntities(s: Sketch, ids: number[], axis: number): string | undefined {
  const ax = s.entities.find((e) => e.id === axis)?.geometry;
  if (ax?.type !== "line") return tr("El eje de la simetría tiene que ser una línea");
  const [A, B] = [pointOf(s, ax.start), pointOf(s, ax.end)];
  const d: P2 = [B[0] - A[0], B[1] - A[1]];
  const l2 = d[0] * d[0] + d[1] * d[1];
  if (l2 === 0) return tr("El eje no tiene largo");
  const items = ids.filter((id) => id !== axis);
  if (!items.length) return tr("Elegir también lo que se refleja");
  const tol = 1e-9 * Math.max(1, Math.sqrt(l2));
  const made = new Map<number, number>();
  const map = (p: number): number => {
    if (made.has(p)) return made.get(p)!;
    const P = pointOf(s, p);
    const t = ((P[0] - A[0]) * d[0] + (P[1] - A[1]) * d[1]) / l2;
    const foot: P2 = [A[0] + t * d[0], A[1] + t * d[1]];
    if (Math.hypot(P[0] - foot[0], P[1] - foot[1]) <= tol) {
      made.set(p, p);
      return p;
    }
    // Ya reflejado antes (la simetría dinámica refleja de a un tramo): el mismo punto
    const twin = s.constraints.find((k) => k.type === "symmetric" && k.line === axis && (k.a === p || k.b === p)) as { a: number; b: number } | undefined;
    if (twin) {
      const q = twin.a === p ? twin.b : twin.a;
      made.set(p, q);
      return q;
    }
    const q = addPoint(s, [2 * foot[0] - P[0], 2 * foot[1] - P[1]]);
    s.constraints.push({ type: "symmetric", a: p, b: q, line: axis });
    made.set(p, q);
    return q;
  };
  copyEntities(s, items, map, true);
  return undefined;
}

/**
 * Simetría respecto del punto `center`: copia las entidades giradas media
 * vuelta a su alrededor, atadas como un patrón circular de dos (el centro
 * queda en el medio de cada punto y su copia). Devuelve un mensaje si no se puede.
 */
export function pointMirror(s: Sketch, ids: number[], center: number): string | undefined {
  const items = ids.filter((id) => {
    const g = s.entities.find((e) => e.id === id)?.geometry;
    return g && !(g.type === "point" && g.point === center);
  });
  if (!items.length) return tr("Elegir también lo que se refleja");
  return circularPattern(s, items, 2, center, 360, true);
}

/** Marca una entidad como de construcción */
function construction(s: Sketch, id: number): number {
  s.entities.find((x) => x.id === id)!.construction = true;
  return id;
}

/** Punto de construcción (entidad punto) que guía un patrón */
function guidePoint(s: Sketch, p: P2): number {
  const q = addPoint(s, p);
  construction(s, addEntity(s, { type: "point", point: q }));
  return q;
}

/** Una copia de las entidades con sus puntos llevados por `place`; devuelve original → copia */
function placeCopy(s: Sketch, ids: number[], pts: number[], place: (p: number) => P2, keep: number[] = []): Map<number, number> {
  const map = new Map<number, number>();
  for (const p of pts) map.set(p, keep.includes(p) ? p : addPoint(s, place(p)));
  copyEntities(s, ids, (p) => map.get(p) ?? p);
  return map;
}

/** Los demás puntos de la copia guardan la forma del original: mismo desplazamiento que `lead` */
function keepShape(s: Sketch, pts: number[], lead: number, map: Map<number, number>): void {
  for (const p of pts) if (p !== lead) s.constraints.push({ type: "equal_offset", a1: lead, a2: p, b1: map.get(lead)!, b2: map.get(p)! });
}

/**
 * Patrón lineal: `count` en total por fila (el original y count − 1 copias)
 * corridas de a `offset`; con `rows` > 1, filas corridas de a `offset2`. Solo
 * el primer par de cada dirección lleva cotas (distancia horizontal y
 * vertical); el resto sigue con "mismo desplazamiento".
 */
export function linearPattern(s: Sketch, ids: number[], count: number, offset: P2, rows = 1, offset2: P2 = [0, 0]): string | undefined {
  const pts = pointsOfEntities(s, ids);
  if (!pts.length || count < 1 || rows < 1 || count * rows < 2) return tr("Elegir qué repetir y al menos 2 en total");
  const grid = new Map<string, Map<number, number>>([["0,0", new Map(pts.map((p) => [p, p]))]]);
  const masters: [[number, number] | undefined, [number, number] | undefined] = [undefined, undefined];
  for (let j = 0; j < rows; j++)
    for (let k = 0; k < count; k++) {
      if (!j && !k) continue;
      const d: P2 = [k * offset[0] + j * offset2[0], k * offset[1] + j * offset2[1]];
      const map = placeCopy(s, ids, pts, (p) => {
        const P = pointOf(s, p);
        return [P[0] + d[0], P[1] + d[1]];
      });
      // Cada copia sigue a la anterior de su fila (o a la de la fila anterior si es la primera)
      const dir = k > 0 ? 0 : 1;
      const parent = grid.get(k > 0 ? `${k - 1},${j}` : `${k},${j - 1}`)!;
      for (const p of pts) {
        const [from, q] = [parent.get(p)!, map.get(p)!];
        const m = masters[dir];
        if (m) s.constraints.push({ type: "equal_offset", a1: m[0], a2: m[1], b1: from, b2: q });
        else {
          const off = dir ? offset2 : offset;
          masters[dir] = [from, q];
          s.constraints.push({ type: "horizontal_distance", a: from, b: q, value: off[0] }, { type: "vertical_distance", a: from, b: q, value: off[1] });
        }
      }
      grid.set(`${k},${j}`, map);
    }
  return undefined;
}

/**
 * Patrón circular alrededor del punto `center`: `count` en total repartidos
 * en `span` grados (360: la vuelta entera; menos: de punta a punta; negativo:
 * horario). El primer par lleva radios iguales y una cota de ángulo (entre
 * dos líneas de construcción); el resto sigue con "mismo giro". Sin `rotate`
 * las copias se trasladan sin girar.
 */
export function circularPattern(s: Sketch, ids: number[], count: number, center: number, span = 360, rotate = true): string | undefined {
  const pts = pointsOfEntities(s, ids);
  const lead = pts.find((p) => p !== center);
  if (lead === undefined || count < 2) return tr("Elegir qué repetir y al menos 2 en total");
  if (!s.points.some((p) => p.id === center)) return tr("El centro del patrón ya no está");
  if (span === 0) return tr("El ángulo no puede ser 0");
  const full = Math.abs(span) >= 360 - 1e-9;
  const step = ((full ? Math.sign(span) * 360 : span) / (full ? count : count - 1)) * (Math.PI / 180);
  const half = Math.abs(Math.abs(step) - Math.PI) < 1e-9;
  if (!half && Math.abs(step) > Math.PI) return tr("Entre una copia y la siguiente tiene que haber menos de 180°");
  const C = pointOf(s, center);
  const rot = (P: P2, a: number): P2 => {
    const [x, y] = [P[0] - C[0], P[1] - C[1]];
    return [C[0] + x * Math.cos(a) - y * Math.sin(a), C[1] + x * Math.sin(a) + y * Math.cos(a)];
  };
  const L = pointOf(s, lead);
  let prev = new Map(pts.map((p) => [p, p]));
  let master: [number, number] | undefined;
  for (let k = 1; k < count; k++) {
    // Girando, cada punto da la vuelta; sin girar, todos siguen al principal
    const shift: P2 = [rot(L, k * step)[0] - L[0], rot(L, k * step)[1] - L[1]];
    const next = placeCopy(
      s,
      ids,
      pts,
      (p) => (rotate ? rot(pointOf(s, p), k * step) : [pointOf(s, p)[0] + shift[0], pointOf(s, p)[1] + shift[1]]),
      rotate ? [center] : [],
    );
    if (!master) {
      master = [lead, next.get(lead)!];
      if (half) {
        // Media vuelta: el centro es el punto medio (un ángulo de 180° es inestable en el solver)
        const d = construction(s, addEntity(s, { type: "line", start: master[0], end: master[1] }));
        s.constraints.push({ type: "midpoint", point: center, line: d });
      } else {
        const r0 = construction(s, addEntity(s, { type: "line", start: center, end: master[0] }));
        const r1 = construction(s, addEntity(s, { type: "line", start: center, end: master[1] }));
        s.constraints.push({ type: "equal", a: r0, b: r1 }, { type: "angle", a: r0, b: r1, degrees: +((step * 180) / Math.PI).toFixed(6) });
      }
    }
    for (const p of rotate ? pts : [lead]) {
      if (p === center || (k === 1 && p === lead)) continue;
      s.constraints.push({ type: "equal_rotation", center, a1: master[0], a2: master[1], b1: prev.get(p)!, b2: next.get(p)! });
    }
    if (!rotate) keepShape(s, pts, lead, next);
    prev = next;
  }
  return undefined;
}

/** Polilínea de una entidad del sketch (para recorrerla o medirla) */
function polylineOf(s: Sketch, g: Geometry): P2[] {
  const at = (id: number) => pointOf(s, id);
  if (g.type === "line") return [at(g.start), at(g.end)];
  if (g.type === "point") return [at(g.point)];
  if (g.type === "ellipse") return ellipsePolyline(at(g.center), at(g.major), at(g.minor));
  if (g.type === "spline") return splineOf(g, (id) => s.points.find((p) => p.id === id) && at(id)) ?? [];
  if (g.type === "bspline" || g.type === "ellipse_arc") return curvePolyline(g, (id) => s.points.find((p) => p.id === id) && at(id)) ?? [];
  const c = circleOf(s, g)!;
  const [a0, sweep] = [c.a0 ?? 0, c.sweep ?? 2 * Math.PI];
  const n = Math.max(8, Math.ceil((sweep / (2 * Math.PI)) * 64));
  return Array.from({ length: n + 1 }, (_, i) => [c.c[0] + c.r * Math.cos(a0 + (sweep * i) / n), c.c[1] + c.r * Math.sin(a0 + (sweep * i) / n)] as P2);
}

/** Puntos a distancias iguales (por largo) sobre una polilínea; cerrada: sin repetir la punta */
function alongPolyline(poly: P2[], count: number, closed: boolean): { at: P2; dir: number }[] {
  const lens = [0];
  for (let i = 1; i < poly.length; i++) lens.push(lens[i - 1] + Math.hypot(poly[i][0] - poly[i - 1][0], poly[i][1] - poly[i - 1][1]));
  const total = lens[lens.length - 1];
  const out: { at: P2; dir: number }[] = [];
  for (let k = 0; k < count; k++) {
    const want = (total * k) / (closed ? count : count - 1);
    let i = 1;
    while (i < poly.length - 1 && lens[i] < want) i++;
    const [a, b] = [poly[i - 1], poly[i]];
    const t = lens[i] > lens[i - 1] ? (want - lens[i - 1]) / (lens[i] - lens[i - 1]) : 0;
    out.push({ at: [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])], dir: Math.atan2(b[1] - a[1], b[0] - a[0]) });
  }
  return out;
}

/**
 * Patrón en curva: `count` en total repartidos de punta a punta de la
 * entidad `path` (en un círculo o curva cerrada, en la vuelta). Cada copia se
 * traslada lo que avanza el camino desde su comienzo; con `rotate` además
 * gira con él. Las copias quedan atadas al camino (en splines y elipses, por
 * guías sobre la curva a cuerdas iguales), salvo girando con una spline o
 * elipse: ahí el giro no se puede atar y quedan donde caen.
 */
export function curvePattern(s: Sketch, ids: number[], count: number, path: number, rotate = false): string | undefined {
  const g = s.entities.find((e) => e.id === path)?.geometry;
  if (!g || g.type === "point") return tr("El camino tiene que ser una línea, arco, círculo, spline o elipse");
  const items = ids.filter((id) => id !== path);
  const pts = pointsOfEntities(s, items);
  if (!pts.length || count < 2) return tr("Elegir el camino primero, después qué repetir, y al menos 2 en total");
  const lead = pts[0];
  if (g.type === "circle" && rotate) return circularPattern(s, items, count, g.center);
  const move = (map: (P: P2) => P2) => (p: number) => map(pointOf(s, p));
  if (g.type === "line") {
    // Pasos iguales y el último en la punta: "mismo desplazamiento" que la línea entera
    const [A, B] = [pointOf(s, g.start), pointOf(s, g.end)];
    let [prev, first] = [new Map(pts.map((p) => [p, p])), undefined as number | undefined];
    for (let k = 1; k < count; k++) {
      const t = k / (count - 1);
      const next = placeCopy(s, items, pts, move((P) => [P[0] + t * (B[0] - A[0]), P[1] + t * (B[1] - A[1])]));
      if (first === undefined) first = next.get(lead)!;
      else s.constraints.push({ type: "equal_offset", a1: lead, a2: first, b1: prev.get(lead)!, b2: next.get(lead)! });
      if (k === count - 1) s.constraints.push({ type: "equal_offset", a1: g.start, a2: g.end, b1: lead, b2: next.get(lead)! });
      keepShape(s, pts, lead, next);
      prev = next;
    }
    return undefined;
  }
  if (g.type === "arc" || g.type === "circle") {
    // Guías sobre el camino a giros iguales; las copias siguen a su guía
    const { c: C, r, a0: arcStart, sweep: arcSweep } = circleOf(s, g)!;
    const L = pointOf(s, lead);
    const a0 = arcStart ?? (Math.hypot(L[0] - C[0], L[1] - C[1]) > 1e-9 ? Math.atan2(L[1] - C[1], L[0] - C[0]) : 0);
    const step = arcSweep !== undefined ? arcSweep / (count - 1) : (2 * Math.PI) / count;
    const on = (a: number): P2 => [C[0] + r * Math.cos(a), C[1] + r * Math.sin(a)];
    let start: number;
    if (g.type === "arc") start = g.start;
    else {
      // Comienzo en el círculo, en el rayo que va del centro al punto principal
      start = guidePoint(s, on(a0));
      s.constraints.push({ type: "point_on_circle", point: start, circle: path });
      if (Math.hypot(L[0] - C[0], L[1] - C[1]) > 1e-9) {
        const ray = construction(s, addEntity(s, { type: "line", start: g.center, end: start }));
        s.constraints.push({ type: "point_on_line", point: lead, line: ray });
      } else s.constraints.push({ type: "horizontal_points", a: g.center, b: start });
    }
    const guides = [start];
    for (let k = 1; k < count; k++) guides.push(g.type === "arc" && k === count - 1 ? g.end : guidePoint(s, on(a0 + k * step)));
    for (let k = 2; k < count; k++) s.constraints.push({ type: "equal_rotation", center: g.center, a1: start, a2: guides[1], b1: guides[k - 1], b2: guides[k] });
    // Cerrar la vuelta: la última guía vuelve al comienzo con el mismo giro
    if (g.type === "circle") s.constraints.push({ type: "equal_rotation", center: g.center, a1: start, a2: guides[1], b1: guides[count - 1], b2: start });
    for (let k = 1; k < count; k++) {
      const a = k * step;
      const S = on(a0);
      const next = placeCopy(
        s,
        items,
        pts,
        move((P) => {
          if (!rotate) return [P[0] + on(a0 + a)[0] - S[0], P[1] + on(a0 + a)[1] - S[1]];
          const [x, y] = [P[0] - C[0], P[1] - C[1]];
          return [C[0] + x * Math.cos(a) - y * Math.sin(a), C[1] + x * Math.sin(a) + y * Math.cos(a)];
        }),
      );
      for (const p of pts)
        s.constraints.push(
          rotate
            ? { type: "equal_rotation", center: g.center, a1: start, a2: guides[k], b1: p, b2: next.get(p)! }
            : { type: "equal_offset", a1: start, a2: guides[k], b1: p, b2: next.get(p)! },
        );
    }
    return undefined;
  }
  // Spline, elipse o B-spline: guías sobre el camino (punto sobre la curva) separadas por cuerdas
  // iguales, que siguen a la curva si cambia; sin girar, cada copia sigue a su guía. Girando con
  // el camino, el giro no se puede atar (no hay restricción de tangente en medio de la curva): las
  // copias quedan donde caen
  const closed = g.type === "ellipse" || ((g.type === "spline" || g.type === "bspline") && !!g.closed);
  const stops = alongPolyline(polylineOf(s, g), count, closed);
  if (stops.length < 2) return tr("El camino no tiene largo");
  const [S, d0] = [stops[0].at, stops[0].dir];
  // Las puntas del camino (o donde empieza su recorrido, si es cerrado) son puntos suyos
  const first = g.type === "spline" ? g.points[0] : g.type === "ellipse" ? g.major : g.type === "ellipse_arc" ? g.start : undefined;
  const last = g.type === "spline" && !g.closed ? g.points[g.points.length - 1] : g.type === "ellipse_arc" ? g.end : undefined;
  const guides = rotate
    ? []
    : stops.map(({ at }, k) => {
        if (k === 0 && first !== undefined) return first;
        if (k === count - 1 && !closed && last !== undefined) return last;
        const q = guidePoint(s, at);
        s.constraints.push({ type: "point_on_curve", point: q, curve: path });
        return q;
      });
  if (!rotate) {
    // Cuerdas iguales entre guías seguidas (en un camino cerrado, también la que vuelve al comienzo)
    const chords: number[] = [];
    for (let k = 1; k < guides.length; k++) chords.push(construction(s, addEntity(s, { type: "line", start: guides[k - 1], end: guides[k] })));
    if (closed && guides.length > 2) chords.push(construction(s, addEntity(s, { type: "line", start: guides[guides.length - 1], end: guides[0] })));
    for (const c of chords.slice(1)) s.constraints.push({ type: "equal", a: chords[0], b: c });
  }
  stops.slice(1).forEach(({ at, dir }, i) => {
    const a = rotate ? dir - d0 : 0;
    const next = placeCopy(
      s,
      items,
      pts,
      move((P) => {
        const [x, y] = [P[0] - S[0], P[1] - S[1]];
        return [at[0] + x * Math.cos(a) - y * Math.sin(a), at[1] + x * Math.sin(a) + y * Math.cos(a)];
      }),
    );
    if (!rotate) for (const p of pts) s.constraints.push({ type: "equal_offset", a1: guides[0], a2: guides[i + 1], b1: p, b2: next.get(p)! });
  });
  return undefined;
}

/**
 * Patrón por tabla: una copia por desplazamiento (mm, relativo al original).
 * Cada copia lleva sus cotas horizontal y vertical desde el original.
 */
export function tablePattern(s: Sketch, ids: number[], offsets: P2[]): string | undefined {
  const pts = pointsOfEntities(s, ids);
  if (!pts.length || !offsets.length) return tr("Elegir qué repetir y al menos una fila en la tabla");
  const lead = pts[0];
  for (const d of offsets) {
    const next = placeCopy(s, ids, pts, (p) => [pointOf(s, p)[0] + d[0], pointOf(s, p)[1] + d[1]]);
    const q = next.get(lead)!;
    s.constraints.push({ type: "horizontal_distance", a: lead, b: q, value: d[0] }, { type: "vertical_distance", a: lead, b: q, value: d[1] });
    keepShape(s, pts, lead, next);
  }
  return undefined;
}

function inPolygon(p: P2, poly: P2[]): boolean {
  let inside = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [a, b] = [poly[i], poly[j]];
    if (a[1] > p[1] !== b[1] > p[1] && p[0] < ((b[0] - a[0]) * (p[1] - a[1])) / (b[1] - a[1]) + a[0]) inside = !inside;
  }
  return inside;
}

/** Distancia de `p` al segmento ab */
function segmentDistance(p: P2, a: P2, b: P2): number {
  const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
  const l2 = dx * dx + dy * dy;
  const t = l2 > 0 ? Math.min(1, Math.max(0, ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l2)) : 0;
  return Math.hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy);
}

/** Máximo de copias de un patrón de relleno (con más, cada recálculo del sketch pasa del medio segundo) */
const FILL_MAX = 120;

/**
 * Patrón de relleno: copias en grilla (cuadrada o hexagonal) a `spacing` que
 * entran enteras en `region`, con todo a no menos de `margin` del borde. La
 * grilla pasa por el original; su paso es una cota sobre líneas de
 * construcción y cada copia sigue a su vecina con "mismo desplazamiento".
 */
export function fillPattern(s: Sketch, ids: number[], region: Region, spacing: number, hex: boolean, margin: number): string | undefined {
  const pts = pointsOfEntities(s, ids);
  if (!pts.length) return tr("Elegir la región primero y después qué repetir");
  if (!(spacing > 0)) return tr("La separación tiene que ser mayor que cero");
  const lead = pts[0];
  const L = pointOf(s, lead);
  // Contorno de lo que se repite, para ver si cada copia entra
  const samples: { p: P2; r: number }[] = [];
  for (const id of ids) {
    const g = s.entities.find((e) => e.id === id)?.geometry;
    if (!g) continue;
    if (g.type === "circle") samples.push({ p: pointOf(s, g.center), r: g.radius });
    else for (const p of polylineOf(s, g)) samples.push({ p, r: 0 });
  }
  const loops = [region.outer, ...region.holes].map((l) => l.polygon);
  const fits = (d: P2) =>
    samples.every(({ p, r }) => {
      const q: P2 = [p[0] + d[0], p[1] + d[1]];
      if (!inPolygon(q, region.outer.polygon) || region.holes.some((h) => inPolygon(q, h.polygon))) return false;
      return loops.every((poly) => poly.every((a, i) => segmentDistance(q, a, poly[(i + 1) % poly.length]) >= r + margin - 1e-9));
    });
  // Base de la grilla: A en x, B arriba (corrida medio paso si es hexagonal)
  const A: P2 = [spacing, 0];
  const B: P2 = hex ? [spacing / 2, (spacing * Math.sqrt(3)) / 2] : [0, spacing];
  const xs = region.outer.polygon.map((p) => p[0] - L[0]);
  const ys = region.outer.polygon.map((p) => p[1] - L[1]);
  const [b0, b1] = [Math.floor(Math.min(...ys) / B[1]) - 1, Math.ceil(Math.max(...ys) / B[1]) + 1];
  const cells = new Map<string, [number, number]>();
  for (let b = b0; b <= b1; b++) {
    const [a0, a1] = [Math.floor((Math.min(...xs) - b * B[0]) / spacing) - 1, Math.ceil((Math.max(...xs) - b * B[0]) / spacing) + 1];
    for (let a = a0; a <= a1; a++) {
      if ((a || b) && fits([a * A[0] + b * B[0], a * A[1] + b * B[1]])) cells.set(`${a},${b}`, [a, b]);
      if (cells.size > FILL_MAX) return tr("Saldrían más de {max} copias: subir la separación, o usar el patrón de relleno de operaciones (Patrones → De relleno)", { max: FILL_MAX });
    }
  }
  if (!cells.size) return tr("No entra ninguna copia en la región: bajar la separación o el margen");
  // Paso de la grilla: líneas de construcción desde el original
  const pA = guidePoint(s, [L[0] + A[0], L[1] + A[1]]);
  const pB = guidePoint(s, [L[0] + B[0], L[1] + B[1]]);
  const lA = construction(s, addEntity(s, { type: "line", start: lead, end: pA }));
  const lB = construction(s, addEntity(s, { type: "line", start: lead, end: pB }));
  s.constraints.push({ type: "horizontal", line: lA }, { type: "length", line: lA, value: spacing }, { type: "equal", a: lA, b: lB });
  if (hex) {
    const lAB = construction(s, addEntity(s, { type: "line", start: pA, end: pB }));
    s.constraints.push({ type: "equal", a: lA, b: lAB });
  } else s.constraints.push({ type: "perpendicular", a: lA, b: lB });
  // Recorrido desde el original: cada copia sigue a una vecina ya puesta
  const placed = new Map<string, number>([["0,0", lead]]);
  const queue: [number, number][] = [[0, 0]];
  const link = (a: number, b: number) => {
    const d: P2 = [a * A[0] + b * B[0], a * A[1] + b * B[1]];
    const next = placeCopy(s, ids, pts, (p) => [pointOf(s, p)[0] + d[0], pointOf(s, p)[1] + d[1]]);
    placed.set(`${a},${b}`, next.get(lead)!);
    keepShape(s, pts, lead, next);
    queue.push([a, b]);
    return next.get(lead)!;
  };
  const steps: [number, number, number][] = [
    [1, 0, pA],
    [-1, 0, pA],
    [0, 1, pB],
    [0, -1, pB],
  ];
  while (placed.size <= cells.size) {
    const cur = queue.shift();
    if (!cur) {
      // Parte de la región que no se toca con lo ya puesto: se acota desde el original
      const [a, b] = [...cells.values()].find(([a, b]) => !placed.has(`${a},${b}`))!;
      const q = link(a, b);
      const d = [a * A[0] + b * B[0], a * A[1] + b * B[1]].map((v) => +v.toFixed(6));
      s.constraints.push({ type: "horizontal_distance", a: lead, b: q, value: d[0] }, { type: "vertical_distance", a: lead, b: q, value: d[1] });
      continue;
    }
    const [a, b] = cur;
    const from = placed.get(`${a},${b}`)!;
    for (const [da, db, guide] of steps) {
      const key = `${a + da},${b + db}`;
      if (!cells.has(key) || placed.has(key)) continue;
      const q = link(a + da, b + db);
      // Vecina hacia adelante: q − from = guía − original; hacia atrás, al revés
      s.constraints.push(da + db > 0 ? { type: "equal_offset", a1: lead, a2: guide, b1: from, b2: q } : { type: "equal_offset", a1: lead, a2: guide, b1: q, b2: from });
    }
  }
  return undefined;
}

/** Borra una entidad, sus restricciones y los puntos que quedan sueltos */
export function removeEntity(s: Sketch, id: number): void {
  const e = s.entities.find((x) => x.id === id);
  if (!e) return;
  s.entities = s.entities.filter((x) => x.id !== id);
  const pointsOf = geometryPoints;
  const mentions = constraintMentions;
  s.constraints = s.constraints.filter((c) => !mentions(c, new Set([id])));
  // Las anclas de textos y los centros de patrones circulares se quedan
  const anchors = new Set((s.texts ?? []).map((t) => t.anchor));
  for (const p of s.patterns ?? []) if (p.spec.kind === "circular") anchors.add(p.spec.center);
  const loose = pointsOf(e.geometry).filter((p) => p !== s.origin && !anchors.has(p) && !s.entities.some((x) => pointsOf(x.geometry).includes(p)));
  s.points = s.points.filter((p) => !loose.includes(p.id));
  s.constraints = s.constraints.filter((c) => !mentions(c, new Set(loose)));
  // Una arista usada deja de estarlo con su entidad
  if (s.uses) s.uses = s.uses.filter((u) => u.entity !== id);
  // Los textos se quedan con lo que les queda
  for (const t of s.texts ?? []) {
    t.entities = t.entities.filter((x) => x !== id);
    t.points = t.points.filter((p) => !loose.includes(p));
    if (t.style?.path === id) delete t.style.path;
  }
  // Un patrón sin nada de lo suyo (ni original ni copias) se olvida
  if (s.patterns) {
    const alive = new Set(s.entities.map((x) => x.id));
    s.patterns = s.patterns.filter((p) => [...p.source, ...p.owned].some((x) => alive.has(x)));
    if (!s.patterns.length) delete s.patterns;
  }
}

/**
 * Punto que no usa ninguna entidad, texto ni patrón (el primer clic de una
 * línea que se canceló): no se dibuja como entidad ni se puede elegir para borrar
 */
export function isLoosePoint(s: Sketch, id: number): boolean {
  if (id === s.origin || !s.points.some((p) => p.id === id)) return false;
  if ((s.texts ?? []).some((t) => t.anchor === id || t.points.includes(id))) return false;
  if ((s.patterns ?? []).some((p) => p.spec.kind === "circular" && p.spec.center === id)) return false;
  return !s.entities.some((e) => geometryPoints(e.geometry).includes(id));
}

/** Borra el punto (y lo que lo nombra) si quedó suelto; dice si lo borró */
export function removeLoosePoint(s: Sketch, id: number): boolean {
  if (!isLoosePoint(s, id)) return false;
  s.points = s.points.filter((p) => p.id !== id);
  s.constraints = s.constraints.filter((c) => !constraintMentions(c, [id]));
  return true;
}

/** Borra todos los puntos sueltos */
export function removeLoosePoints(s: Sketch): void {
  for (const p of [...s.points]) removeLoosePoint(s, p.id);
}

/** Líneas que llegan a un punto (para redondear esquinas) */
export function linesAt(s: Sketch, point: number): SketchEntity[] {
  return s.entities.filter((e) => e.geometry.type === "line" && (e.geometry.start === point || e.geometry.end === point));
}

/**
 * Redondea la esquina entre las dos líneas que comparten `point`: las acorta
 * hasta los puntos de tangencia y pone un arco de radio `r` con su cota.
 * Devuelve un mensaje si no se puede.
 */
/**
 * Opciones de redondeo y chaflán de esquina: `keepCorner` deja la esquina como
 * punto virtual (sobre las dos rectas, para acotar desde ahí; las cotas de
 * largo de las líneas pasan a medir desde ella) y `trim` false deja las
 * líneas enteras (el arco tangente queda apoyado sobre ellas).
 */
export interface CornerOptions {
  keepCorner?: boolean;
  trim?: boolean;
}

/** La esquina pasa a ser un punto virtual sobre las dos rectas; el largo de cada línea, la distancia desde ella */
function keepVirtualCorner(s: Sketch, point: number, lines: SketchEntity[], far: number[]) {
  s.constraints = s.constraints.map((k) => {
    const i = k.type === "length" ? lines.findIndex((l) => l.id === k.line) : -1;
    return i >= 0 && k.type === "length" ? ({ type: "distance", a: point, b: far[i], value: k.value, ...(k.opts ? { opts: k.opts } : {}) } as SketchConstraint) : k;
  });
  for (const l of lines) s.constraints.push({ type: "point_on_line", point, line: l.id });
}

export function filletCorner(s: Sketch, point: number, r: number, opts: CornerOptions = {}): string | undefined {
  const keep = opts.keepCorner !== false;
  const trim = opts.trim !== false;
  const lines = linesAt(s, point);
  if (lines.length !== 2) return tr("La esquina debe unir exactamente dos líneas");
  const pos = (id: number): P2 => {
    const p = s.points.find((q) => q.id === id)!;
    return [p.x, p.y];
  };
  const P = pos(point);
  const other = (e: SketchEntity) => {
    const g = e.geometry as { start: number; end: number };
    return g.start === point ? g.end : g.start;
  };
  const [A, B] = [pos(other(lines[0])), pos(other(lines[1]))];
  const unit = (v: P2): P2 => {
    const l = Math.hypot(v[0], v[1]);
    return [v[0] / l, v[1] / l];
  };
  const u = unit([A[0] - P[0], A[1] - P[1]]);
  const v = unit([B[0] - P[0], B[1] - P[1]]);
  const cos = Math.max(-1, Math.min(1, u[0] * v[0] + u[1] * v[1]));
  const half = Math.acos(cos) / 2;
  if (half < 1e-3 || Math.PI / 2 - half < 1e-3) return tr("Las líneas están alineadas");
  const t = r / Math.tan(half);
  if (t >= Math.hypot(A[0] - P[0], A[1] - P[1]) || t >= Math.hypot(B[0] - P[0], B[1] - P[1])) return tr("El radio no entra en esas líneas");
  const bis = unit([u[0] + v[0], u[1] + v[1]]);
  const d = r / Math.sin(half);
  const T1: P2 = [P[0] + u[0] * t, P[1] + u[1] * t];
  const T2: P2 = [P[0] + v[0] * t, P[1] + v[1] * t];
  const C: P2 = [P[0] + bis[0] * d, P[1] + bis[1] * d];
  const t1 = addPoint(s, T1);
  const t2 = addPoint(s, T2);
  const c = addPoint(s, C);
  const far = [other(lines[0]), other(lines[1])];
  if (trim)
    for (const [line, tp] of [[lines[0], t1], [lines[1], t2]] as const) {
      const g = line.geometry as { start: number; end: number };
      if (g.start === point) g.start = tp;
      else g.end = tp;
    }
  // Arco antihorario por el lado corto
  const cross = (T1[0] - C[0]) * (T2[1] - C[1]) - (T1[1] - C[1]) * (T2[0] - C[0]);
  const arc = addEntity(s, cross > 0 ? { type: "arc", center: c, start: t1, end: t2 } : { type: "arc", center: c, start: t2, end: t1 });
  if (!trim) {
    // Sin recortar: el arco apoyado sobre las líneas enteras
    s.constraints.push({ type: "point_on_line", point: t1, line: lines[0].id }, { type: "point_on_line", point: t2, line: lines[1].id });
  } else if (keep) {
    // La esquina queda como punto virtual (con lo que la acotaba)
    keepVirtualCorner(s, point, lines, far);
  } else {
    // La esquina vieja desaparece con sus restricciones
    s.constraints = s.constraints.filter((k) => !constraintMentions(k, [point]));
    if (!s.entities.some((e) => geometryPoints(e.geometry).includes(point))) s.points = s.points.filter((q) => q.id !== point);
    // Las líneas quedaron más cortas: sus cotas de largo ya no valen
    s.constraints = s.constraints.filter((k) => !(k.type === "length" && (k.line === lines[0].id || k.line === lines[1].id)));
  }
  s.constraints.push({ type: "tangent", a: lines[0].id, b: arc }, { type: "tangent", a: lines[1].id, b: arc }, { type: "radius", entity: arc, value: r });
  return undefined;
}

/**
 * Parte la línea `lineId` en el punto `point` (que debe estar sobre ella): dos
 * líneas que lo comparten, así las regiones se cierran en ese cruce. Copia
 * horizontal/vertical (o deja las dos mitades paralelas: alineadas, porque
 * comparten el punto); la cota de largo de la línea entera pasa a ser la
 * distancia entre sus extremos. Devuelve la mitad nueva.
 */
/**
 * Tramos nuevos que salieron de partir una línea durante un cambio (no son
 * dibujo nuevo: la simetría dinámica no los refleja)
 */
export const splitRests = new WeakMap<Sketch, Set<number>>();

export function splitLineAt(s: Sketch, lineId: number, point: number): number | undefined {
  const line = s.entities.find((e) => e.id === lineId);
  if (!line || line.geometry.type !== "line") return;
  const g = line.geometry;
  if (g.start === point || g.end === point) return;
  const [start, oldEnd] = [g.start, g.end];
  g.end = point;
  const rest = addEntity(s, { type: "line", start: point, end: oldEnd });
  inheritMarks(s, line, rest);
  if (!splitRests.has(s)) splitRests.set(s, new Set());
  splitRests.get(s)!.add(rest);
  let axis = false;
  for (const k of [...s.constraints]) {
    if ((k.type === "horizontal" || k.type === "vertical") && k.line === lineId) {
      s.constraints.push({ type: k.type, line: rest });
      axis = true;
    }
  }
  if (!axis) s.constraints.push({ type: "parallel", a: lineId, b: rest });
  // En el lugar (mismo índice): la fórmula vinculada sigue valiendo
  s.constraints.forEach((k, i) => {
    if (k.type === "length" && k.line === lineId) {
      const expr = (k as { expr?: string }).expr;
      s.constraints[i] = { type: "distance", a: start, b: oldEnd, value: k.value, ...(k.reference ? { reference: true } : {}), ...(expr ? { expr } : {}) } as SketchConstraint;
    }
  });
  // El punto ya es extremo compartido: no necesita "punto en línea"
  s.constraints = s.constraints.filter((k) => !(k.type === "point_on_line" && k.point === point && k.line === lineId));
  return rest;
}

/**
 * Recorta una línea: quita el tramo entre cruces (con otras líneas, círculos
 * o arcos) donde cayó el clic `p`. Los extremos nuevos quedan pegados a la
 * curva que cruzan. Devuelve un mensaje si no hay nada que recortar.
 */
export function trimLine(s: Sketch, lineId: number, p: P2, limits: TrimLimits = []): string | undefined {
  const line = s.entities.find((e) => e.id === lineId);
  if (!line || line.geometry.type !== "line") return tr("Solo se recortan líneas");
  const g = line.geometry;
  const pos = (id: number): P2 => {
    const q = s.points.find((x) => x.id === id)!;
    return [q.x, q.y];
  };
  const A = pos(g.start);
  const B = pos(g.end);
  const d: P2 = [B[0] - A[0], B[1] - A[1]];
  const len2 = d[0] * d[0] + d[1] * d[1];
  const eps = 1e-9;
  // Cruces: parámetro sobre la línea y con qué entidad
  const cuts: { t: number; entity: number; kind: Hit["kind"] }[] = [];
  for (const e of s.entities) {
    if (e.id === lineId || e.construction) continue;
    const o = e.geometry;
    if (o.type === "line") {
      const [C, D] = [pos(o.start), pos(o.end)];
      const f: P2 = [D[0] - C[0], D[1] - C[1]];
      const den = d[0] * f[1] - d[1] * f[0];
      if (Math.abs(den) < eps) continue;
      const t = ((C[0] - A[0]) * f[1] - (C[1] - A[1]) * f[0]) / den;
      const u = ((C[0] - A[0]) * d[1] - (C[1] - A[1]) * d[0]) / den;
      if (t > eps && t < 1 - eps && u >= -eps && u <= 1 + eps) cuts.push({ t, entity: e.id, kind: "line" });
    } else if (o.type === "circle" || o.type === "arc") {
      const c = pos(o.center);
      const r = o.type === "circle" ? o.radius : Math.hypot(pos(o.start)[0] - c[0], pos(o.start)[1] - c[1]);
      const m: P2 = [A[0] - c[0], A[1] - c[1]];
      const b = 2 * (m[0] * d[0] + m[1] * d[1]);
      const cc = m[0] * m[0] + m[1] * m[1] - r * r;
      const disc = b * b - 4 * len2 * cc;
      if (disc < 0) continue;
      for (const t of [(-b - Math.sqrt(disc)) / (2 * len2), (-b + Math.sqrt(disc)) / (2 * len2)]) {
        if (t <= eps || t >= 1 - eps) continue;
        if (o.type === "arc") {
          // ¿El cruce cae dentro del barrido del arco?
          const q: P2 = [A[0] + t * d[0] - c[0], A[1] + t * d[1] - c[1]];
          const a0 = Math.atan2(pos(o.start)[1] - c[1], pos(o.start)[0] - c[0]);
          let sweep = Math.atan2(pos(o.end)[1] - c[1], pos(o.end)[0] - c[0]) - a0;
          while (sweep <= 0) sweep += 2 * Math.PI;
          let a = Math.atan2(q[1], q[0]) - a0;
          while (a < 0) a += 2 * Math.PI;
          if (a > sweep) continue;
        }
        cuts.push({ t, entity: e.id, kind: "circle" });
      }
    } else {
      const pl = freeCurveLine(s, o);
      if (pl) for (const t of limitsOnLine(A, d, [pl])) if (t > eps && t < 1 - eps) cuts.push({ t, entity: e.id, kind: "curve" });
    }
  }
  for (const t of limitsOnLine(A, d, limits)) if (t > eps && t < 1 - eps) cuts.push({ t, entity: -1, kind: "line" });
  if (cuts.length === 0) {
    // Sin cruces: el tramo entero se va
    removeEntity(s, lineId);
    return undefined;
  }
  cuts.sort((x, y) => x.t - y.t);
  const tc = ((p[0] - A[0]) * d[0] + (p[1] - A[1]) * d[1]) / len2;
  const before = [...cuts].reverse().find((c) => c.t < tc);
  const after = cuts.find((c) => c.t > tc);
  const at = (c: { t: number }): P2 => [A[0] + c.t * d[0], A[1] + c.t * d[1]];
  // Las líneas cruzadas se parten en el punto (cierra regiones); en curvas, pegado
  const stick = (point: number, c: Hit) => stickOrFix(s, point, c);
  if (before && after) {
    // Tramo del medio: la línea queda partida en dos
    const p1 = addPoint(s, at(before));
    const p2 = addPoint(s, at(after));
    const oldEnd = g.end;
    g.end = p1;
    const rest = addEntity(s, { type: "line", start: p2, end: oldEnd });
    inheritMarks(s, line, rest);
    stick(p1, before);
    stick(p2, after);
    // Horizontal/vertical valen para las dos partes
    for (const k of [...s.constraints]) {
      if ((k.type === "horizontal" || k.type === "vertical") && k.line === lineId) s.constraints.push({ type: k.type, line: rest });
    }
    // Cotas de largo de la línea entera ya no tienen sentido
    s.constraints = s.constraints.filter((k) => !(k.type === "length" && k.line === lineId));
  } else if (after) {
    const np = addPoint(s, at(after));
    g.start = np;
    stick(np, after);
    s.constraints = s.constraints.filter((k) => !(k.type === "length" && k.line === lineId));
  } else if (before) {
    const np = addPoint(s, at(before));
    g.end = np;
    stick(np, before);
    s.constraints = s.constraints.filter((k) => !(k.type === "length" && k.line === lineId));
  }
  // Puntos que quedaron sueltos
  const used = new Set(s.entities.flatMap((e) => geometryPoints(e.geometry)));
  const loose = new Set(s.points.filter((q) => !used.has(q.id) && q.id !== s.origin).map((q) => q.id));
  s.points = s.points.filter((q) => !loose.has(q.id));
  s.constraints = s.constraints.filter((k) => !constraintMentions(k, loose));
  return undefined;
}

/**
 * Equidistante de lo elegido a distancia `d` (positiva = hacia afuera):
 * círculos concéntricos (mismo centro) y lazos cerrados de líneas como
 * polígono paralelo (horizontal/vertical se copian; si no, paralelas). Con
 * `dim`, cada copia queda atada a lo suyo por una cota de equidistante.
 * Devuelve un mensaje si algo no se pudo.
 */
export function offsetEntities(s: Sketch, regions: Region[], ids: number[], d: number, dim = true): string | undefined {
  const pos = (id: number): P2 => {
    const q = s.points.find((x) => x.id === id)!;
    return [q.x, q.y];
  };
  const done = new Set<number>();
  let skipped = 0;
  for (const id of ids) {
    if (done.has(id)) continue;
    const e = s.entities.find((x) => x.id === id);
    if (!e) continue;
    if (e.geometry.type === "circle") {
      const r = e.geometry.radius + d;
      if (r <= 0) {
        skipped++;
        continue;
      }
      const copy = addEntity(s, { type: "circle", center: e.geometry.center, radius: r });
      if (dim) s.constraints.push({ type: "offset", pairs: [[id, copy]], value: +Math.abs(d).toFixed(6) });
      done.add(id);
      continue;
    }
    // El lazo cerrado que contiene la entidad, solo de líneas
    const loop = regions.flatMap((r) => [r.outer, ...r.holes]).find((l) => l.pieces.some((p) => p.entity === id));
    if (!loop || loop.pieces.some((p) => s.entities.find((x) => x.id === p.entity)?.geometry.type !== "line")) {
      skipped++;
      continue;
    }
    // Vértices en el orden del lazo (antihorario) y aristas desplazadas
    const verts: P2[] = loop.pieces.map((p) => {
      const g = s.entities.find((x) => x.id === p.entity)!.geometry as { start: number; end: number };
      return pos(p.reversed ? g.end : g.start);
    });
    const n = verts.length;
    const lines = verts.map((a, i) => {
      const b = verts[(i + 1) % n];
      const len = Math.hypot(b[0] - a[0], b[1] - a[1]);
      const nx = (b[1] - a[1]) / len;
      const ny = -(b[0] - a[0]) / len;
      // Antihorario: la normal saliente es la derecha del recorrido
      return { a: [a[0] + nx * d, a[1] + ny * d] as P2, dir: [(b[0] - a[0]) / len, (b[1] - a[1]) / len] as P2 };
    });
    const corner = (l1: (typeof lines)[0], l2: (typeof lines)[0]): P2 => {
      const den = l1.dir[0] * l2.dir[1] - l1.dir[1] * l2.dir[0];
      if (Math.abs(den) < 1e-12) return l2.a;
      const t = ((l2.a[0] - l1.a[0]) * l2.dir[1] - (l2.a[1] - l1.a[1]) * l2.dir[0]) / den;
      return [l1.a[0] + l1.dir[0] * t, l1.a[1] + l1.dir[1] * t];
    };
    const pts = lines.map((l, i) => addPoint(s, corner(lines[(i + n - 1) % n], l)));
    const pairs: [number, number][] = [];
    loop.pieces.forEach((piece, i) => {
      const line = addEntity(s, { type: "line", start: pts[i], end: pts[(i + 1) % n] });
      let axis = false;
      for (const k of [...s.constraints]) {
        if ((k.type === "horizontal" || k.type === "vertical") && k.line === piece.entity) {
          s.constraints.push({ type: k.type, line });
          axis = true;
        }
      }
      if (!axis) s.constraints.push({ type: "parallel", a: piece.entity, b: line });
      pairs.push([piece.entity, line]);
      done.add(piece.entity);
    });
    if (dim) s.constraints.push({ type: "offset", pairs, value: +Math.abs(d).toFixed(6) });
  }
  return skipped ? tr("Algunas entidades no se pudieron desplazar (solo círculos y lazos cerrados de líneas)") : undefined;
}

// ─── Geometría de sketch: cruces, recortes, extensiones ───────────────────

/** Con qué se cortó: línea (se parte en el punto), círculo o arco, u otra curva (spline, elipse) */
export type Hit = { entity: number; kind: "line" | "circle" | "curve" };

function pointOf(s: Sketch, id: number): P2 {
  const q = s.points.find((x) => x.id === id)!;
  return [q.x, q.y];
}

/** Centro y radio de un círculo o arco; barrido y ángulo inicial si es arco */
function circleOf(s: Sketch, g: Geometry): { c: P2; r: number; a0?: number; sweep?: number } | undefined {
  if (g.type === "circle") return { c: pointOf(s, g.center), r: g.radius };
  if (g.type === "arc") {
    const [c, a, b] = [pointOf(s, g.center), pointOf(s, g.start), pointOf(s, g.end)];
    const a0 = Math.atan2(a[1] - c[1], a[0] - c[0]);
    let sweep = Math.atan2(b[1] - c[1], b[0] - c[0]) - a0;
    while (sweep <= 1e-12) sweep += 2 * Math.PI;
    return { c, r: Math.hypot(a[0] - c[0], a[1] - c[1]), a0, sweep };
  }
  return undefined;
}

/** Ángulo relativo al inicio del arco, en [0, 2π) */
function relAngle(p: P2, c: P2, a0: number): number {
  let t = Math.atan2(p[1] - c[1], p[0] - c[0]) - a0;
  while (t < 0) t += 2 * Math.PI;
  while (t >= 2 * Math.PI) t -= 2 * Math.PI;
  return t;
}

/** Puntos donde las demás entidades (no de construcción) cruzan un círculo o arco */
function crossingsOnCircle(s: Sketch, id: number, c: P2, r: number): { p: P2; hit: Hit }[] {
  const out: { p: P2; hit: Hit }[] = [];
  for (const e of s.entities) {
    if (e.id === id || e.construction) continue;
    const g = e.geometry;
    if (g.type === "line") {
      const [A, B] = [pointOf(s, g.start), pointOf(s, g.end)];
      const d: P2 = [B[0] - A[0], B[1] - A[1]];
      const m: P2 = [A[0] - c[0], A[1] - c[1]];
      const qa = d[0] * d[0] + d[1] * d[1];
      const qb = 2 * (m[0] * d[0] + m[1] * d[1]);
      const qc = m[0] * m[0] + m[1] * m[1] - r * r;
      const disc = qb * qb - 4 * qa * qc;
      if (disc < 0 || qa === 0) continue;
      for (const u of [(-qb - Math.sqrt(disc)) / (2 * qa), (-qb + Math.sqrt(disc)) / (2 * qa)]) {
        if (u >= -1e-9 && u <= 1 + 1e-9) out.push({ p: [A[0] + u * d[0], A[1] + u * d[1]], hit: { entity: e.id, kind: "line" } });
      }
    } else {
      const pl = freeCurveLine(s, g);
      if (pl) {
        for (const p of limitsOnCircle(c, r, [pl])) out.push({ p, hit: { entity: e.id, kind: "curve" } });
        continue;
      }
      const o = circleOf(s, g);
      if (!o) continue;
      const dx = o.c[0] - c[0];
      const dy = o.c[1] - c[1];
      const dd = Math.hypot(dx, dy);
      if (dd < 1e-12 || dd > r + o.r || dd < Math.abs(r - o.r)) continue;
      const a = (r * r - o.r * o.r + dd * dd) / (2 * dd);
      const h = Math.sqrt(Math.max(0, r * r - a * a));
      const base: P2 = [c[0] + (a * dx) / dd, c[1] + (a * dy) / dd];
      for (const sgn of h > 1e-12 ? [1, -1] : [1]) {
        const p: P2 = [base[0] - (sgn * h * dy) / dd, base[1] + (sgn * h * dx) / dd];
        if (o.sweep !== undefined && relAngle(p, o.c, o.a0!) > o.sweep + 1e-9) continue;
        out.push({ p, hit: { entity: e.id, kind: "circle" } });
      }
    }
  }
  return out;
}

/** Vértice, centro o medio de una arista del sólido: el punto queda fijo ahí */
export const isSolidPoint = (snap: Snap) => snap.kind === "solid_vertex" || snap.kind === "solid_center" || snap.kind === "solid_midpoint";

/**
 * Punto para un anclaje (ver `sketchSnap.infer`): el existente, o uno nuevo
 * con la restricción que corresponde. Punto medio: parte la línea y deja las
 * dos mitades iguales. Cuadrante: sobre la curva y alineado con el centro.
 * Intersección: sobre las dos curvas. Alineado: a la misma altura o en la
 * misma vertical que esos puntos. La dirección (paralela, perpendicular,
 * tangente) la pone la herramienta Línea, que crea la línea.
 * Sobre una línea: la parte (así cierra regiones). Sobre una curva: punto en
 * círculo. Vértice, centro o medio del sólido: fijo en esa posición (no sigue
 * al sólido si cambia). Sobre una arista recta del sólido: sobre una línea de
 * construcción fija en sus extremos (se desliza a lo largo de la arista, no se
 * sale de ella); sobre una arista curva: fijo ahí.
 * `from`: de dónde viene el tramo que se dibuja; si va a lo largo de la línea
 * (encima de ella), no la parte: el punto queda en su medio o sobre ella.
 */
export function placeSnap(s: Sketch, snap: Snap, from?: P2): number {
  if (snap.id !== undefined && s.points.some((q) => q.id === snap.id)) return snap.id;
  /** El tramo de `from` al punto va encima de la línea `id` */
  const along = (id: number | undefined) => {
    const g = id === undefined || !from ? undefined : s.entities.find((x) => x.id === id)?.geometry;
    if (g?.type !== "line" || !from) return false;
    const [a, b] = [pointOf(s, g.start), pointOf(s, g.end)];
    const l = Math.hypot(b[0] - a[0], b[1] - a[1]);
    if (l < 1e-12 || Math.hypot(snap.p[0] - from[0], snap.p[1] - from[1]) < 1e-12) return false;
    const off = Math.abs((b[0] - a[0]) * (from[1] - a[1]) - (b[1] - a[1]) * (from[0] - a[0])) / l;
    return off <= 1e-7 * Math.max(1, l, Math.hypot(from[0], from[1]));
  };
  const id = addPoint(s, snap.p);
  if (snap.align?.h !== undefined) s.constraints.push({ type: "horizontal_points", a: snap.align.h, b: id });
  if (snap.align?.v !== undefined) s.constraints.push({ type: "vertical_points", a: snap.align.v, b: id });
  if (isSolidPoint(snap) || snap.kind === "on_edge") {
    solidAnchor(s, id, snap);
    return id;
  }
  // Guías del arco (tangente, radial): no hay restricción de punto que las exprese, queda libre sobre la guía
  if (snap.kind === "guide_tangent" || snap.kind === "guide_radial") return id;
  // Prolongación y cruce de guías: sobre la recta de cada línea prolongada (sin partirla)
  // y, en el cruce con geometría, sobre ella (la línea sí se parte como en un cruce normal)
  if (snap.kind === "extension" || snap.kind === "guide_cross") {
    for (const l of snap.kind === "extension" ? [snap.entity] : snap.ext ?? []) if (l !== undefined) s.constraints.push({ type: "point_on_line", point: id, line: l });
    if (snap.kind === "guide_cross" && snap.entity !== undefined && !(snap.ext ?? []).includes(snap.entity)) {
      const g = s.entities.find((x) => x.id === snap.entity)?.geometry;
      if (g?.type === "line") stickTo(s, id, { entity: snap.entity, kind: "line" });
      else if (g?.type === "circle" || g?.type === "arc") s.constraints.push({ type: "point_on_circle", point: id, circle: snap.entity });
      else if (g) s.constraints.push({ type: "point_on_curve", point: id, curve: snap.entity });
    }
    return id;
  }
  const e = snap.entity;
  if (e === undefined) return id;
  if (snap.kind === "midpoint" && along(e)) {
    s.constraints.push({ type: "midpoint", point: id, line: e });
    return id;
  }
  if (snap.kind === "midpoint") {
    const g = s.entities.find((x) => x.id === e)?.geometry;
    // La línea pudo partirse con otro punto de la misma forma: entonces solo "sobre"
    const mid = g?.type === "line" ? [(pointOf(s, g.start)[0] + pointOf(s, g.end)[0]) / 2, (pointOf(s, g.start)[1] + pointOf(s, g.end)[1]) / 2] : undefined;
    if (mid && Math.hypot(mid[0] - snap.p[0], mid[1] - snap.p[1]) <= 1e-9 * Math.max(1, Math.hypot(snap.p[0], snap.p[1]))) {
      const rest = splitLineAt(s, e, id);
      if (rest !== undefined) s.constraints.push({ type: "equal", a: e, b: rest });
      return id;
    }
    stickTo(s, id, { entity: e, kind: "line" });
    return id;
  }
  if (snap.kind === "quadrant") {
    const g = s.entities.find((x) => x.id === e)?.geometry;
    s.constraints.push({ type: "point_on_circle", point: id, circle: e });
    if (g?.type === "circle" || g?.type === "arc") {
      const q = snap.quadrant ?? 0;
      s.constraints.push({ type: q % 2 === 0 ? "horizontal_points" : "vertical_points", a: g.center, b: id });
    }
    return id;
  }
  if (snap.kind === "intersection") {
    // Sobre las dos curvas: las líneas se parten ahí (cierra regiones)
    for (const c of [e, snap.other]) {
      const g = s.entities.find((x) => x.id === c)?.geometry;
      if (c !== undefined && along(c)) s.constraints.push({ type: "point_on_line", point: id, line: c });
      else if (c !== undefined && g) stickTo(s, id, { entity: c, kind: g.type === "line" ? "line" : g.type === "circle" || g.type === "arc" ? "circle" : "curve" });
    }
    return id;
  }
  if (snap.kind === "on_line" && along(e)) s.constraints.push({ type: "point_on_line", point: id, line: e });
  else if (snap.kind === "on_line") stickTo(s, id, { entity: e, kind: "line" });
  else if (snap.kind === "on_circle") s.constraints.push({ type: "point_on_circle", point: id, circle: e });
  else if (snap.kind === "on_curve") s.constraints.push({ type: "point_on_curve", point: id, curve: e });
  return id;
}

/**
 * Ancla el punto a lo del sólido (o de otro sketch) que marca el anclaje:
 * vértice, medio o centro, fijo ahí; sobre una arista recta, sobre una guía
 * de construcción; sobre una curva, fijo ahí. `linkAnchor` (en la interfaz)
 * después lo liga a la arista de verdad, para que siga los cambios.
 */
export function solidAnchor(s: Sketch, id: number, snap: Snap) {
  if (snap.kind === "on_edge" && snap.edgeLine) s.constraints.push({ type: "point_on_line", point: id, line: edgeGuide(s, snap.edgeLine) });
  else s.constraints.push({ type: "fixed", point: id, x: snap.p[0], y: snap.p[1] });
}

/**
 * Liga un punto anclado al sólido (o a otro sketch) a lo de verdad, para que
 * siga los cambios: trae `curve` (la arista o entidad proyectada, ligada con
 * `link`) como curva de construcción, o usa la que ya estaba ligada a lo
 * mismo, y cambia el ancla provisoria (fijo, o sobre la guía) por la relación
 * con ella: coincidente con su punta o su centro, en su medio, o sobre ella.
 * Si el ancla provisoria ya no está (se deshizo, se borró), no hace nada.
 */
export function linkAnchor(s: Sketch, point: number, snap: Snap, curve: Projected, link: Omit<SketchUse, "entity">, removed?: number[]): boolean {
  if (!s.points.some((x) => x.id === point)) return false;
  const before = s.constraints.slice();
  const tol = 1e-6 * Math.max(1, Math.hypot(snap.p[0], snap.p[1]));
  const at = (c: SketchConstraint) => c.type === "fixed" && c.point === point && Math.abs(c.x - snap.p[0]) <= tol && Math.abs(c.y - snap.p[1]) <= tol;
  const guideOf = (c: SketchConstraint) =>
    c.type === "point_on_line" && c.point === point && !!snap.edgeLine && isEdgeGuide(s, c.line, snap.edgeLine) ? c.line : undefined;
  const k = s.constraints.findIndex((c) => at(c) || guideOf(c) !== undefined);
  if (k < 0) return false;
  // Qué relación sale con esa curva (antes de traerla: si no hay ninguna, queda como está)
  const kind = snap.kind;
  const ok =
    kind === "solid_vertex" ? curve.kind !== "circle" && curve.kind !== "ellipse" :
    kind === "solid_center" ? curve.kind === "circle" || curve.kind === "arc" || curve.kind === "ellipse" :
    kind === "solid_midpoint" ? curve.kind === "line" :
    kind === "on_edge" ? curve.kind !== "point" : false;
  if (!ok) return false;
  const same = (u: SketchUse) => JSON.stringify(u.edge ?? null) === JSON.stringify(link.edge ?? null) && JSON.stringify(u.source ?? null) === JSON.stringify(link.source ?? null);
  const reused = (s.uses ?? []).find((u) => same(u) && s.entities.some((e) => e.id === u.entity))?.entity;
  const entity = reused ?? addProjected(s, [curve], () => link)[0];
  const e = s.entities.find((x) => x.id === entity)!;
  if (reused === undefined) e.construction = true;
  const g = e.geometry;
  const guide = guideOf(s.constraints[k]);
  s.constraints.splice(k, 1);
  if (kind === "solid_vertex") {
    const ends = g.type === "point" ? [g.point] : g.type === "spline" ? [g.points[0], g.points[g.points.length - 1]] : geometryPoints(g).filter((id) => !("center" in g) || id !== g.center);
    const near = ends.reduce((best, id) => (dist2(pointOf(s, id), snap.p) < dist2(pointOf(s, best), snap.p) ? id : best), ends[0]);
    s.constraints.push({ type: "coincident", a: point, b: near });
  } else if (kind === "solid_center" && "center" in g) s.constraints.push({ type: "coincident", a: point, b: g.center });
  else if (kind === "solid_midpoint") s.constraints.push({ type: "midpoint", point, line: entity });
  else if (g.type === "line") s.constraints.push({ type: "point_on_line", point, line: entity });
  else if (g.type === "circle" || g.type === "arc") s.constraints.push({ type: "point_on_circle", point, circle: entity });
  else s.constraints.push({ type: "point_on_curve", point, curve: entity });
  // La guía provisoria sin nadie más encima se va
  if (guide !== undefined && !s.constraints.some((c) => c.type === "point_on_line" && c.line === guide)) {
    const gg = s.entities.find((x) => x.id === guide)?.geometry;
    if (gg?.type === "line") {
      const ends = [gg.start, gg.end];
      s.entities = s.entities.filter((x) => x.id !== guide);
      s.constraints = s.constraints.filter((c) => !(c.type === "fixed" && ends.includes(c.point)));
      s.points = s.points.filter((x) => !ends.includes(x.id) || s.entities.some((y) => geometryPoints(y.geometry).includes(x.id)));
    }
  }
  // Índices (de antes) de lo que se quitó: quien guarda índices de restricciones (las cotas pedidas) se corre
  if (removed) before.forEach((c, i) => !s.constraints.includes(c) && removed.push(i));
  return true;
}

const dist2 = (a: P2, b: P2) => (a[0] - b[0]) ** 2 + (a[1] - b[1]) ** 2;

/** La línea `id` es la guía de construcción de esa arista recta (extremos fijos ahí) */
function isEdgeGuide(s: Sketch, id: number, [a, b]: [P2, P2]): boolean {
  const g = s.entities.find((x) => x.id === id && x.construction)?.geometry;
  if (g?.type !== "line") return false;
  const tol = 1e-6 * Math.max(1, Math.hypot(a[0], a[1]), Math.hypot(b[0], b[1]));
  const fixedAt = (pid: number, p: P2) => s.constraints.some((c) => c.type === "fixed" && c.point === pid && Math.abs(c.x - p[0]) <= tol && Math.abs(c.y - p[1]) <= tol);
  return (fixedAt(g.start, a) && fixedAt(g.end, b)) || (fixedAt(g.start, b) && fixedAt(g.end, a));
}

/** Anclajes que pegan un punto arrastrado al soltarlo (los de dirección o alineación no) */
const DROP_KINDS = new Set<Snap["kind"]>(["point", "origin", "center", "midpoint", "quadrant", "intersection", "on_line", "on_circle", "on_curve", "solid_vertex", "solid_center", "solid_midpoint", "on_edge", "extension", "guide_cross"]);

/**
 * Un punto que ya existía se arrastró y se soltó sobre un anclaje: queda ahí
 * y pegado como si se hubiera dibujado así (coincidente con el punto, sobre
 * la línea o la curva, en su medio, en el cruce, anclado al sólido). No se
 * pega a lo que ya es suyo (su propia línea o curva). Devuelve cuántas
 * restricciones agregó.
 */
export function attachDropped(s: Sketch, point: number, snap: Snap): number {
  const q = s.points.find((x) => x.id === point);
  if (!q || !DROP_KINDS.has(snap.kind) || snap.id === point) return 0;
  const before = s.constraints.length;
  const owns = (eid: number | undefined) => {
    const g = eid === undefined ? undefined : s.entities.find((x) => x.id === eid)?.geometry;
    return !g || geometryPoints(g).includes(point);
  };
  // Cruce de guías: todo o nada (si parte de lo suyo, no se pega a medias)
  if (snap.kind === "guide_cross") {
    const lines = [...(snap.ext ?? []), ...(snap.entity !== undefined ? [snap.entity] : [])];
    if (lines.some((l) => owns(l)) || snap.align?.h === point || snap.align?.v === point) return 0;
    if (snap.align?.h !== undefined) s.constraints.push({ type: "horizontal_points", a: snap.align.h, b: point });
    if (snap.align?.v !== undefined) s.constraints.push({ type: "vertical_points", a: snap.align.v, b: point });
  }
  const on = (eid: number | undefined) => {
    if (owns(eid)) return;
    const g = s.entities.find((x) => x.id === eid)!.geometry;
    if (g.type === "line") s.constraints.push({ type: "point_on_line", point, line: eid! });
    else if (g.type === "circle" || g.type === "arc") s.constraints.push({ type: "point_on_circle", point, circle: eid! });
    else s.constraints.push({ type: "point_on_curve", point, curve: eid! });
  };
  if (snap.id !== undefined && s.points.some((x) => x.id === snap.id)) {
    const other = snap.id;
    // Los dos extremos de una misma curva: juntarlos la aplastaría
    const same = s.entities.some((e) => {
      const ids = geometryPoints(e.geometry);
      return ids.includes(point) && ids.includes(other);
    });
    const already = s.constraints.some((c) => c.type === "coincident" && ((c.a === point && c.b === other) || (c.a === other && c.b === point)));
    if (!same && !already) s.constraints.push({ type: "coincident", a: point, b: other });
  } else if (isSolidPoint(snap) || snap.kind === "on_edge") solidAnchor(s, point, snap);
  else if (snap.kind === "midpoint") {
    if (!owns(snap.entity)) s.constraints.push({ type: "midpoint", point, line: snap.entity! });
  } else if (snap.kind === "quadrant") {
    const g = s.entities.find((x) => x.id === snap.entity)?.geometry;
    if (!owns(snap.entity) && (g?.type === "circle" || g?.type === "arc")) {
      s.constraints.push({ type: "point_on_circle", point, circle: snap.entity! });
      s.constraints.push({ type: (snap.quadrant ?? 0) % 2 === 0 ? "horizontal_points" : "vertical_points", a: g.center, b: point });
    }
  } else if (snap.kind === "intersection") {
    on(snap.entity);
    on(snap.other);
  } else if (snap.kind === "guide_cross") {
    for (const l of snap.ext ?? []) on(l);
    if (!(snap.ext ?? []).includes(snap.entity ?? -1)) on(snap.entity);
  } else on(snap.entity);
  const added = s.constraints.length - before;
  if (added > 0) [q.x, q.y] = snap.p;
  return added;
}

/**
 * Línea de construcción sobre una arista recta del sólido (extremos fijos):
 * la que ya está para esa arista o una nueva. Así varios puntos sobre la misma
 * arista comparten una sola guía.
 */
function edgeGuide(s: Sketch, [a, b]: [P2, P2]): number {
  const old = s.entities.find((x) => isEdgeGuide(s, x.id, [a, b]));
  if (old) return old.id;
  const [pa, pb] = [addPoint(s, a), addPoint(s, b)];
  s.constraints.push({ type: "fixed", point: pa, x: a[0], y: a[1] }, { type: "fixed", point: pb, x: b[0], y: b[1] });
  const line = addEntity(s, { type: "line", start: pa, end: pb });
  s.entities.find((x) => x.id === line)!.construction = true;
  return line;
}

/**
 * Deja el punto nuevo sobre lo que cruza: parte la línea o lo pega a la curva.
 * Si la línea ya se partió antes (dos cruces sobre el mismo lado), se parte el
 * tramo que de verdad contiene el punto.
 */
/** Polilínea de una spline (por puntos o por polos) o una elipse (entera o arco); nada para lo demás */
export function freeCurveLine(s: Sketch, g: Geometry): P2[] | undefined {
  const at = (id: number): P2 | undefined => {
    const q = s.points.find((x) => x.id === id);
    return q && [q.x, q.y];
  };
  if (g.type === "spline") return splineOf(g, at);
  if (g.type === "ellipse") {
    const [c, a, b] = [at(g.center), at(g.major), at(g.minor)];
    return c && a && b ? ellipsePolyline(c, a, b) : undefined;
  }
  if (g.type === "bspline" || g.type === "ellipse_arc") return curvePolyline(g, at);
  return undefined;
}

/**
 * Límites de afuera para recortar y extender (las líneas de las vistas del
 * plano, en coordenadas del sketch): polilíneas que cortan pero no son del
 * sketch. Un punto que cae en uno queda fijo (`entity` −1 en el `Hit`).
 */
export type TrimLimits = P2[][];
const OUTSIDE: Hit = { entity: -1, kind: "line" };

/** Parámetros t de A + t·d donde la recta cruza los tramos de los límites */
function limitsOnLine(A: P2, d: P2, limits: TrimLimits): number[] {
  const out: number[] = [];
  for (const poly of limits)
    for (let i = 0; i + 1 < poly.length; i++) {
      const [C, D] = [poly[i], poly[i + 1]];
      const f: P2 = [D[0] - C[0], D[1] - C[1]];
      const den = d[0] * f[1] - d[1] * f[0];
      if (Math.abs(den) < 1e-12) continue;
      const t = ((C[0] - A[0]) * f[1] - (C[1] - A[1]) * f[0]) / den;
      const u = ((C[0] - A[0]) * d[1] - (C[1] - A[1]) * d[0]) / den;
      if (u >= -1e-9 && u <= 1 + 1e-9) out.push(t);
    }
  return out;
}

/** Puntos donde los tramos de los límites cruzan el círculo (c, r) */
function limitsOnCircle(c: P2, r: number, limits: TrimLimits): P2[] {
  const out: P2[] = [];
  for (const poly of limits)
    for (let i = 0; i + 1 < poly.length; i++) {
      const [C, D] = [poly[i], poly[i + 1]];
      const f: P2 = [D[0] - C[0], D[1] - C[1]];
      const m: P2 = [C[0] - c[0], C[1] - c[1]];
      const a = f[0] * f[0] + f[1] * f[1];
      if (a < 1e-18) continue;
      const b = 2 * (m[0] * f[0] + m[1] * f[1]);
      const disc = b * b - 4 * a * (m[0] * m[0] + m[1] * m[1] - r * r);
      if (disc < 0) continue;
      for (const u of [(-b - Math.sqrt(disc)) / (2 * a), (-b + Math.sqrt(disc)) / (2 * a)]) if (u >= 0 && u < 1) out.push([C[0] + u * f[0], C[1] + u * f[1]]);
    }
  return out;
}

/** Pega el punto a lo que cortó; si fue un límite de afuera, queda fijo donde está */
export function stickOrFix(s: Sketch, point: number, hit: Hit) {
  if (hit.entity >= 0) return stickTo(s, point, hit);
  const q = s.points.find((x) => x.id === point);
  if (q) s.constraints.push({ type: "fixed", point, x: q.x, y: q.y });
}

function stickTo(s: Sketch, point: number, hit: Hit) {
  if (hit.kind === "curve") {
    s.constraints.push({ type: "point_on_curve", point, curve: hit.entity });
    return;
  }
  if (hit.kind !== "line") {
    s.constraints.push({ type: "point_on_circle", point, circle: hit.entity });
    return;
  }
  const p = pointOf(s, point);
  const onSegment = (id: number) => {
    const g = s.entities.find((e) => e.id === id)?.geometry;
    if (g?.type !== "line") return Infinity;
    const [a, b] = [pointOf(s, g.start), pointOf(s, g.end)];
    const d: P2 = [b[0] - a[0], b[1] - a[1]];
    const l2 = d[0] * d[0] + d[1] * d[1] || 1;
    const t = ((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l2;
    if (t < -1e-9 || t > 1 + 1e-9) return Infinity;
    return Math.hypot(p[0] - a[0] - t * d[0], p[1] - a[1] - t * d[1]);
  };
  const tol = 1e-6 * Math.max(1, Math.hypot(p[0], p[1]));
  if (onSegment(hit.entity) <= tol) return splitLineAt(s, hit.entity, point);
  // La línea cruzada ya se partió: el tramo que contiene el punto (sin contar
  // las que ya lo tienen como extremo)
  const lines = s.entities.filter(
    (e) => e.geometry.type === "line" && e.geometry.start !== point && e.geometry.end !== point,
  );
  const best = lines.reduce<{ id: number; d: number } | undefined>((acc, e) => {
    const d = onSegment(e.id);
    return d <= tol && (!acc || d < acc.d) ? { id: e.id, d } : acc;
  }, undefined);
  if (best) splitLineAt(s, best.id, point);
  else s.constraints.push({ type: "point_on_line", point, line: hit.entity });
}

/**
 * Recorta un círculo o un arco en el tramo entre cruces donde cayó `p`: el
 * círculo pasa a ser arco; el arco se acorta o se parte en dos. Sin cruces se
 * borra entero.
 */
export function trimCurve(s: Sketch, id: number, p: P2, limits: TrimLimits = []): string | undefined {
  const e = s.entities.find((x) => x.id === id);
  if (!e) return undefined;
  const o = circleOf(s, e.geometry);
  if (!o) return tr("Solo círculos y arcos");
  const g = e.geometry as { center: number };
  const a0 = o.a0 ?? 0;
  const sweep = o.sweep ?? 2 * Math.PI;
  const cuts = [...crossingsOnCircle(s, id, o.c, o.r), ...limitsOnCircle(o.c, o.r, limits).map((p) => ({ p, hit: OUTSIDE }))]
    .map((x) => ({ ...x, t: relAngle(x.p, o.c, a0) }))
    .filter((x) => (o.sweep === undefined ? true : x.t > 1e-9 && x.t < sweep - 1e-9))
    .sort((x, y) => x.t - y.t);
  if (cuts.length === 0) {
    removeEntity(s, id);
    return undefined;
  }
  const tc = relAngle(p, o.c, a0);
  if (e.geometry.type === "circle") {
    if (cuts.length < 2) return tr("El círculo necesita al menos dos cruces para recortarlo");
    // Tramo quitado: entre el último cruce antes del clic y el primero después
    const after = cuts.find((x) => x.t > tc) ?? cuts[0];
    const before = [...cuts].reverse().find((x) => x.t < tc) ?? cuts[cuts.length - 1];
    const ps = addPoint(s, after.p);
    const pe = addPoint(s, before.p);
    e.geometry = { type: "arc", center: g.center, start: ps, end: pe };
    stickOrFix(s, ps, after.hit);
    stickOrFix(s, pe, before.hit);
    return undefined;
  }
  const arc = e.geometry as { center: number; start: number; end: number };
  const before = [...cuts].reverse().find((x) => x.t < tc);
  const after = cuts.find((x) => x.t > tc);
  if (before && after) {
    const pb = addPoint(s, before.p);
    const pa = addPoint(s, after.p);
    const oldEnd = arc.end;
    arc.end = pb;
    inheritMarks(s, e, addEntity(s, { type: "arc", center: arc.center, start: pa, end: oldEnd }));
    stickOrFix(s, pb, before.hit);
    stickOrFix(s, pa, after.hit);
  } else if (after) {
    const pa = addPoint(s, after.p);
    arc.start = pa;
    stickOrFix(s, pa, after.hit);
  } else if (before) {
    const pb = addPoint(s, before.p);
    arc.end = pb;
    stickOrFix(s, pb, before.hit);
  }
  dropLoosePoints(s);
  return undefined;
}

export function dropLoosePoints(s: Sketch) {
  // El origen y las anclas de los textos no son de ninguna entidad, pero se quedan
  const used = new Set([...s.entities.flatMap((e) => geometryPoints(e.geometry)), ...(s.origin !== undefined ? [s.origin] : []), ...(s.texts ?? []).map((t) => t.anchor)]);
  const loose = new Set(s.points.filter((q) => !used.has(q.id)).map((q) => q.id));
  if (loose.size === 0) return;
  s.points = s.points.filter((q) => !loose.has(q.id));
  s.constraints = s.constraints.filter((k) => !constraintIds(k).some((v) => loose.has(v)));
}

/**
 * Alarga una línea por el extremo más cercano a `p` hasta lo primero que
 * cruce (otra línea, círculo o arco). El extremo nuevo queda sobre eso.
 */
export function extendLine(s: Sketch, lineId: number, p: P2, limits: TrimLimits = []): string | undefined {
  const line = s.entities.find((e) => e.id === lineId);
  if (!line || line.geometry.type !== "line") return tr("Solo se extienden líneas");
  const g = line.geometry;
  const [A, B] = [pointOf(s, g.start), pointOf(s, g.end)];
  const atEnd = Math.hypot(p[0] - B[0], p[1] - B[1]) <= Math.hypot(p[0] - A[0], p[1] - A[1]);
  const from = atEnd ? B : A;
  const other = atEnd ? A : B;
  const len = Math.hypot(from[0] - other[0], from[1] - other[1]);
  const d: P2 = [(from[0] - other[0]) / len, (from[1] - other[1]) / len];
  let best: { t: number; hit: Hit } | undefined;
  const consider = (t: number, hit: Hit) => {
    if (t > 1e-9 && (!best || t < best.t)) best = { t, hit };
  };
  for (const e of s.entities) {
    if (e.id === lineId || e.construction) continue;
    const og = e.geometry;
    if (og.type === "line") {
      const [C, D] = [pointOf(s, og.start), pointOf(s, og.end)];
      const f: P2 = [D[0] - C[0], D[1] - C[1]];
      const den = d[0] * f[1] - d[1] * f[0];
      if (Math.abs(den) < 1e-12) continue;
      const t = ((C[0] - from[0]) * f[1] - (C[1] - from[1]) * f[0]) / den;
      const u = ((C[0] - from[0]) * d[1] - (C[1] - from[1]) * d[0]) / den;
      if (u >= -1e-9 && u <= 1 + 1e-9) consider(t, { entity: e.id, kind: "line" });
    } else {
      const pl = freeCurveLine(s, og);
      if (pl) for (const t of limitsOnLine(from, d, [pl])) consider(t, { entity: e.id, kind: "curve" });
      const o = circleOf(s, og);
      if (!o) continue;
      const m: P2 = [from[0] - o.c[0], from[1] - o.c[1]];
      const b = 2 * (m[0] * d[0] + m[1] * d[1]);
      const c = m[0] * m[0] + m[1] * m[1] - o.r * o.r;
      const disc = b * b - 4 * c;
      if (disc < 0) continue;
      for (const t of [(-b - Math.sqrt(disc)) / 2, (-b + Math.sqrt(disc)) / 2]) {
        const q: P2 = [from[0] + t * d[0], from[1] + t * d[1]];
        if (o.sweep !== undefined && relAngle(q, o.c, o.a0!) > o.sweep + 1e-9) continue;
        consider(t, { entity: e.id, kind: "circle" });
      }
    }
  }
  for (const t of limitsOnLine(from, d, limits)) consider(t, OUTSIDE);
  if (!best) return tr("No hay nada en esa dirección hasta donde extender");
  const target: P2 = [from[0] + best.t * d[0], from[1] + best.t * d[1]];
  // Punto nuevo para el extremo (si el viejo lo comparte otra entidad, queda allí)
  const np = addPoint(s, target);
  if (atEnd) g.end = np;
  else g.start = np;
  s.constraints = s.constraints.filter((k) => !(k.type === "length" && k.line === lineId));
  stickOrFix(s, np, best.hit);
  dropLoosePoints(s);
  return undefined;
}

/**
 * Alarga un arco por la punta más cercana a `p`, siguiendo su círculo (mismo
 * centro y radio), hasta lo primero que cruce (o un límite de afuera). La
 * punta nueva queda sobre eso.
 */
export function extendArc(s: Sketch, arcId: number, p: P2, limits: TrimLimits = []): string | undefined {
  const e = s.entities.find((x) => x.id === arcId);
  if (!e || e.geometry.type !== "arc") return tr("Solo se extienden líneas y arcos");
  const g = e.geometry;
  const o = circleOf(s, g)!;
  const [A, B] = [pointOf(s, g.start), pointOf(s, g.end)];
  const atEnd = Math.hypot(p[0] - B[0], p[1] - B[1]) <= Math.hypot(p[0] - A[0], p[1] - A[1]);
  // Cuánto se avanza (en ángulo) desde la punta hasta cada cruce: el fin crece antihorario, el comienzo horario
  const free = 2 * Math.PI - o.sweep!;
  const travel = (q: P2) => (atEnd ? relAngle(q, o.c, Math.atan2(B[1] - o.c[1], B[0] - o.c[0])) : relAngle(A, o.c, Math.atan2(q[1] - o.c[1], q[0] - o.c[0])));
  let best: { t: number; p: P2; hit: Hit } | undefined;
  for (const x of [...crossingsOnCircle(s, arcId, o.c, o.r), ...limitsOnCircle(o.c, o.r, limits).map((q) => ({ p: q, hit: OUTSIDE }))]) {
    const t = travel(x.p);
    if (t > 1e-9 && t < free - 1e-9 && (!best || t < best.t)) best = { t, ...x };
  }
  if (!best) return tr("No hay nada por ese lado del círculo hasta donde extender");
  const np = addPoint(s, best.p);
  if (atEnd) g.end = np;
  else g.start = np;
  s.constraints = s.constraints.filter((k) => !(k.type === "arc_length" && k.arc === arcId));
  stickOrFix(s, np, best.hit);
  dropLoosePoints(s);
  return undefined;
}

/** Extiende lo que haya bajo el clic: una línea o un arco */
export function extendAt(s: Sketch, id: number, p: P2, limits: TrimLimits = []): string | undefined {
  const g = s.entities.find((x) => x.id === id)?.geometry;
  return g?.type === "arc" ? extendArc(s, id, p, limits) : extendLine(s, id, p, limits);
}

/** Recorta lo que haya bajo el clic: líneas, círculos o arcos */
export function trimAt(s: Sketch, id: number, p: P2, limits: TrimLimits = []): string | undefined {
  const e = s.entities.find((x) => x.id === id);
  if (!e) return undefined;
  if (e.geometry.type === "line") return trimLine(s, id, p, limits);
  if (e.geometry.type === "circle" || e.geometry.type === "arc") return trimCurve(s, id, p, limits);
  return tr("Las splines no se recortan");
}

/** Campos numéricos de una restricción que no son ids */
const NOT_IDS = ["value", "degrees", "x", "y"];

/** En la perforación `curve` es una operación, no una entidad */
const notIds = (c: SketchConstraint) => (c.type === "pierce" ? [...NOT_IDS, "curve"] : NOT_IDS);

/** Puntos y entidades que nombra una restricción (para resaltarla) */
export function constraintIds(c: SketchConstraint): number[] {
  const skip = notIds(c);
  return Object.entries(c).flatMap(([k, v]) =>
    skip.includes(k) ? [] : typeof v === "number" ? [v] : k === "entities" && Array.isArray(v) ? (v as number[]) : k === "pairs" && Array.isArray(v) ? (v as number[][]).flat() : [],
  );
}

/** Copia de una restricción con sus ids cambiados por `f` */
export function mapConstraintIds<C extends SketchConstraint>(c: C, f: (id: number) => number): C {
  const k = structuredClone(c) as C & Record<string, unknown>;
  const skip = notIds(c);
  for (const [key, v] of Object.entries(k)) {
    if (skip.includes(key)) continue;
    if (typeof v === "number") (k as Record<string, unknown>)[key] = f(v);
    else if (key === "entities" && Array.isArray(v)) (k as Record<string, unknown>)[key] = (v as number[]).map(f);
    else if (key === "pairs" && Array.isArray(v)) (k as Record<string, unknown>)[key] = (v as number[][]).map((p) => p.map(f));
  }
  return k;
}

/** Si una restricción nombra alguno de los ids */
export function constraintMentions(c: SketchConstraint, ids: Set<number> | number[]): boolean {
  const set = ids instanceof Set ? ids : new Set(ids);
  return constraintIds(c).some((v) => set.has(v));
}

/**
 * Si el dibujo está ligado a algo fijo: el origen, un punto fijo, una entidad
 * bloqueada, una arista del modelo o una perforación (por restricciones o
 * puntos compartidos). Basta con que una parte lo esté; sin dibujo, true.
 */
export function sketchAnchored(s: Sketch): boolean {
  const parent = new Map<number, number>();
  const find = (x: number): number => {
    let r = x;
    while (parent.has(r) && parent.get(r) !== r) r = parent.get(r)!;
    parent.set(x, r);
    return r;
  };
  const join = (ids: number[]) => {
    for (const id of ids.slice(1)) parent.set(find(id), find(ids[0]));
  };
  for (const e of s.entities) join([e.id, ...geometryPoints(e.geometry)]);
  for (const t of s.texts ?? []) join([t.anchor, ...t.entities, ...t.points]);
  const seeds: number[] = [...(s.origin !== undefined ? [s.origin] : []), ...(s.uses ?? []).map((u) => u.entity)];
  for (const c of s.constraints) {
    // Las cotas de referencia no restringen
    if ("reference" in c && c.reference) continue;
    if (c.type === "fixed" || c.type === "pierce") seeds.push(c.point);
    else if (c.type === "lock") seeds.push(c.entity);
    join(constraintIds(c));
  }
  const drawn = s.entities.filter((e) => !e.construction);
  const check = drawn.length > 0 ? drawn : s.entities;
  if (check.length === 0) return true;
  const fixed = new Set(seeds.map(find));
  return check.some((e) => fixed.has(find(e.id)));
}

/**
 * Arco tangente que sale de `start` en la dirección `t` (unitaria) y llega a
 * `end`. Devuelve centro, si va antihorario y la dirección de salida en `end`.
 */
export function tangentArc(start: P2, t: P2, end: P2): { center: P2; ccw: boolean; outDir: P2 } | undefined {
  const n: P2 = [-t[1], t[0]];
  const se: P2 = [start[0] - end[0], start[1] - end[1]];
  const den = 2 * (n[0] * se[0] + n[1] * se[1]);
  if (Math.abs(den) < 1e-12) return undefined; // en línea recta: no hay arco
  const k = -(se[0] * se[0] + se[1] * se[1]) / den;
  const center: P2 = [start[0] + n[0] * k, start[1] + n[1] * k];
  const ccw = k > 0;
  const r: P2 = [end[0] - center[0], end[1] - center[1]];
  const rl = Math.hypot(r[0], r[1]);
  const outDir: P2 = ccw ? [-r[1] / rl, r[0] / rl] : [r[1] / rl, -r[0] / rl];
  return { center, ccw, outDir };
}

/** Dirección en que se sale de `point` siguiendo la entidad hacia afuera de ella */
export function leavingDirection(s: Sketch, entity: number, point: number): P2 | undefined {
  const e = s.entities.find((x) => x.id === entity);
  if (!e) return undefined;
  const g = e.geometry;
  if (g.type === "line") {
    const [p, q] = g.end === point ? [pointOf(s, g.end), pointOf(s, g.start)] : [pointOf(s, g.start), pointOf(s, g.end)];
    const l = Math.hypot(p[0] - q[0], p[1] - q[1]);
    return [(p[0] - q[0]) / l, (p[1] - q[1]) / l];
  }
  if (g.type === "arc") {
    const c = pointOf(s, g.center);
    const r = pointOf(s, point);
    const v: P2 = [r[0] - c[0], r[1] - c[1]];
    const l = Math.hypot(v[0], v[1]);
    // Al final de un arco antihorario se sigue antihorario; al inicio, al revés
    return g.end === point ? [-v[1] / l, v[0] / l] : [v[1] / l, -v[0] / l];
  }
  return undefined;
}

/** Texto que es solo un número (con punto o coma decimal) */
export function plainNumber(text: string): number | undefined {
  const t = text.trim().replace(",", ".");
  return /^[-+]?(\d+\.?\d*|\.\d+)(e[-+]?\d+)?$/i.test(t) ? parseFloat(t) : undefined;
}

/** Ruta de vínculo del valor de una restricción de un sketch */
export function constraintPath(feature: number, index: number, c: SketchConstraint): string {
  return `${feature}.kind.sketch.constraints.${index}.${c.type === "angle" ? "degrees" : "value"}`;
}

/** Cambia el nombre de un parámetro dentro de una fórmula (solo palabras completas) */
export function renameInExpr(expr: string, from: string, to: string): string {
  const esc = from.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  return expr.replace(new RegExp(`(?<![\\p{L}\\p{N}_])${esc}(?![\\p{L}\\p{N}_])`, "gu"), to);
}

/** Valor editable de una restricción (cota), si tiene */
/** Cota de referencia: muestra la medida, no restringe */
export function isReference(c: SketchConstraint): boolean {
  return "reference" in c && !!c.reference;
}

/** Pares de cotas que miden lo mismo como radio o como diámetro */
const HALF_TWIN = { radius: "diameter", diameter: "radius", point_line_distance: "axis_diameter", axis_diameter: "point_line_distance" } as const;

/** Si la cota se puede mostrar como radio o como diámetro (y al revés) */
export function hasDiameterTwin(c: SketchConstraint): boolean {
  return c.type in HALF_TWIN;
}

/**
 * La misma cota como diámetro si era radio y al revés (también distancia al
 * eje ↔ diámetro sobre el eje): el dibujo no cambia. Una fórmula sigue
 * mandando, multiplicada o dividida por 2. Las demás opciones (referencia,
 * bloqueo, texto movido) se conservan.
 */
export function swapDiameter(c: SketchConstraint): SketchConstraint | undefined {
  if (!(c.type in HALF_TWIN) || !("value" in c)) return undefined;
  const to = HALF_TWIN[c.type as keyof typeof HALF_TWIN];
  const doubles = to === "diameter" || to === "axis_diameter";
  const next = { ...structuredClone(c), type: to, value: +(doubles ? c.value * 2 : c.value / 2).toFixed(9) } as SketchConstraint & { expr?: string };
  if (next.expr) next.expr = doubles ? `(${next.expr}) * 2` : `(${next.expr}) / 2`;
  return next;
}

export function constraintValue(c: SketchConstraint): number | undefined {
  if ("value" in c) return c.value;
  // El sentido del ángulo va aparte (la flecha): se muestra sin signo
  if (c.type === "angle") return Math.abs(c.degrees);
  return undefined;
}

/** Extremo de un arco o curva donde se toma su tangente para un ángulo */
export type AngleEnd = "start" | "end";

export const CONSTRAINT_LABELS: Record<SketchConstraint["type"], string> = {
  get unknown() { return tr("De una versión más nueva"); },
  get coincident() { return tr("Coincidente"); },
  get fixed() { return tr("Fijo"); },
  get horizontal() { return tr("Horizontal"); },
  get vertical() { return tr("Vertical"); },
  get horizontal_points() { return tr("Alineados horizontal"); },
  get vertical_points() { return tr("Alineados vertical"); },
  get parallel() { return tr("Paralelas"); },
  get collinear() { return tr("Colineales"); },
  get perpendicular() { return tr("Perpendiculares"); },
  get equal() { return tr("Iguales"); },
  get tangent() { return tr("Tangente"); },
  get concentric() { return tr("Concéntricos"); },
  get point_on_line() { return tr("Punto en línea"); },
  get point_on_circle() { return tr("Punto en círculo"); },
  get midpoint() { return tr("Punto medio"); },
  get symmetric() { return tr("Simétricos"); },
  get equal_offset() { return tr("Patrón lineal"); },
  get equal_rotation() { return tr("Patrón circular"); },
  get distance() { return tr("Distancia"); },
  get horizontal_distance() { return tr("Distancia horizontal"); },
  get vertical_distance() { return tr("Distancia vertical"); },
  get length() { return tr("Largo"); },
  get radius() { return tr("Radio"); },
  get diameter() { return tr("Diámetro"); },
  get angle() { return tr("Ángulo"); },
  get point_line_distance() { return tr("Distancia a la línea"); },
  get axis_diameter() { return tr("Diámetro respecto del eje"); },
  get arc_length() { return tr("Largo de arco"); },
  get curve_length() { return tr("Largo total"); },
  get circle_distance() { return tr("Distancia mín./máx."); },
  get offset() { return tr("Equidistante"); },
  get coradial() { return tr("Coradiales"); },
  get symmetric_entities() { return tr("Simétricas"); },
  get point_on_curve() { return tr("Punto en la curva"); },
  get intersection() { return tr("Punto en la intersección"); },
  get lock() { return tr("Bloqueada"); },
  get curvature() { return tr("Curvatura igual (G2)"); },
  get pierce() { return tr("Perforación"); },
};

// ─── Store ────────────────────────────────────────────────────────────────

const HISTORY_LIMIT = 100;

/**
 * Operación abierta en su diálogo: los cambios van a `doc` (con vista previa
 * en el visor) y recién al aceptar pasan al documento en un solo paso de
 * deshacer; cancelar vuelve a `base`.
 */
export interface Draft {
  feature: number;
  /** Creada en este diálogo (cancelar la quita) */
  isNew: boolean;
  base: CadDocument;
  doc: CadDocument;
  /** Eligiendo en una caja de selección: se ve el sólido de antes de la operación */
  selecting?: boolean;
}

/** Lo que se evalúa para la vista previa: hasta la operación en edición, como Onshape */
/** Mensaje del backend para un recálculo cortado por otro cambio (ver `cad_cancel`) */
const RECALC_REPLACED = "Recálculo reemplazado por uno más nuevo";

export function previewDocument(d: Draft): CadDocument {
  // Sin las versiones guardadas (documentos enteros que no cambian el
  // cálculo): copiarlas y mandarlas en cada paso de la vista previa pesaba
  const { versions: _versions, ...rest } = d.doc;
  const doc = clone(rest as CadDocument);
  const i = doc.features.findIndex((f) => f.id === d.feature);
  const end = d.selecting ? i : i + 1;
  doc.rollback = i < 0 || end >= doc.features.length ? null : end;
  return doc;
}

/** Qué cara o arista del sólido mostrado es cada referencia (`null` = no está) */
export interface ResolvedRefs {
  faces: (number | null)[];
  edges: (number | null)[];
}

export function createCadStore() {
  const [status, setStatus] = createSignal<CadStatus>();
  const [committed, setDoc] = createSignal<CadDocument | null>(null);
  // Operaciones copiadas del árbol (Ctrl+C), para pegarlas (Ctrl+V)
  const [featureClip, setFeatureClip] = createSignal<Feature[]>();
  // Las fórmulas de lo copiado (viajan con las operaciones a otra pestaña)
  let clipFormulasOf: ClipFormulas = { bindings: {}, parameters: [] };
  const [draft, setDraft] = createSignal<Draft>();
  // Herramienta de la operación en el diálogo (vista previa verde/roja)
  const [tool, setTool] = createSignal<{ mesh: CadMesh; op: BodyOp } | null>(null);
  // Versión abierta en solo lectura (índice en `versions`)
  const [viewing, setViewing] = createSignal<number>();
  const [comparison, setComparison] = createSignal<VersionComparison | null>(null);
  const viewed = () => {
    const i = viewing();
    return i === undefined ? undefined : committed()?.versions?.[i]?.document;
  };
  // Con un diálogo abierto, todo lo que lee el documento ve el borrador; con
  // una versión abierta, esa versión
  const doc = () => draft()?.doc ?? viewed() ?? committed();
  const [result, setResult] = createSignal<CadResult | null>(null);
  const [mesh, setMesh] = createSignal<CadMesh | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal<string>();
  const [selected, setSelected] = createSignal<number>();
  const undoStack: CadDocument[] = [];
  const redoStack: CadDocument[] = [];
  const [historyVersion, setHistoryVersion] = createSignal(0);
  // Modo en vivo del conector MCP: la IA tiene el turno (lo que está haciendo;
  // las ediciones esperan) y, por pestaña, cuántos pasos de arriba del deshacer
  // (y del rehacer) son suyos: la IA solo deshace o rehace lo propio
  const [aiTurn, setAiTurn] = createSignal<string>();
  const aiSteps = new Map<number, { undo: number; redo: number }>();
  const aiOf = (tab: number) => aiSteps.get(tab) ?? aiSteps.set(tab, { undo: 0, redo: 0 }).get(tab)!;
  /** El usuario tocó el historial de la pestaña activa: lo de arriba ya no es de la IA */
  const userStep = () => {
    const tab = tabs().active;
    if (tab !== null) aiSteps.delete(tab);
  };
  const [tabs, setTabs] = createSignal<CadTabs>({ tabs: [], active: null });
  // Pestaña de la que es `result` (al cambiar de pestaña, `tabs` cambia antes que el recálculo)
  const [resultTab, setResultTab] = createSignal(0);
  // Deshacer y rehacer de las pestañas que no están activas
  const tabHistory = new Map<number, TabHistory<CadDocument>>();
  // Caras y aristas elegidas: los pedidos que llegan juntos (un `Promise.all`
  // sobre las caras elegidas, las aristas de una cara) van en una sola llamada
  // con un solo recálculo (PLAN_RENDIMIENTO R4)
  let featureFacesCache: {
    version: number;
    faces: Map<number, Promise<number[]>>;
    /** Operaciones de cada cara (CSR), pedidas una vez por versión */
    tags?: Promise<{ offsets: Uint32Array; ids: Uint32Array }>;
  } = { version: -1, faces: new Map() };
  const faceRefs = batchedRefs<FaceRef>("cad_face_refs", "faces", tr("Esa cara no existe"));
  const edgeRefs = batchedRefs<EdgeRef>("cad_edge_refs", "edges", tr("Esa arista no existe"));
  let meshVersion = -1;
  // Envíos encadenados: el último gana y los intermedios no pisan el resultado
  let sendSeq = 0;
  let lastSend: Promise<void> = Promise.resolve();

  const refreshMesh = async (version: number) => {
    if (version === meshVersion) return;
    meshVersion = version;
    const buf = await invoke<ArrayBuffer>("cad_mesh");
    if (meshVersion === version) setMesh(decodeCadMesh(buf));
  };

  const apply = async (r: CadResult) => {
    // El primer cambio sin pestañas crea «Diseño 1» en el backend
    if (tabs().tabs.length === 0 && committed()) setTabs(await invoke<CadTabs>("cad_tabs"));
    batch(() => {
      setResult(r);
      setResultTab(tabs().active ?? 0);
    });
    await refreshMesh(r.version);
  };

  /** Herramienta de la operación del diálogo, si suma, resta o interseca (no mientras se elige en una caja) */
  const refreshTool = async (seq: number) => {
    const d = draft();
    const f = d && !d.selecting ? d.doc.features.find((x) => x.id === d.feature) : undefined;
    const op = f?.kind.type === "hole" ? "cut" : f && "op" in f.kind && f.kind.type !== "boolean" ? f.kind.op : undefined;
    if (!d || !op) return setTool(null);
    const mesh = decodeCadMesh(await invoke<ArrayBuffer>("cad_tool_mesh", { feature: d.feature }));
    if (seq === sendSeq) setTool(mesh ? { mesh, op } : null);
  };

  // Cola de envíos: mientras el backend calcula, los cambios que llegan se
  // juntan y solo se manda el último de cada tipo seguido (escribir "25"
  // calcula "2" y "25", no "2", "25" y lo que venga en el medio). Guardar y
  // vista previa no se mezclan: se mandan en orden.
  const queue: { next: CadDocument | null; preview: boolean }[] = [];
  let pumping: Promise<void> | null = null;
  /** Cuántos envíos se saltearon por llegar otro detrás (para las pruebas) */
  let skipped = 0;
  /** Tipo del envío que el backend está calculando (`undefined` = ninguno) */
  let inflightPreview: boolean | undefined;
  const pump = async () => {
    while (queue.length) {
      const q = queue.shift()!;
      inflightPreview = q.preview;
      await sendNow(q.next, q.preview);
      inflightPreview = undefined;
    }
    pumping = null;
  };

  /** Guarda `next` en el backend, o con `preview` solo lo muestra (`null` = volver al documento) */
  const send = (next: CadDocument | null, preview = false) => {
    const last = queue[queue.length - 1];
    if (last && last.preview === preview) {
      last.next = next;
      skipped++;
    } else queue.push({ next, preview });
    // Uno del mismo tipo calculándose: ya no sirve, que pare y siga con este
    // (arrastrar una cota en un diseño pesado no espera el recálculo viejo entero)
    if (inflightPreview === preview) void invoke("cad_cancel").catch(() => {});
    pumping ??= pump();
    return (lastSend = pumping);
  };
  /** Colaboración: avisa de cada cambio confirmado del diseño (ver `lib/collabDesign.ts`) */
  let collabHook: ((tab: number, doc: CadDocument) => void) | undefined;
  /** Colaboración: la barra de pestañas cambió por algo propio (agregar, borrar, renombrar, mover) */
  let tabsHook: ((before: CadTabs, after: CadTabs) => void) | undefined;
  /** Colaboración: por qué no se puede editar esta pestaña ahora (otra persona la está editando) */
  let collabGuard: ((tab: number) => string | undefined) | undefined;
  const sendNow = async (next: CadDocument | null, preview: boolean) => {
    const seq = ++sendSeq;
    setBusy(true);
    try {
      const r = preview
        ? await invoke<CadResult>("cad_preview", { document: next })
        : await invoke<CadResult>("cad_set_document", { document: next });
      if (seq === sendSeq) {
        setError(undefined);
        // Colaboración: un cambio confirmado del diseño de la pestaña activa
        if (!preview && next && tabs().active !== null) collabHook?.(tabs().active!, next);
        // La malla y la herramienta a la vez: las dos usan el mismo recálculo,
        // que el backend ya dejó en su caché (PLAN_RENDIMIENTO R3)
        await Promise.all([apply(r), refreshTool(seq)]);
      }
    } catch (e) {
      // Cortado por un cambio más nuevo (`cad_cancel`): no es un error
      if (seq === sendSeq && !String(e).includes(RECALC_REPLACED)) setError(String(e));
    } finally {
      if (seq === sendSeq) setBusy(false);
    }
  };

  /** Cambia el documento (deshacible) y recalcula; con un diálogo abierto, cambia el borrador */
  const commit = (mutate: (d: CadDocument) => void, join = false) => {
    const lockedBy = tabs().active !== null ? collabGuard?.(tabs().active!) : undefined;
    if (lockedBy) {
      setError(lockedBy);
      return lastSend;
    }
    if (aiTurn() !== undefined) {
      setError(tr("La IA está trabajando en el diseño: espera un momento"));
      return lastSend;
    }
    if (viewing() !== undefined) {
      setError(tr("Estás viendo una versión guardada: vuelve al diseño o restáurala para editar"));
      return lastSend;
    }
    setComparison(null);
    const d = draft();
    if (d) {
      const next = clone(d.doc);
      mutate(next);
      const nd = { ...d, doc: next };
      setDraft(nd);
      return send(previewDocument(nd), true);
    }
    const current = committed() ?? { features: [] };
    const next = clone(current);
    mutate(next);
    // `join`: sigue un gesto ya abierto (arrastrar), que cuenta como un solo paso de deshacer
    if (!join) {
      userStep();
      undoStack.push(current);
      if (undoStack.length > HISTORY_LIMIT) undoStack.shift();
      redoStack.length = 0;
      setHistoryVersion((v) => v + 1);
    }
    setDoc(next);
    return send(next);
  };

  /**
   * Colaboración: el backend ya tiene la barra nueva (y el contenido de
   * `replaced` cambió entero). Si cambió la pestaña abierta se relee; el
   * deshacer de las reemplazadas ya no vale.
   */
  const afterTabsReplaced = async (before: number | null, next: CadTabs, replaced: number[]) => {
    swapTabHistory(tabHistory, undoStack, redoStack, before, next);
    for (const id of replaced) tabHistory.delete(id);
    setTabs(next);
    const reread = next.active !== before || (next.active !== null && replaced.includes(next.active));
    if (!reread) return;
    if (next.active !== null && replaced.includes(next.active)) {
      undoStack.length = 0;
      redoStack.length = 0;
    }
    setHistoryVersion((v) => v + 1);
    await loadActive();
  };

  /** Trae el documento de la pestaña activa y su recálculo (sin tocar el deshacer) */
  const loadActive = async () => {
    const d = await invoke<CadDocument | null>("cad_get_document");
    setViewing(undefined);
    setComparison(null);
    setDraft(undefined);
    setDoc(d);
    setSelected(undefined);
    if (!d) {
      setResult(null);
      setMesh(null);
      meshVersion = -1;
      return;
    }
    try {
      await apply(await invoke<CadResult>("cad_evaluate"));
    } catch (e) {
      setError(String(e));
    }
  };

  const openDraft = (d: Draft) => {
    if (viewing() !== undefined) return lastSend;
    batch(() => {
      setDraft(d);
      setSelected(d.feature);
    });
    return send(previewDocument(d), true);
  };

  /** Acepta el diálogo abierto: un paso de deshacer si cambió algo */
  const acceptDraft = () => {
    const d = draft();
    if (!d) return lastSend;
    const unchanged = !d.isNew && JSON.stringify(d.doc) === JSON.stringify(d.base);
    if (!unchanged) {
      undoStack.push(d.base);
      if (undoStack.length > HISTORY_LIMIT) undoStack.shift();
      redoStack.length = 0;
    }
    // Todo junto: el panel nunca ve el diálogo cerrado con el documento viejo
    batch(() => {
      setDraft(undefined);
      setSelected(undefined);
      if (!unchanged) {
        setHistoryVersion((v) => v + 1);
        setDoc(d.doc);
      }
    });
    return unchanged ? send(null, true) : send(d.doc);
  };

  /** Cierra el diálogo sin cambiar el documento */
  const cancelDraft = () => {
    if (!draft()) return lastSend;
    batch(() => {
      setDraft(undefined);
      setSelected(undefined);
    });
    return send(null, true);
  };

  const undoOnce = () => {
    if (viewing() !== undefined) return;
    if (draft()) return void cancelDraft();
    const prev = undoStack.pop();
    if (!prev) return;
    const current = doc();
    if (current) redoStack.push(current);
    setHistoryVersion((v) => v + 1);
    setDoc(prev);
    void send(prev);
  };

  const redoOnce = () => {
    if (draft() || viewing() !== undefined) return;
    const next = redoStack.pop();
    if (!next) return;
    const current = doc();
    if (current) undoStack.push(current);
    setHistoryVersion((v) => v + 1);
    setDoc(next);
    void send(next);
  };

  const store = {
    status,
    doc,
    /** El documento guardado (sin el borrador del diálogo abierto) */
    committed,
    /** Herramienta de la operación en el diálogo, para dibujarla translúcida */
    tool,
    draft,
    acceptDraft,
    cancelDraft,
    /** Espera a que termine el último recálculo pedido */
    settled: () => lastSend,
    /** Envíos que no hizo falta mandar porque llegó otro detrás */
    skippedSends: () => skipped,
    /** Con una caja de selección activa, la vista previa muestra el sólido de antes de la operación */
    setSelecting(on: boolean) {
      const d = draft();
      if (!d || !!d.selecting === on) return lastSend;
      const nd = { ...d, selecting: on };
      setDraft(nd);
      return send(previewDocument(nd), true);
    },
    /** Desarrollo de chapa de una pieza (sin ella: la de la chapa) */
    flatPattern: (part?: PartId) => invoke<FlatPattern>("cad_flat_pattern", { part: part ?? null }),
    /** Apoyo para una pieza estándar en el borde circular `edge` */
    edgeSeat: (edge: number) => invoke<Seat>("cad_edge_seat", { edge }),
    /** Círculos, avisos y error de medidas de un engrane */
    gearInfo: (part: GearPart) => invoke<GearInfo>("cad_gear_info", { part }),
    /** El perfil del engrane como bloque del sketch */
    /** Dientes del engrane que engrana con `source` por relación (dientes de este / del otro) o distancia entre centros */
    gearDesign: (source: GearPart, kind: GearKind, ratio: number | null, distance: number | null) =>
      invoke<number>("cad_gear_design", { source, kind, ratio, distance }),
    gearBlock: (part: GearPart) => invoke<SketchBlock>("cad_gear_block", { part }),
    planetaryPlan: (module: number, sunTeeth: number, planetTeeth: number | null, ringTeeth: number | null, planets: number, pressureAngle: number) =>
      invoke<PlanetaryPlan>("cad_planetary_plan", { module, sun_teeth: sunTeeth, planet_teeth: planetTeeth, ring_teeth: ringTeeth, planets, pressure_angle: pressureAngle }),
    toothForms: () => invoke<ToothFormInfo[]>("cad_tooth_forms"),
    driveLength: (form: ToothForm, teethA: number, teethB: number, center: number) => invoke<DriveLength>("cad_drive_length", { form, teeth_a: teethA, teeth_b: teethB, center }),
    gearMaterials: () => invoke<GearMaterial[]>("cad_gear_materials"),
    gearStrength: (first: GearPart, second: GearPart, input: GearStrengthInput) => invoke<GearStrength>("cad_gear_strength", { first, second, input }),
    resolveRefs: (faces: FaceRef[], edges: EdgeRef[]) => invoke<ResolvedRefs>("cad_resolve_refs", { faces, edges }),
    /** Eje x que tendría el sketch `feature` con esa horizontal (null: la del plano) */
    sketchX: (feature: number, xAxis: AxisSpec | null) => invoke<P3>("cad_sketch_x", { feature, x_axis: xAxis }),
    result,
    mesh,
    busy,
    error,
    setError,
    selected,
    /**
     * Elige una operación: abre su diálogo (los sketches se editan aparte).
     * Si había otro abierto, se acepta.
     */
    select(id: number | undefined) {
      const d = draft();
      if (d?.feature === id && id !== undefined) return;
      if (d) void acceptDraft();
      setSelected(id);
      const base = committed();
      const f = base?.features.find((x) => x.id === id);
      if (!base || !f || f.kind.type === "sketch") return;
      void openDraft({ feature: f.id, isNew: false, base, doc: clone(base) });
    },
    canUndo: () => (historyVersion(), undoStack.length > 0),
    canRedo: () => (historyVersion(), redoStack.length > 0),

    async init() {
      const s = await invoke<CadStatus>("cad_status");
      setStatus(s);
      await store.reload();
    },

    /**
     * El escaneo cambió (se alineó, se deshizo, se reparó, se eligió otro): las
     * referencias tomadas de él se vuelven a ajustar y sus cuerpos se rehacen
     */
    async refreshScanReferences() {
      const d = draft()?.doc ?? doc();
      if (!d?.features.some((f) => usesScan(f.kind))) return;
      try {
        await apply(await invoke<CadResult>("cad_evaluate"));
      } catch (e) {
        setError(String(e));
      }
    },

    /** Trae el documento del backend (al abrir un proyecto o empezar uno nuevo) */
    async reload() {
      tabHistory.clear();
      setTabs(await invoke<CadTabs>("cad_tabs"));
      undoStack.length = 0;
      redoStack.length = 0;
      setHistoryVersion((v) => v + 1);
      await loadActive();
    },

    tabs,
    /** La pestaña activa */
    activeTab: () => tabs().tabs.find((t) => t.id === tabs().active),
    /**
     * Las operaciones que ve el ensamble: las del diseño o, en una pestaña de
     * ensamble, las de todos los diseños con los números de `tabFeature`
     */
    async assemblyFeatures(): Promise<Feature[]> {
      if (store.activeTab()?.kind !== "assembly") return doc()?.features ?? [];
      const out: Feature[] = [];
      for (const tab of tabs().tabs.filter((x) => x.kind === "design")) {
        const d = await invoke<CadDocument | null>("cad_tab_document", { id: tab.id });
        for (const f of d?.features ?? []) out.push({ ...f, id: tabFeature(tab.id, f.id) });
      }
      return out;
    },
    /** Pestaña de la que es el recálculo de `result` (las piezas que se ven) */
    resultTab,
    /** Vuelve a traer el documento de la pestaña activa y su recálculo (sin tocar el deshacer) */
    loadActive,
    /**
     * Cambia las pestañas con un comando `cad_tab_*` (acepta antes el diálogo
     * abierto). Si cambia la activa, guarda su deshacer, trae el de la nueva y
     * relee su documento y su recálculo.
     */
    async changeTabs(cmd: "cad_tab_add" | "cad_tab_rename" | "cad_tab_duplicate" | "cad_tab_delete" | "cad_tab_move" | "cad_tab_activate", args: Record<string, unknown>) {
      // Con la IA trabajando las pestañas no cambian (su herramienta escribe en la que eligió)
      if (aiTurn() !== undefined) {
        setError(tr("La IA está trabajando en el diseño: espera un momento"));
        return;
      }
      if (draft()) await acceptDraft();
      await lastSend;
      const old = tabs();
      const before = old.active;
      const next = await invoke<CadTabs>(cmd, args);
      swapTabHistory(tabHistory, undoStack, redoStack, before, next);
      setTabs(next);
      if (cmd !== "cad_tab_activate") tabsHook?.(old, next);
      if (next.active === before) return;
      setHistoryVersion((v) => v + 1);
      await loadActive();
    },

    async newDesign() {
      const r = await invoke<CadResult>("cad_new");
      tabHistory.clear();
      setTabs(await invoke<CadTabs>("cad_tabs"));
      setDraft(undefined);
      undoStack.length = 0;
      redoStack.length = 0;
      setHistoryVersion((v) => v + 1);
      setDoc({ features: [] });
      setSelected(undefined);
      await apply(r);
    },

    async close() {
      await invoke("cad_close");
      await store.reload();
    },

    commit,


    /**
     * Agrega una operación al final (o donde está la barra de retroceso) y abre
     * su diálogo; los sketches entran directo al documento.
     */
    /** `extra` cambia además el documento con la operación ya puesta (p. ej. el color de su pieza) */
    async addFeature(kind: FeatureKind, name?: string, extra?: (d: CadDocument, id: number) => void): Promise<number> {
      if (draft()) void acceptDraft();
      const current = committed() ?? { features: [] };
      const id = nextFeatureId(current);
      const insert = (d: CadDocument) => {
        const at = Math.min(d.rollback ?? d.features.length, d.features.length);
        d.features.splice(at, 0, { id, name: name ?? defaultName(d, kind), suppressed: false, kind });
        d.next_id = id + 1;
        if (d.rollback != null) d.rollback += 1;
        extra?.(d, id);
      };
      if (editsAsSketch(kind)) {
        setSelected(id);
        await commit(insert);
        return id;
      }
      const next = clone(current);
      insert(next);
      await openDraft({ feature: id, isNew: true, base: current, doc: next });
      return id;
    },

    featureClip,
    /** Copia las operaciones (en el orden del árbol); cuántas */
    copyFeatures(ids: number[]): number {
      const list = (committed()?.features ?? []).filter((f) => ids.includes(f.id));
      if (list.length) {
        setFeatureClip(clone(list));
        clipFormulasOf = clipFormulas(committed(), ids);
      }
      return list.length;
    },
    /**
     * Pega operaciones (las copiadas, o `list`) al final o en la barra de
     * retroceso: ids nuevos, lo que se referían entre sí apunta a las copias y
     * lo de afuera queda igual (si ya no está, se ve como referencia perdida).
     * Sus fórmulas van con ellas, y los parámetros que usan si en esta pestaña
     * no están. En un ensamble no se pegan.
     */
    async pasteFeatures(list: Feature[] | undefined = featureClip()): Promise<number[]> {
      if (!list?.length) return [];
      if (store.activeTab()?.kind === "assembly") {
        setError(tr("Un ensamble no lleva operaciones: pegarlas en una pestaña de diseño"));
        return [];
      }
      if (draft()) await acceptDraft();
      const formulas = list === featureClip() ? clipFormulasOf : clipFormulas(committed(), list.map((f) => f.id));
      const ids: number[] = [];
      await commit((d) => {
        let next = nextFeatureId(d);
        const map = new Map<number, number>();
        for (const f of list) map.set(f.id, next++);
        const copies = list.map((f) => {
          const c = clone(f);
          c.id = map.get(f.id)!;
          c.name = tr("{name} (copia)", { name: f.name });
          remapFeatureIds(c.kind, map);
          if (c.scope) remapFeatureIds(c.scope, map);
          return c;
        });
        const at = Math.min(d.rollback ?? d.features.length, d.features.length);
        d.features.splice(at, 0, ...copies);
        d.next_id = next;
        if (d.rollback != null) d.rollback += copies.length;
        pasteFormulas(d, formulas, map);
        ids.push(...copies.map((c) => c.id));
      });
      return ids;
    },

    updateFeature(id: number, mutate: (f: Feature) => void) {
      return commit((d) => {
        const f = d.features.find((x) => x.id === id);
        if (f) mutate(f);
      });
    },

    /** Borra la operación; `false` si otras dependen de ella */
    removeFeature(id: number): boolean {
      const open = draft();
      if (open?.feature === id && open.isNew) {
        void cancelDraft();
        return true;
      }
      if (open) void acceptDraft();
      const d = committed();
      if (!d) return false;
      if (d.features.some((f) => featureDeps(f).includes(id))) return false;
      void commit((n) => {
        const i = n.features.findIndex((f) => f.id === id);
        if (i < 0) return;
        if (n.folders?.length) n.folders = fixFolders(n, id, n.features.filter((f) => f.id !== id).map((f) => f.id));
        n.features.splice(i, 1);
        if (n.rollback != null && i < n.rollback) n.rollback -= 1;
        // Sus campos vinculados se van con ella
        for (const k of Object.keys(n.bindings ?? {})) if (k.startsWith(`${id}.`)) delete n.bindings![k];
      });
      if (selected() === id) setSelected(undefined);
      return true;
    },

    /** Mueve la operación una posición; `false` si rompe dependencias */
    moveFeature(id: number, delta: -1 | 1): boolean {
      const i = committed()?.features.findIndex((f) => f.id === id) ?? -1;
      if (i < 0) return false;
      // Bajar una = insertarla después de la siguiente
      return store.moveFeatureTo(id, delta < 0 ? i - 1 : i + 2);
    },

    /**
     * Mueve la operación al hueco `to` (0 = antes de la primera, n = al final,
     * contando con la lista de antes de moverla); `false` si rompe dependencias.
     */
    moveFeatureTo(id: number, to: number): boolean {
      if (draft()) void acceptDraft();
      const d = committed();
      if (!d) return false;
      const i = d.features.findIndex((f) => f.id === id);
      if (i < 0 || to < 0 || to > d.features.length) return false;
      if (to === i || to === i + 1) return true;
      const order = [...d.features];
      const [moved] = order.splice(i, 1);
      order.splice(to > i ? to - 1 : to, 0, moved);
      const pos = (x: number) => order.findIndex((f) => f.id === x);
      const broken = order.some((f, k) => featureDeps(f).some((dep) => pos(dep) < 0 || pos(dep) > k));
      if (broken) return false;
      void commit((n) => {
        if (n.folders?.length) n.folders = fixFolders(n, id, order.map((f) => f.id));
        n.features = order.map((f) => n.features.find((x) => x.id === f.id)!);
      });
      return true;
    },

    /** Agrupa en una carpeta las operaciones de `a` a `b` (posiciones); `false` si pisa otra carpeta */
    addFolder(a: number, b: number, name = tr("Carpeta")): boolean {
      if (draft()) void acceptDraft();
      const d = committed();
      if (!d || a < 0 || b >= d.features.length) return false;
      const [lo, hi] = a <= b ? [a, b] : [b, a];
      const overlaps = (d.folders ?? []).some((f) => {
        const r = folderRange(d, f);
        return r && r[0] <= hi && lo <= r[1];
      });
      if (overlaps) return false;
      void commit((n) => {
        n.folders = [...(n.folders ?? []), { name, first: n.features[lo].id, last: n.features[hi].id }];
      });
      return true;
    },

    /** Cambia una carpeta (por su posición en la lista); `null` la deshace (las operaciones quedan) */
    updateFolder(index: number, change: Partial<Folder> | null) {
      return commit((n) => {
        const list = [...(n.folders ?? [])];
        if (!list[index]) return;
        if (change === null) list.splice(index, 1);
        else list[index] = { ...list[index], ...change };
        n.folders = list;
      });
    },

    setRollback(index: number | null) {
      if (draft()) void acceptDraft();
      return commit((d) => {
        d.rollback = index == null || index >= d.features.length ? null : index;
      });
    },

    /** Con un diálogo abierto, deshacer lo cancela */
    undo() {
      userStep();
      undoOnce();
    },

    redo() {
      userStep();
      redoOnce();
    },

    /** Modo en vivo: la IA tiene el turno (`title`: lo que hace) o lo devuelve (`undefined`) */
    aiTurn,
    setAiTurn,

    /**
     * Modo en vivo: la IA cambió el backend. Trae las pestañas y el documento
     * activo; cada pestaña que cambió gana un paso de deshacer con su
     * documento de antes.
     */
    async adoptExternal(changes: { tab: number; before: CadDocument }[]) {
      await lastSend;
      const before = tabs().active;
      const next = await invoke<CadTabs>("cad_tabs");
      swapTabHistory(tabHistory, undoStack, redoStack, before, next);
      setTabs(next);
      for (const c of changes) {
        const ai = aiOf(c.tab);
        ai.undo = Math.min(ai.undo + 1, HISTORY_LIMIT);
        ai.redo = 0;
        if (c.tab === next.active) {
          undoStack.push(c.before);
          if (undoStack.length > HISTORY_LIMIT) undoStack.shift();
          redoStack.length = 0;
        } else {
          const h = tabHistory.get(c.tab) ?? { undo: [], redo: [] };
          h.undo.push(c.before);
          h.redo.length = 0;
          tabHistory.set(c.tab, h);
        }
      }
      setHistoryVersion((v) => v + 1);
      await loadActive();
    },

    /** Colaboración: quien escucha los cambios confirmados del diseño (`undefined`: nadie) */
    setCollabHook(fn: ((tab: number, doc: CadDocument) => void) | undefined) {
      collabHook = fn;
    },

    setTabsHook(fn: ((before: CadTabs, after: CadTabs) => void) | undefined) {
      tabsHook = fn;
    },

    /**
     * Colaboración: deja la barra como la de otra persona (las nuevas con su
     * contenido). La pestaña abierta sigue, salvo que la hayan borrado.
     * Devuelve las que quedaron vacías porque no vino su contenido.
     */
    async syncTabsRemote(layout: { id: number; name: string; design: boolean }[], full: unknown[], replace: { id: number }[] = []): Promise<number[]> {
      if (draft() && !layout.some((x) => x.id === tabs().active)) await acceptDraft();
      const before = tabs().active;
      const r = await invoke<{ tabs: CadTabs; missing: number[] }>("cad_tabs_sync", { layout, full, replace });
      await afterTabsReplaced(before, r.tabs, replace.map((x) => x.id));
      return r.missing;
    },

    /**
     * Colaboración: junta mi copia del proyecto con la de la sala (`replace`
     * cambia el contenido de pestañas que ya están; `add` agrega pestañas con
     * id nuevo). Devuelve la barra y los ids de las agregadas.
     */
    async mergeTabs(replace: unknown[], add: unknown[]): Promise<{ tabs: CadTabs; added: number[] }> {
      if (draft()) await acceptDraft();
      const before = tabs().active;
      const r = await invoke<{ tabs: CadTabs; replaced: number[]; added: number[] }>("cad_tabs_merge", { replace, add });
      await afterTabsReplaced(before, r.tabs, r.replaced);
      return { tabs: r.tabs, added: r.added };
    },

    /** Colaboración: quién bloquea una pestaña (`undefined`: nadie) */
    setCollabGuard(fn: ((tab: number) => string | undefined) | undefined) {
      collabGuard = fn;
    },

    /**
     * Colaboración: pone el documento que llegó de otra persona en la pestaña
     * activa y lo recalcula. No toca el deshacer. `false` si ahora no se puede
     * (un diálogo abierto, la IA trabajando, viendo una versión).
     */
    async applyRemote(doc: CadDocument): Promise<boolean> {
      if (draft() || aiTurn() !== undefined || viewing() !== undefined) return false;
      setComparison(null);
      setDoc(doc);
      // Mis pasos de antes parten de otra versión: deshacerlos pisaría lo que llegó.
      // Deshacer vuelve a valer desde acá.
      undoStack.length = 0;
      redoStack.length = 0;
      setHistoryVersion((v) => v + 1);
      await send(doc);
      return true;
    },

    /** El documento confirmado de la pestaña activa */
    committedDocument: () => committed(),

    /** Modo en vivo: la IA deshace (o rehace) su último paso en la pestaña activa; `false` si el último no es suyo */
    async aiUndo(back: boolean) {
      const tab = tabs().active;
      const ai = tab === null ? undefined : aiSteps.get(tab);
      if (!ai || (back ? ai.undo : ai.redo) === 0 || (back ? undoStack : redoStack).length === 0) return false;
      if (back) {
        undoOnce();
        ai.undo--;
        ai.redo++;
      } else {
        redoOnce();
        ai.redo--;
        ai.undo++;
      }
      await lastSend;
      return true;
    },

    // ─── Versiones con nombre ───
    /** Índice de la versión abierta en solo lectura */
    viewing,
    /** Diferencias con una versión (lo agregado y lo quitado), para el visor */
    comparison,
    /** Guarda el diseño de ahora como versión con nombre */
    saveVersion(name: string, note?: string) {
      if (draft()) void acceptDraft();
      return commit((d) => {
        const { versions, ...rest } = d;
        const snapshot = clone(rest as CadDocument);
        d.versions = [
          ...(versions ?? []),
          { name: name.trim() || nextVersionName(versions), created: new Date().toISOString(), note: note?.trim() || undefined, document: snapshot },
        ];
      });
    },
    renameVersion(i: number, name: string, note?: string) {
      return commit((d) => {
        const v = d.versions?.[i];
        if (!v) return;
        if (name.trim()) v.name = name.trim();
        if (note !== undefined) v.note = note.trim() || undefined;
      });
    },
    deleteVersion(i: number) {
      if (viewing() === i) void store.viewVersion(undefined);
      return commit((d) => {
        d.versions?.splice(i, 1);
        if (d.versions?.length === 0) delete d.versions;
      });
    },
    /** Abre una versión en solo lectura (`undefined` vuelve al diseño) */
    viewVersion(i: number | undefined) {
      if (draft()) void acceptDraft();
      const v = i === undefined ? undefined : committed()?.versions?.[i];
      batch(() => {
        setViewing(v ? i : undefined);
        setSelected(undefined);
        setComparison(null);
      });
      return send(v ? v.document : null, true);
    },
    /** Vuelve el diseño a una versión (deshacible); las versiones se conservan */
    restoreVersion(i: number) {
      const v = committed()?.versions?.[i];
      if (!v) return lastSend;
      if (draft()) void acceptDraft();
      batch(() => {
        setViewing(undefined);
        setSelected(undefined);
      });
      return commit((d) => {
        const versions = d.versions;
        for (const k of Object.keys(d)) delete (d as unknown as Record<string, unknown>)[k];
        Object.assign(d, clone(v.document), { versions });
      });
    },
    /** Compara el diseño guardado con una versión (`undefined` quita la comparación) */
    async compareVersion(i: number | undefined) {
      const v = i === undefined ? undefined : committed()?.versions?.[i];
      if (!v) return void setComparison(null);
      if (viewing() !== undefined) await store.viewVersion(undefined);
      await lastSend;
      setBusy(true);
      try {
        const buf = await invoke<ArrayBuffer>("cad_compare", { document: v.document });
        setComparison(decodeComparison(buf, i!));
      } catch (e) {
        setError(String(e));
      } finally {
        setBusy(false);
      }
    },

    stateOf(id: number): FeatureStatus | undefined {
      return result()?.status.find((s) => s.id === id);
    },

    sketchView(id: number): SketchView | undefined {
      return result()?.sketches.find((s) => s.id === id);
    },

    // ─── Parámetros y fórmulas ─────────────────────────────────────────
    /** Fórmula vinculada a un campo, si tiene */
    bindingOf: (path: string): string | undefined => doc()?.bindings?.[path],
    /** Valor calculado de un campo vinculado (o su error) */
    bindingResult: (path: string): ResolvedValue | undefined => result()?.bindings.find((b) => b.key === path),
    parameterResult: (name: string): ResolvedValue | undefined => result()?.parameters.find((p) => p.key === name),

    /** Calcula una fórmula con los parámetros actuales (lanza el error si no se puede) */
    evalExpr: (expr: string) => invoke<number>("cad_eval_expr", { expr, parameters: doc()?.parameters ?? [] }),

    /**
     * Cambia un campo numérico de una operación: con un número lo desvincula,
     * con una fórmula la guarda (y el número calculado) en un solo paso deshacible.
     */
    async setField(feature: number, path: string, text: string, write: (f: Feature, v: number) => void): Promise<string | undefined> {
      const n = plainNumber(text);
      let value = n;
      if (value === undefined) {
        try {
          value = await store.evalExpr(text);
        } catch (e) {
          return String(e);
        }
      }
      await commit((d) => {
        const f = d.features.find((x) => x.id === feature);
        if (f) write(f, value!);
        d.bindings = { ...(d.bindings ?? {}) };
        if (n === undefined) d.bindings[path] = text.trim();
        else delete d.bindings[path];
      });
      return undefined;
    },

    /** Variables del proyecto (las ven todos los diseños; un parámetro propio con el mismo nombre manda) y su valor */
    variables: () => invoke<{ variables: Parameter[]; values: ResolvedValue[] }>("cad_variables"),
    /** Cambia las variables del proyecto y recalcula lo que se ve */
    async setVariables(variables: Parameter[]) {
      if (draft()) await acceptDraft();
      await lastSend;
      await apply(await invoke<CadResult>("cad_set_variables", { variables }));
    },

    addParameter(name: string, expr: string) {
      return commit((d) => {
        d.parameters = [...(d.parameters ?? []), { name, expr }];
      });
    },

    /** Edita un parámetro; al renombrarlo se actualizan las fórmulas que lo usan */
    updateParameter(index: number, change: Partial<Parameter>) {
      return commit((d) => {
        const params = [...(d.parameters ?? [])];
        const old = params[index];
        if (!old) return;
        params[index] = { ...old, ...change };
        if (change.name && change.name !== old.name) {
          for (const p of params) p.expr = renameInExpr(p.expr, old.name, change.name);
          for (const k of Object.keys(d.bindings ?? {})) d.bindings![k] = renameInExpr(d.bindings![k], old.name, change.name);
          // Las configuraciones lo reemplazan por nombre
          for (const c of d.configurations ?? []) {
            if (c.values && old.name in c.values) {
              c.values[change.name] = c.values[old.name];
              delete c.values[old.name];
            }
          }
        }
        d.parameters = params;
      });
    },

    removeParameter(index: number) {
      return commit((d) => {
        d.parameters = (d.parameters ?? []).filter((_, i) => i !== index);
      });
    },

    faceRef: (face: number) => faceRefs(face),
    /** Desviación del escaneo respecto del sólido: resumen y un valor por triángulo (mm, + afuera) */
    async deviation(tolerance: number): Promise<ScanDeviation> {
      const buf = await invoke<ArrayBuffer>("cad_deviation", { tolerance });
      const f = new Float32Array(buf);
      const [count, mean, meanAbs, rms, p95, maxAbs, within, tol] = f;
      return { stats: { mean, meanAbs, rms, p95, maxAbs, within, tolerance: tol }, perFace: f.slice(8, 8 + count) };
    },

    /** Medidas de una o dos cosas elegidas en el sólido mostrado */
    measure: (items: MeasureItem[]) => invoke<Measurement>("cad_measure", { items }),
    edgeRef: (edge: number) => edgeRefs(edge),
    /** Caras del sólido mostrado que vienen de la operación `feature` */
    featureFaces: (feature: number) => {
      // Pasar el mouse por el árbol pide esto en cada fila: mientras el diseño
      // no cambie, la respuesta es la misma (PLAN_RENDIMIENTO R5)
      // Las operaciones de todas las caras llegan juntas, una vez por versión
      const version = result()?.version ?? -1;
      if (featureFacesCache.version !== version) featureFacesCache = { version, faces: new Map() };
      const cache = featureFacesCache;
      if (!cache.tags) {
        const tags = invoke<ArrayBuffer>("cad_face_tags").then((buf) => {
          const [n] = new Uint32Array(buf, 0, 1);
          const offsets = new Uint32Array(buf, 4, n + 1);
          return { offsets, ids: new Uint32Array(buf, 4 * (n + 2), offsets[n]) };
        });
        cache.tags = tags;
        tags.catch(() => {
          if (cache.tags === tags) cache.tags = undefined;
        });
      }
      let faces = cache.faces.get(feature);
      if (!faces) {
        faces = cache.tags.then(({ offsets, ids }) => {
          const out: number[] = [];
          for (let f = 0; f + 1 < offsets.length; f++) {
            for (let j = offsets[f]; j < offsets[f + 1]; j++) {
              if (ids[j] === feature) {
                out.push(f);
                break;
              }
            }
          }
          return out;
        });
        cache.faces.set(feature, faces);
        faces.catch(() => cache.faces.delete(feature));
      }
      return faces;
    },
    /** Aristas del borde de una cara del sólido mostrado */
    faceEdges: (face: number) => invoke<number[]>("cad_face_edges", { face }),
    /** Vértice del sólido en `point` como punto que lo sigue (extremo de una arista) */
    vertexSpec: (point: P3) => invoke<PointSpec>("cad_vertex_spec", { point }),
    projectEdge: (edge: number, plane: Plane) => invoke<ProjectedEdge>("cad_project_edge", { edge, plane }),
    /** Contorno de una cara: cada arista proyectada y ligada a la suya */
    projectFace: (face: number, plane: Plane) => invoke<ProjectedEdge[]>("cad_project_face", { face, plane }),
    /** Intersección del plano con el sólido o su silueta, con el sólido de antes de la operación `index` */
    projectModel: (document: CadDocument, index: number, plane: Plane, what: "section" | "silhouette") =>
      invoke<Projected[]>("cad_project_model", { document, index, plane, what }),
    /** Entidades de otro sketch (ya calculado) en este plano */
    projectSketch: (feature: number, plane: Plane) => invoke<(Projected & { entity: number })[]>("cad_project_sketch", { feature, plane }),
    solveSketch: (sketch: Sketch, drag?: [number, P2]) => invoke<SolvedSketch>("cad_solve_sketch", { sketch, drag: drag ?? null }),
    /** Un paso de arrastre: el sketch va solo al empezar (token nuevo); vuelve lo que cambió */
    dragSketch: (token: number, sketch: Sketch | null, op: DragOp) => invoke<DragDelta>("cad_sketch_drag", { token, sketch, op }),
    /** Relaciones casi cumplidas y cotas que faltan (solo las que restringen algo) */
    suggestSketch: (sketch: Sketch) => invoke<SketchSuggestion[]>("cad_sketch_suggest", { sketch }),
    /** Lo que define el sketch entero (cotas con lo que mide; con `relations`, también las relaciones casi cumplidas) */
    defineSketch: (sketch: Sketch, relations: boolean) => invoke<SketchConstraint[]>("cad_sketch_define", { sketch, relations }),
    /** Relaciones casi cumplidas, sin cotas (horizontales, verticales, tangencias…) */
    detectRelations: (sketch: Sketch) => invoke<SketchConstraint[]>("cad_sketch_relations", { sketch }),
    /** DWG → DXF con un conversor instalado en el equipo (ODA File Converter o LibreDWG) */
    dwgToDxf: async (bytes: Uint8Array) => new Uint8Array(await invoke<ArrayBuffer>("cad_dwg_to_dxf", bytes)),
    /** Las curvas de un IGES de dibujo, vistas desde arriba (formas de sketchFiles) */
    igesDrawing: (bytes: Uint8Array) => invoke<import("./sketchFiles").Shape[]>("cad_iges_drawing", bytes),

    /** Exporta el diseño (todas las piezas, o solo `part`) */
    /** Con `assembly`, las instancias del ensamble en su lugar */
    exportDesign: (path: string, format: string, part?: PartId, assembly = false, compensate = false) =>
      invoke<number>("cad_export", { path, format, part: part ?? null, assembly, compensate }),
    /**
     * Para imprimir: el escaneo original tal cual más lo agregado, en un solo archivo y sin
     * booleanas (STL o 3MF; en 3MF los grabados van como volumen negativo). `notes`: lo que quedó fuera
     */
    exportPrint: (path: string, format: "stl" | "3mf") => invoke<{ bytes: number; notes: string[] }>("cad_export_print", { path, format }),
    /** Exporta la pestaña `tab` (sus piezas, o las instancias de un ensamble) o, con `null`, todos los diseños en un archivo */
    exportTabs: (path: string, format: string, tab: number | null) => invoke<number>("cad_export_tabs", { path, format, tab }),

    // ─── Ensamble ─────────────────────────────────────────────────────
    /** La unión recorrida de `from` a `to` (° o mm) como GLB animado, una pose por cuadro */
    exportAssemblyAnimation: (path: string, mate: number, v: "angle" | "distance", from: number, to: number, frames = 30, fps = 30, steps: MotionStep[] | null = null) =>
      invoke<number>("cad_export_assembly_animation", { path, mate, var: v, from, to, frames, fps, steps }),
    /** Cuadros de la animación por pasos: las poses de cada instancia en cada cuadro */
    assemblySweep: (steps: MotionStep[], fps = 30) => invoke<[number, P3, P3][][]>("cad_assembly_sweep", { steps, fps }),
    /** Primer cuadro del recorrido de una unión en que algo choca: [cuadro, valor, instancia, instancia, mm³] */
    assemblyFirstClash: (mate: number, v: "angle" | "distance", from: number, to: number, frames = 24) =>
      invoke<[number, number, number, number, number] | null>("cad_assembly_first_clash", { mate, var: v, from, to, frames }),
    /** Conector ligado sobre una cara, arista (su centro si es redonda y `center`) o vértice (mm) del ensamble */
    assemblyConnectorAt: (at: { face?: number; edge?: number; vertex?: P3; center?: boolean }) => invoke<Connector>("cad_assembly_connector_at", { at }),
    /** Caras y aristas de la malla del ensamble donde están los conectores de una unión */
    assemblyMateFaces: (mate: number) => invoke<{ faces: number[]; edges: number[] }>("cad_assembly_mate_faces", { mate }),
    /** Arrastre general: la pieza va hacia `target` (mm) agarrada de `grab` (mm, en el mundo) respetando sus uniones */
    assemblyDrag: (instance: number, grab: P3, target: P3) => invoke<[number, P3, P3][]>("cad_assembly_drag", { instance, grab, target }),
    /** Corrimientos de los otros agujeros como el que sostiene a la instancia (en coordenadas de la pieza agujereada) */
    assemblyHolePattern: (instance: number) => invoke<{ reference: number; offsets: P3[] }>("cad_assembly_hole_pattern", { instance }),

    /** Malla del ensamble armado (el backend la guarda; la explosión la hace `explodeAssemblyMesh`) */
    assemblyMesh: async () => decodeCadMesh(await invoke<ArrayBuffer>("cad_assembly_mesh", { explode: 0 })),
    assemblyFaces: () => invoke<AssemblyRange[]>("cad_assembly_faces"),
    assemblyConnector: (face: number) => invoke<Connector>("cad_assembly_connector", { face }),
    assemblyInterference: () => invoke<[number, number, number][]>("cad_assembly_interference"),
    /** Pares que quedan más cerca que la holgura de la impresora del diseño (o de `minGap`, en mm) */
    assemblyClearance: (minGap?: number) => invoke<[number, number, number][]>("cad_assembly_clearance", { minGap: minGap ?? null }),
    /** Acoplamientos de los engranes enlazados que están en el ensamble */
    assemblySuggest: () => invoke<Relation[]>("cad_assembly_suggest"),
    assemblyGearWarnings: () => invoke<string[]>("cad_assembly_gear_warnings"),
    /**
     * Pieza de la biblioteca en el ensamble: vive en la pestaña «Piezas compradas»
     * (se crea si no está; una igual se reusa) y se agrega como una instancia más
     */
    async addPurchased(part: LibraryPart) {
      if (draft()) await acceptDraft();
      await lastSend;
      const r = await invoke<{ studio: number; part: PartId; name: string; color: string; tabs: CadTabs }>("cad_library_purchased", { part });
      setTabs(r.tabs);
      return commit((d) => {
        const a = d.assembly ?? { instances: [], mates: [], next_id: 1 };
        const id = a.next_id || 1;
        const copies = a.instances.filter((i) => samePart(i.part, r.part)).length;
        a.instances.push({
          id,
          studio: r.studio,
          part: r.part,
          name: copies ? `${r.name} (${copies + 1})` : r.name,
          position: [a.instances.length * 60, 0, 0],
          rotation: [0, 0, 0],
          fixed: a.instances.length === 0,
        });
        a.next_id = id + 1;
        d.assembly = a;
      });
    },

    /**
     * Tornillos en los agujeros elegidos (caras de la malla del ensamble): de la medida y el
     * largo justos, con arandela y tuerca si se piden, ya unidos (EN9). Van a la pestaña
     * «Piezas compradas»; la cabeza, del lado de `eye` (la cámara, mm). Devuelve los avisos
     */
    async fasten(faces: number[], nut: boolean, washer: boolean, eye?: P3) {
      if (draft()) await acceptDraft();
      await lastSend;
      const r = await invoke<{ instances: AsmInstance[]; mates: Mate[]; next_id: number; tabs: CadTabs; notes: string[] }>("cad_assembly_fasten", { faces, nut, washer, eye: eye ?? null });
      setTabs(r.tabs);
      await commit((d) => {
        const a = d.assembly ?? { instances: [], mates: [], next_id: 1 };
        a.instances.push(...r.instances);
        a.mates.push(...r.mates);
        a.next_id = Math.max(a.next_id || 1, r.next_id);
        d.assembly = a;
      });
      return { added: r.instances.length, notes: r.notes };
    },

    /**
     * Editar en contexto (EN14): lleva al diseño de la instancia las otras piezas del ensamble,
     * en su lugar y solo de referencia, y abre ese diseño
     */
    async editInContext(instance: number) {
      if (draft()) await acceptDraft();
      await lastSend;
      const r = await invoke<{ tab: number; added: number; updated: number }>("cad_assembly_in_context", { instance });
      await store.changeTabs("cad_tab_activate", { id: r.tab });
      return r;
    },

    /** Cambia el ensamble (deshacible); lo crea si no hay */
    editAssembly(mutate: (a: Assembly) => void, join = false) {
      return commit((d) => {
        const a = d.assembly ?? { instances: [], mates: [], next_id: 1 };
        mutate(a);
        // Sin uniones ni acoplamientos colgando de lo que se borró (EN0)
        pruneAssembly(a);
        d.assembly = a;
      }, join);
    },

    /** Piezas que hay justo antes de la operación (para elegirlas en su diálogo) */
    partsBefore(featureId: number): Promise<PartView[]> {
      const d = doc();
      const index = d?.features.findIndex((f) => f.id === featureId) ?? -1;
      if (!d || index < 0) return Promise.resolve([]);
      return invoke<PartView[]>("cad_parts_at", { document: d, index });
    },

    /** Cambia nombre, color o visibilidad de una pieza (deshacible; no recalcula) */
    setPartProps(id: PartId, change: Omit<Partial<PartProps>, "part">) {
      return commit((d) => {
        const list = [...(d.parts ?? [])];
        const i = list.findIndex((p) => samePart(p.part, id));
        const next = { ...(i >= 0 ? list[i] : { part: id }), ...change };
        if (i >= 0) list[i] = next;
        else list.push(next);
        d.parts = list;
      });
    },

    /** STEP o IGES (el backend lo reconoce por el contenido); devuelve el aviso de la operación nueva, si tiene */
    async importStep(path: string, op: BodyOp = "join"): Promise<string | undefined> {
      // El backend cambia el documento y descarta el borrador
      setDraft(undefined);
      setSelected(undefined);
      setBusy(true);
      try {
        const r = await invoke<CadResult>("cad_import_step", { path, op });
        await apply(r);
        await store.syncDocument();
        const last = r.status[r.status.length - 1];
        return last && (last.state === "warning" || last.state === "error") ? last.message : undefined;
      } finally {
        setBusy(false);
      }
    },

    // Escaneo → CAD
    scanPick: (kind: "plane" | "cylinder" | "cone" | "torus", triangle: number) => invoke<ScanPick>("cad_scan_pick", { kind, triangle, options: null }),
    scanDetect: () => invoke<Detection[]>("cad_scan_detect", { options: null }),

    async scanAdd(feature: ScanFeature) {
      setDraft(undefined);
      setSelected(undefined);
      const before = committed();
      setBusy(true);
      try {
        await apply(await invoke<CadResult>("cad_scan_add", { feature, options: null }));
        if (before) {
          undoStack.push(before);
          redoStack.length = 0;
          setHistoryVersion((v) => v + 1);
        }
        await store.syncDocument();
      } finally {
        setBusy(false);
      }
    },

    /** Molde de dos mitades alrededor del escaneo (cavidad, llaves y bebedero) */
    scanMold: (options: MoldOptions) => store.scanCommand("cad_scan_mold", { options }),
    /** El árbol que propone el asistente para reconstruir el escaneo */
    scanPropose: () => invoke<ReconstructProposal>("cad_scan_propose", { options: null }),
    /** Crea las operaciones de los pasos elegidos de la propuesta */
    scanApply: (steps: number[]) => store.scanCommand("cad_scan_apply", { steps, options: null }),
    /** Revolución del perfil del escaneo cortado por un plano que contiene el eje (piezas torneadas) */
    scanTurned: (origin: P3, direction: P3) => store.scanCommand("cad_scan_turned", { origin, direction, op: "new" }),
    /** Recubrimiento por `count` cortes paralelos, perpendiculares a `direction` */
    scanSkin: (direction: P3, count: number) => store.scanCommand("cad_scan_skin", { direction, count, ruled: false, op: "new" }),
    /** Un comando del backend que agrega operaciones desde el escaneo y devuelve el resultado */
    async scanCommand(command: string, args: Record<string, unknown>) {
      setDraft(undefined);
      setSelected(undefined);
      const before = committed();
      setBusy(true);
      try {
        await apply(await invoke<CadResult>(command, args));
        if (before) {
          undoStack.push(before);
          redoStack.length = 0;
          setHistoryVersion((v) => v + 1);
        }
        await store.syncDocument();
      } finally {
        setBusy(false);
      }
    },

    /** El backend agregó operaciones por su cuenta: traer el documento sin perder el historial */
    async syncDocument() {
      const d = await invoke<CadDocument | null>("cad_get_document");
      setDoc(d);
      const last = d?.features[d.features.length - 1];
      if (last) setSelected(last.id);
    },
  };
  return store;
}

export type CadStore = ReturnType<typeof createCadStore>;
