// Acciones de Diseñar: crear operaciones con lo elegido en el visor. Las usan
// la barra de herramientas del visor, el menú del clic derecho y el panel.

import { createSignal } from "solid-js";
import { t as tr } from "./i18n.ts";
import { invoke } from "@tauri-apps/api/core";
import { open } from "./files";
import { tBackend } from "./i18nBackend";
import {
  METRIC_HOLES,
  boltLengthFor,
  type P3,
  emptySketch,
  addEntity,
  addPoint,
  addProjected,
  offsetPlane,
  samePart,
  type AxisSpec,
  type CadStore,
  type Feature,
  type FeatureKind,
  hasScanPiece,
  type FaceRef,
  type P2,
  type PartId,
  type PlaneSpec,
  type PointSpec,
  type EdgeRef,
  type RefPick,
  type Sketch,
  type PrimitiveShape,
  defaultGear,
  type RegionSelection,
  type LibraryPart,
} from "./cad";
import { libraryCatalog, libraryName } from "./library";
import type { CadUi } from "./cadUi";
import { whyNoRegions } from "./sketchCheck";

export function createDesignActions(store: CadStore, ui: CadUi) {
  // Aviso corto (falta un sketch…); lo muestra el visor
  const [notice, setNotice] = createSignal<string>();

  const features = () => store.doc()?.features ?? [];
  const selectedFeature = () => features().find((f) => f.id === store.selected());
  const sketches = () => features().filter((f) => f.kind.type === "sketch");
  const toolFeatures = () => features().filter((f) => ["extrude", "revolve", "primitive", "import", "derived", "scan_body", "sweep", "pattern", "thicken", "rib", "thread", "sheet_metal", "flange", "hole", "loft"].includes(f.kind.type));

  const say = (msg: string) => {
    setNotice(msg);
    setTimeout(() => setNotice((m) => (m === msg ? undefined : m)), 4000);
  };

  // ─── Agregar operaciones ─────────────────────────────────────────────

  const createSketch = async (plane: PlaneSpec, content?: Sketch, offset = 0) => {
    const id = await store.addFeature({ type: "sketch", plane, offset, sketch: content ?? emptySketch() });
    // Pegado: se calcula antes de abrirlo (necesita su plano)
    if (content) await store.settled();
    ui.editSketch(id);
  };

  /** Nuevo sketch en el plano o la cara elegida; sin elegir, se pide dónde. Con `content`, pega ese dibujo */
  const startSketch = async (content?: Sketch) => {
    const newSketch = (plane: PlaneSpec, offset?: number) => createSketch(plane, content, offset);
    const picks = ui.picks();
    // Una región de otro sketch: el nuevo va en el mismo plano, encima (el otro no cambia)
    const region = picks.find((p) => p.kind === "region");
    const host = region?.kind === "region" ? features().find((f) => f.id === region.sketch) : undefined;
    if (host?.kind.type === "sketch") {
      ui.clearPicks();
      return newSketch(host.kind.plane, host.kind.offset);
    }
    const plane = picks.find((p) => p.kind === "plane");
    if (plane?.kind === "plane") {
      ui.clearPicks();
      return newSketch({ type: plane.plane });
    }
    const ref = picks.find((p) => p.kind === "refplane");
    if (ref?.kind === "refplane") {
      ui.clearPicks();
      return newSketch({ type: "reference", feature: ref.feature });
    }
    const face = picks.find((p) => p.kind === "face");
    if (face?.kind === "face") {
      const ref = await store.faceRef(face.face);
      ui.clearPicks();
      return newSketch({ type: "face", face: ref });
    }
    ui.setPick({
      kind: "place",
      prompt: hasScanPiece(store.doc())
        ? tr("Clic en la pieza donde va el sketch (o en un plano base, una cara plana u otro sketch)")
        : content
          ? tr("Elegir dónde se pega el sketch: un plano base, una cara plana u otro sketch")
          : tr("Elegir dónde va el sketch: un plano base, una cara plana u otro sketch"),
      done: (spec, offset) => void newSketch(spec, offset),
    });
  };

  /** Pega el sketch entero copiado como un sketch nuevo (en el plano elegido o se pide uno) */
  const pasteSketch = () => {
    const copy = ui.sketchCopy();
    if (!copy) return say(tr("No hay un sketch copiado («Copiar el sketch entero» en el panel del sketch)"));
    void startSketch(structuredClone(copy));
  };

  /** Sketch envuelto en la cara elegida (o se pide una) */
  const startSurfaceSketch = async () => {
    const make = async (face: FaceRef) => {
      const id = await store.addFeature({ type: "surface_sketch", face, sketch: emptySketch() });
      await store.settled();
      ui.editSketch(id);
    };
    const face = ui.picks().find((p) => p.kind === "face");
    if (face?.kind === "face") {
      const ref = await store.faceRef(face.face);
      ui.clearPicks();
      return make(ref);
    }
    ui.setPick({ kind: "face", prompt: tr("Elegir la cara sobre la que va el sketch (un cilindro, un cono, una superficie…)"), done: (ref) => void make(ref) });
  };

  /** Regiones elegidas en el visor, del primer sketch que tenga alguna */
  const pickedRegions = (): { sketch: number; points: P2[] } | undefined => {
    const regs = ui.picks().flatMap((p) => (p.kind === "region" ? [p] : []));
    if (!regs.length) return undefined;
    const sketch = regs[0].sketch;
    const view = store.sketchView(sketch);
    if (!view) return undefined;
    const points = regs.filter((r) => r.sketch === sketch).map((r) => view.regions[r.region]?.sample).filter((p): p is P2 => !!p);
    return { sketch, points };
  };

  /**
   * Sketch de curvas sin regiones cerradas (el elegido o el último) sobre el que extruir o
   * revolucionar da una superficie en vez de un sólido
   */
  const openCurvesSketch = (): Feature | undefined => {
    const sel = selectedFeature();
    const s = sel?.kind.type === "sketch" ? sel : [...sketches()].pop();
    if (!s || s.kind.type !== "sketch" || (store.sketchView(s.id)?.regions.length ?? 0) > 0) return undefined;
    return s.kind.sketch.entities.some((e) => !e.construction && e.geometry.type !== "point") ? s : undefined;
  };

  /** Sketch al que apuntan extrusiones y revoluciones nuevas: el elegido o el último */
  const targetSketch = (): Feature | undefined => {
    const sel = selectedFeature();
    if (sel?.kind.type === "sketch") return sel;
    // sin selección: el último con regiones (no los automáticos de agujero o cara); si ninguno, el último
    return [...sketches()].reverse().find((s) => (store.sketchView(s.id)?.regions.length ?? 0) > 0) ?? [...sketches()].pop();
  };

  /** El sketch no tiene regiones: avisa por qué (extremos sueltos, cruces...) */
  const noRegions = (s: Feature): boolean => {
    const view = store.sketchView(s.id);
    if (!view || view.regions.length > 0 || s.kind.type !== "sketch") return false;
    say(whyNoRegions(view.sketch));
    return true;
  };

  /** Sketches con alguna región cerrada (perfiles posibles) */
  const profileSketches = () => sketches().filter((s) => (store.sketchView(s.id)?.regions.length ?? 0) > 0);

  /** Barrido: perfil = el sketch de las regiones elegidas (o el último con regiones); camino = otro sketch */
  const addSweep = () => {
    const picked = pickedRegions();
    const profile = picked ? sketches().find((f) => f.id === picked.sketch) : [...profileSketches()].pop();
    const path = [...sketches()].reverse().find((s) => s.id !== profile?.id && !profileSketches().includes(s)) ?? [...sketches()].reverse().find((s) => s.id !== profile?.id);
    // Sin perfil cerrado: con dos sketches de curvas, superficie (las curvas del anteúltimo por el
    // último); con uno solo, un tubo por ese camino (el diálogo deja cambiar el tipo de perfil)
    if (!profile) {
      const list = sketches();
      const prev = list[list.length - 2];
      const curves = prev?.kind.type === "sketch" && prev.kind.sketch.entities.some((e) => !e.construction && e.geometry.type !== "point");
      return curves ? addSurfaceSweep() : addTube();
    }
    if (!path) return say(tr("Hacen falta dos sketches: el perfil (una región cerrada) y el camino"));
    ui.clearPicks();
    void store.addFeature({
      type: "sweep",
      sketch: profile.id,
      regions: picked ? { type: "points", points: picked.points } : { type: "all" },
      path: { type: "sketch", sketch: path.id, entities: [] },
      op: "join",
    });
  };

  /** Barrido circular (tubo, cable) por el último sketch o la última curva del historial */
  const addTube = () => {
    const doc = store.doc();
    const last = [...(doc?.features ?? [])].reverse().find((f) => f.kind.type === "sketch" || f.kind.type === "helix" || f.kind.type === "sketch3d" || f.kind.type === "curve");
    if (!last) return say(tr("Primero hace falta un camino: un sketch, una hélice o una curva"));
    const path = last.kind.type === "sketch" ? { type: "sketch" as const, sketch: last.id, entities: [] } : { type: "curve" as const, feature: last.id };
    ui.clearPicks();
    void store.addFeature({ type: "sweep", sketch: last.id, regions: { type: "all" }, path, op: "join", circle: 2 });
  };

  /** Grabado o relieve con el último sketch envuelto */
  const addWrap = (emboss: boolean) => {
    const s = [...(store.doc()?.features ?? [])].reverse().find((f) => f.kind.type === "surface_sketch");
    if (!s) return say(tr("Primero un sketch envuelto: «Sketch» sobre una cara curva, con regiones cerradas"));
    ui.clearPicks();
    void store.addFeature({ type: "wrap", sketch: s.id, depth: 1, emboss });
  };

  /** Línea de partición: las caras elegidas, partidas por la planta (se cambia en el diálogo) */
  const startSplitFaces = async () => {
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const faces = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "split_faces", faces, tool: { type: "plane", plane: { type: "xy" } } });
  };

  /** Girar caras: las elegidas, con bisagra en Z (se cambia en el diálogo) */
  const startRotateFace = async () => {
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const faces = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "rotate_face", faces, axis: { type: "z" }, angle: 10 });
  };

  /** Chaflán del vértice elegido (o elegirlo en el diálogo) */
  const startVertexChamfer = async () => {
    const v = ui.picks().find((p) => p.kind === "vertex");
    ui.clearPicks();
    const refs: RefPick[] =
      v?.kind === "vertex" ? [{ type: "point", point: await invoke<PointSpec>("cad_vertex_spec", { point: v.at }).catch((): PointSpec => ({ type: "at", point: v.at })) }] : [];
    void store.addFeature({ type: "vertex_chamfer", vertex: { type: "picked", refs }, distance: 2 });
  };

  /** Redondeo completo con tres caras elegidas: las dos paralelas opuestas son los costados */
  const startFullRound = async () => {
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    if (picked.length !== 3) return say(tr("Elegir tres caras: los dos costados paralelos y la del medio"));
    const infos = await Promise.all(picked.map((f) => invoke<{ normal: P3 }>("cad_face_info", { face: f })));
    const dot = (a: P3, b: P3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    const pair = [[0, 1], [0, 2], [1, 2]].find(([i, j]) => dot(infos[i].normal, infos[j].normal) < -0.999);
    if (!pair) return say(tr("Dos de las tres caras tienen que ser paralelas y opuestas (los costados)"));
    const middle = [0, 1, 2].find((k) => !pair.includes(k))!;
    const [a, m, b] = await Promise.all([picked[pair[0]], picked[middle], picked[pair[1]]].map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "full_round", side_a: a, middle: m, side_b: b });
  };

  /** Redondeo de cara: con dos caras elegidas, una de cada lado (después se suman más en el diálogo) */
  const startFaceBlend = async () => {
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const refs = await Promise.all(picked.slice(0, 2).map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "face_blend", a: refs[0] ? [refs[0]] : [], b: refs[1] ? [refs[1]] : [], radius: 2 });
  };

  /** Superficie por transición: por las curvas de los dos últimos sketches */
  const addSurfaceLoft = () => {
    const list = sketches();
    if (list.length < 2) return say(tr("Hacen falta dos sketches con curvas"));
    ui.clearPicks();
    void store.addFeature({ type: "surface_loft", sections: list.slice(-2).map((s) => ({ sketch: s.id, entities: [] })), ruled: false });
  };

  /** Superficie por barrido: las curvas del anteúltimo sketch por el último */
  const addSurfaceSweep = () => {
    const list = sketches();
    if (list.length < 2) return say(tr("Hacen falta dos sketches: las curvas del perfil y el camino"));
    const [profile, path] = list.slice(-2);
    ui.clearPicks();
    void store.addFeature({ type: "surface_sweep", sketch: profile.id, entities: [], path: { type: "sketch", sketch: path.id, entities: [] } });
  };

  /** Engrosar las caras elegidas (si no hay, se eligen en la caja del diálogo) */
  const startThicken = async () => {
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const faces = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "thicken", faces, thickness: 2, op: "join" });
  };

  const startMoveFace = async () => {
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const faces = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "move_face", faces, distance: 5 });
  };

  /**
   * Rosca en la cara cilíndrica elegida: un eje (el cilindro es el diámetro
   * nominal) o un agujero (es el menor). El paso sale del métrico más cercano.
   */
  const startThread = async () => {
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    const face = ui.picks().find((p) => p.kind === "face");
    if (!face || face.kind !== "face") return say(tr("Elegir primero la cara cilíndrica: el eje o el agujero que se rosca"));
    const info = await invoke<{ surface: string; radius?: number | null }>("cad_face_info", { face: face.face });
    if (info.surface !== "cylinder" || !info.radius) return say(tr("La rosca va sobre una cara cilíndrica"));
    const d = 2 * info.radius;
    const near = METRIC_HOLES.reduce((best, m) => {
      const err = Math.min(Math.abs(m.nominal - d), Math.abs(m.nominal - 1.082532 * m.pitch - d));
      return err < best.err ? { m, err } : best;
    }, { m: METRIC_HOLES[0], err: Infinity });
    const ref = await store.faceRef(face.face);
    ui.clearPicks();
    void store.addFeature({ type: "thread", face: ref, pitch: near.err < 0.3 ? near.m.pitch : 1, length: 0, flip: false, left: false, clearance: 0 });
  };

  /** Nervio con el sketch elegido en el árbol (o el último): sus líneas hasta el sólido */
  const startRib = () => {
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    const sel = selectedFeature();
    // el nervio solo usa líneas que no sean de construcción
    const hasLines = (f: Feature) => f.kind.type === "sketch" && f.kind.sketch.entities.some((e) => e.geometry.type === "line" && !e.construction);
    const sketch = sel?.kind.type === "sketch" ? sel : [...sketches()].reverse().find(hasLines);
    if (!sketch) return say(tr("Primero un sketch con la línea del nervio, en un plano que corte el sólido"));
    void store.addFeature({ type: "rib", sketch: sketch.id, thickness: 2, flip: false });
  };

  /** Reemplazar cara: las caras elegidas; con dos o más, la última es hasta dónde llegan */
  const startReplaceFace = async () => {
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const refs = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    const target: PlaneSpec = refs.length >= 2 ? { type: "face", face: refs.pop()! } : { type: "xy" };
    void store.addFeature({ type: "replace_face", faces: refs, target });
  };

  /**
   * Carcasa que copia la piel del escaneo (pieza nueva, 2 mm hacia afuera); con `patch`, solo
   * lo que cae bajo las regiones del sketch elegido o del último (férula, almohadilla, tapa)
   */
  /**
   * Espesor sobre piel (cuerpo, carcasa, parche y pincel del escaneo en uno): con regiones
   * elegidas, el parche bajo ellas; si no, la carcasa de todo el escaneo. Forma, dónde (todo,
   * bajo un sketch, pintado) y qué hacer con las piezas se cambian en el diálogo.
   */
  const addSkinThickness = () => {
    const picked = pickedRegions();
    ui.clearPicks();
    const region = picked ? { sketch: picked.sketch, regions: { type: "points" as const, points: picked.points } } : null;
    void store.addFeature({ type: "scan_body", offset: 0.2, thickness: 2, faces: 20000, op: "new", region });
  };

  /** Cara al escaneo: las caras elegidas hasta la piel del escaneo */
  const startFaceToScan = async () => {
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const refs = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    void store.addFeature({ type: "face_to_scan", faces: refs, offset: 0 });
  };

  /**
   * Colocar sobre la piel: clic en el escaneo → la normal de la piel en ese punto (referencia
   * que sigue al escaneo), un cilindro apoyado en ella (la forma se cambia en el diálogo) y su
   * base llevada hasta la piel, así se amolda aunque la piel sea curva.
   */
  const placeOnSkinAt = async (at: P3, triangle: number, shape: PrimitiveShape = { type: "cylinder", radius: 5, height: 10 }) => {
    try {
      await store.scanAdd({ kind: "ref_normal", triangle, at });
      const axis = [...(store.doc()?.features ?? [])].reverse().find((f) => f.kind.type === "axis" && f.kind.def.type === "scan");
      if (!axis || axis.kind.type !== "axis" || axis.kind.def.type !== "scan") return;
      const n = axis.kind.def.direction;
      const lift = 2;
      const id = await store.addFeature({
        type: "primitive",
        shape,
        origin: [0, 0, lift],
        z: [0, 0, 1],
        x: [1, 0, 0],
        op: "new",
        on: { type: "reference", feature: axis.id },
      });
      // La base (a `lift` de la piel) llevada hasta la piel: se amolda
      const base: P3 = [at[0] + n[0] * lift, at[1] + n[1] * lift, at[2] + n[2] * lift];
      // La cara de abajo: «abajo» en cilindros y conos, «-z» en cajas
      const bottom = shape.type === "box" ? "-z" : "abajo";
      await store.addFeature({ type: "face_to_scan", faces: [{ point: base, normal: [-n[0], -n[1], -n[2]], tags: [{ feature: id, name: bottom }] }], offset: 0 });
      store.select(id);
    } catch (e) {
      say(String(e));
    }
  };
  const placeOnSkin = () =>
    ui.setPick({
      kind: "scan_point",
      prompt: tr("Clic en la piel del escaneo donde va la pieza"),
      done: (at, triangle) => {
        ui.setPick({ kind: "none" });
        void placeOnSkinAt(at, triangle);
      },
    });

  /** Relieve sobre la piel del escaneo: las regiones elegidas o el último sketch, 1,5 mm parejo */
  const addRelief = () => {
    const picked = pickedRegions();
    const s = picked ? sketches().find((f) => f.id === picked.sketch) : targetSketch();
    if (!s) return say(tr("Primero un sketch con el texto o la forma, frente a la piel del escaneo"));
    if (!picked && noRegions(s)) return;
    ui.clearPicks();
    void store.addFeature({
      type: "relief",
      sketch: s.id,
      regions: picked ? { type: "points", points: picked.points } : { type: "all" },
      height: 1.5,
      mode: "even",
      op: "new",
    });
  };

  /** Patrón a lo largo del último sketch (o de la operación elegida, si tiene herramienta) */
  const addCurvePattern = () => {
    const sel = selectedFeature();
    const features = sel && toolFeatures().includes(sel) ? [sel.id] : [];
    const path = [...sketches()].pop();
    if (!path) return say(tr("Primero un sketch con el camino (líneas o arcos)"));
    void store.addFeature({ type: "pattern", features, pattern: { type: "curve", path: { type: "sketch", sketch: path.id, entities: [] }, count: 4 } });
  };

  /** Patrón sobre superficie: la cara curva elegida, con una grilla de 4 × 2 copias */
  const addSurfacePattern = async () => {
    const sel = selectedFeature();
    const features = sel && toolFeatures().includes(sel) ? [sel.id] : [];
    const face = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []))[0];
    if (face === undefined) return say(tr("Elige primero la cara curva donde van las copias"));
    const ref = await store.faceRef(face);
    ui.clearPicks();
    void store.addFeature({ type: "pattern", features, pattern: { type: "surface", face: ref, count_u: 4, count_v: 1 } });
  };

  /** Cadena: eslabones a distancia fija sobre el último sketch, girando con el camino */
  const addChainPattern = () => {
    const sel = selectedFeature();
    const features = sel && toolFeatures().includes(sel) ? [sel.id] : [];
    const path = [...sketches()].pop();
    if (!path) return say(tr("Primero un sketch con el camino (líneas o arcos)"));
    void store.addFeature({ type: "pattern", features, pattern: { type: "chain", path: { type: "sketch", sketch: path.id, entities: [] }, spacing: 10, count: 0 } });
  };

  /** Agujero M6 pasante en los puntos del sketch elegido (o el último) */
  /** Sketch con centros para agujeros: puntos sueltos o círculos */
  const hasCenters = (f: Feature) =>
    f.kind.type === "sketch" && f.kind.sketch.entities.some((e) => !e.construction && (e.geometry.type === "point" || e.geometry.type === "circle"));
  const holeIn = (sketch: number) => {
    const m6 = METRIC_HOLES.find((h) => h.size === "M6")!;
    void store.addFeature({ type: "hole", sketch, points: [], diameter: m6.clearance, depth: { type: "through_all" }, style: { type: "simple" }, tip_angle: 118, thread: null });
  };
  /**
   * Agujero en una cara plana sin dibujar antes: el sketch con el centro se
   * crea solo (aparece en el árbol, sin entrar a editarlo). Sin `at`, en el
   * centro de la cara
   */
  const holeOnFace = async (face: number, at?: P3) => {
    const info = await invoke<{ surface: string; point: P3 }>("cad_face_info", { face });
    if (info.surface !== "plane") return say(tr("Esa cara no es plana: el agujero va en una cara plana"));
    const ref = await store.faceRef(face);
    const p = at ?? info.point;
    const id = await store.addFeature({ type: "sketch", plane: { type: "face", face: ref }, offset: 0, sketch: emptySketch() }, tr("Centros del agujero"));
    await store.settled();
    const plane = store.sketchView(id)?.plane;
    if (!plane) return say(tr("No se pudo ubicar el plano de la cara"));
    const d = [p[0] - plane.origin[0], p[1] - plane.origin[1], p[2] - plane.origin[2]];
    const [x, n] = [plane.x_dir, plane.normal];
    const y = [n[1] * x[2] - n[2] * x[1], n[2] * x[0] - n[0] * x[2], n[0] * x[1] - n[1] * x[0]];
    const dot = (a: number[], b: number[]) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    // Redondeado a la milésima: el centro de la cara no queda en 9.9999999
    const xy: P2 = [Math.round(dot(d, x) * 1000) / 1000, Math.round(dot(d, y) * 1000) / 1000];
    await store.updateFeature(id, (f) => {
      if (f.kind.type === "sketch") addEntity(f.kind.sketch, { type: "point", point: addPoint(f.kind.sketch, xy) });
    });
    await store.settled();
    holeIn(id);
  };
  /**
   * Agujero: en los centros del sketch elegido (o del último, si tiene); con
   * una cara elegida, en su centro; si no, se hace clic en la cara donde va
   */
  const addHole = () => {
    const sel = selectedFeature();
    if (sel && hasCenters(sel)) return holeIn(sel.id);
    const face = ui.picks().find((p) => p.kind === "face");
    if (face?.kind === "face") {
      ui.clearPicks();
      return void holeOnFace(face.face);
    }
    const last = [...sketches()].pop();
    if (last && hasCenters(last)) return holeIn(last.id);
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    ui.setPick({
      kind: "hole",
      prompt: tr("Clic en la cara plana donde va el agujero (cerca del centro de la cara, se ancla al centro)"),
      done: (face, at) => void holeOnFace(face, at),
    });
  };

  /** Transición entre los dos últimos sketches con regiones */
  const addLoft = () => {
    const list = profileSketches().slice(-2);
    // Sin dos regiones cerradas pero con dos sketches de curvas: superficie
    if (list.length < 2 && sketches().length >= 2 && openCurvesSketch()) return addSurfaceLoft();
    if (list.length < 2) return say(tr("Hacen falta al menos dos sketches con una región cerrada, en planos distintos"));
    void store.addFeature({ type: "loft", sections: list.map((s) => ({ sketch: s.id, regions: { type: "all" } })), ruled: false, op: "join" });
  };

  /**
   * Extruir una cara plana del sólido: se crea solo (sin entrar a editarlo) un
   * sketch en la cara con su contorno ligado a las aristas, así sigue al
   * sólido si cambia, y se extruye esa región
   */
  const extrudeFace = async (face: number) => {
    const info = await invoke<{ surface: string }>("cad_face_info", { face });
    if (info.surface !== "plane") return say(tr("Esa cara no es plana: se extruyen caras planas (o regiones de un sketch)"));
    const ref = await store.faceRef(face);
    const id = await store.addFeature({ type: "sketch", plane: { type: "face", face: ref }, offset: 0, sketch: emptySketch() }, tr("Contorno de la cara"));
    await store.settled();
    const plane = store.sketchView(id)?.plane;
    if (!plane) return say(tr("No se pudo ubicar el plano de la cara"));
    const edges = await store.projectFace(face, plane);
    await store.updateFeature(id, (f) => {
      if (f.kind.type === "sketch") addProjected(f.kind.sketch, edges, (i) => ({ edge: edges[i].ref }));
    });
    await store.settled();
    void store.addFeature({ type: "extrude", sketch: id, regions: { type: "all" }, extent: { type: "blind", distance: 10 }, reverse: false, op: "join" });
  };

  const addExtrude = () => {
    // Con regiones elegidas en el visor se extruyen esas; con una cara plana, esa
    // cara; si no, todo el sketch
    const picked = pickedRegions();
    const face = ui.picks().find((p) => p.kind === "face");
    if (!picked && face?.kind === "face") {
      ui.clearPicks();
      return void extrudeFace(face.face);
    }
    // Curvas sin regiones cerradas: superficie (el diálogo deja cambiar el resultado)
    if (!picked && openCurvesSketch()) return addSurfaceExtrude();
    const s = picked ? sketches().find((f) => f.id === picked.sketch) : targetSketch();
    if (!s) return say(tr("Primero hace falta un sketch con una región cerrada"));
    if (!picked && noRegions(s)) return;
    ui.clearPicks();
    const regions: RegionSelection = picked ? { type: "points", points: picked.points } : { type: "all" };
    // Un sketch apoyado en la pieza escaneada: una capa de 2 mm que la sigue, unida a la
    // pieza (el diálogo cambia a recta, hasta la pieza o grabar; PLAN_ESCANEO N3)
    if (onScanPiece(s)) {
      void store.addFeature({ type: "relief", sketch: s.id, regions, map: { type: "project" }, height: 2, mode: "even", op: "join" });
      return;
    }
    void store.addFeature({ type: "extrude", sketch: s.id, regions, extent: { type: "blind", distance: 10 }, reverse: false, op: "join" });
  };

  /** El sketch está en un plano tomado de la piel de la pieza escaneada («Sketch» + clic en la pieza) */
  const onScanPiece = (s: { kind: FeatureKind }) => {
    const doc = store.doc();
    if (!hasScanPiece(doc) || s.kind.type !== "sketch" || s.kind.plane.type !== "reference") return false;
    const feature = s.kind.plane.feature;
    const ref = doc?.features.find((f) => f.id === feature);
    return ref?.kind.type === "plane" && ref.kind.def.type === "scan";
  };

  /** Chapa: las regiones elegidas o todo el último sketch, de 2 mm (radio 2, K 0,44) */
  const addSheetMetal = () => {
    const picked = pickedRegions();
    const s = picked ? sketches().find((f) => f.id === picked.sketch) : targetSketch();
    if (!s) return say(tr("Primero hace falta un sketch con una región cerrada"));
    if (!picked && noRegions(s)) return;
    ui.clearPicks();
    void store.addFeature({
      type: "sheet_metal",
      sketch: s.id,
      regions: picked ? { type: "points", points: picked.points } : { type: "all" },
      thickness: 2,
      radius: 2,
      k_factor: 0.44,
      flip: false,
      op: store.result()?.body ? "new" : "join",
    });
  };

  /** Superficie extruida con todas las curvas del sketch elegido (o del último) */
  const addSurfaceExtrude = () => {
    const s = openCurvesSketch() ?? targetSketch();
    if (!s) return say(tr("Primero hace falta un sketch con curvas (abiertas o cerradas)"));
    ui.clearPicks();
    void store.addFeature({ type: "surface_extrude", sketch: s.id, entities: [], extent: { type: "blind", distance: 10 }, reverse: false });
  };

  /** Superficie de revolución: eje = la primera línea de construcción del sketch, o Z */
  const addSurfaceRevolve = () => {
    const s = openCurvesSketch() ?? targetSketch();
    if (!s || s.kind.type !== "sketch") return say(tr("Primero hace falta un sketch con curvas (abiertas o cerradas)"));
    ui.clearPicks();
    const axisLine = s.kind.sketch.entities.find((e) => e.construction && e.geometry.type === "line");
    const axis: AxisSpec = axisLine ? { type: "sketch_line", sketch: s.id, line: axisLine.id } : { type: "z" };
    void store.addFeature({ type: "surface_revolve", sketch: s.id, entities: [], axis, angle: 360 });
  };

  /** Relleno del borde de aristas elegido (si no hay, se elige en el diálogo) */
  const startFill = async () => {
    if (!store.result()?.body) return say(tr("Primero hace falta una superficie o un sólido con un borde que cerrar"));
    const picked = ui.picks().flatMap((p) => (p.kind === "edge" ? [p.edge] : []));
    const edges = await Promise.all(picked.map((e) => store.edgeRef(e)));
    ui.clearPicks();
    void store.addFeature({ type: "fill", edges, tangent: picked.length > 0 });
  };

  /** Coser las piezas elegidas (sin elegir: todas las superficies) */
  const addSew = () => {
    const surfaces = (store.result()?.parts ?? []).filter((p) => p.surface).map((p) => p.id);
    const picked = pickedParts();
    const parts = picked.length > 0 ? picked : surfaces;
    if (parts.length === 0) return say(tr("No hay superficies para coser"));
    void store.addFeature({ type: "sew", parts, solid: true, tolerance: 0.01 });
  };

  /** Pestaña en la arista elegida (si no hay, se elige en el diálogo) */
  const startFlange = async () => {
    if (!store.result()?.body) return say(tr("Primero hace falta una chapa"));
    const pick = ui.picks().find((p) => p.kind === "edge");
    const edge = pick?.kind === "edge" ? await store.edgeRef(pick.edge) : undefined;
    ui.clearPicks();
    void store.addFeature({ type: "flange", edge: edge ?? null, length: 20, angle: 90, flip: false });
  };

  /** El desarrollo de la chapa (la última pieza) como pieza nueva */
  const addFlatSolid = () => {
    if (!store.result()?.body) return say(tr("Primero hace falta una chapa"));
    void store.addFeature({ type: "flat_solid", part: null });
  };

  /** Los cortes hechos sobre el desarrollo como pieza, llevados a la chapa doblada */
  const addRefold = () => {
    if (!store.doc()?.features.some((f) => f.kind.type === "flat_solid")) return say(tr("Primero hace falta un desarrollo como pieza, con los cortes hechos sobre él"));
    void store.addFeature({ type: "refold", flat: null });
  };

  const addRevolve = () => {
    const picked = pickedRegions();
    if (!picked && openCurvesSketch()) return addSurfaceRevolve();
    const s = picked ? sketches().find((f) => f.id === picked.sketch) : targetSketch();
    if (!s || s.kind.type !== "sketch") return say(tr("Primero hace falta un sketch con una región cerrada"));
    if (!picked && noRegions(s)) return;
    ui.clearPicks();
    // Eje: la línea central del sketch, si no la primera de construcción, o Z
    const lines = s.kind.sketch.entities.filter((e) => e.geometry.type === "line");
    const axisLine = lines.find((e) => e.axis) ?? lines.find((e) => e.construction);
    const axis: AxisSpec = axisLine ? { type: "sketch_line", sketch: s.id, line: axisLine.id } : { type: "z" };
    const regions: RegionSelection = picked ? { type: "points", points: picked.points } : { type: "all" };
    void store.addFeature({ type: "revolve", sketch: s.id, regions, axis, angle: 360, op: "join" });
  };

  const primitive = (s: Extract<FeatureKind, { type: "primitive" }>["shape"]): Extract<FeatureKind, { type: "primitive" }> => ({
    type: "primitive",
    shape: s,
    origin: [0, 0, 0],
    z: [0, 0, 1],
    x: [1, 0, 0],
    op: "join",
  });

  /** Redondeo o chaflán con las aristas ya elegidas; si no hay, se eligen en la caja del diálogo */
  const startEdges = async (kind: "fillet" | "chamfer" | "surface_extend") => {
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    const picked = ui.picks().flatMap((p) => (p.kind === "edge" ? [p.edge] : []));
    const edges = await Promise.all(picked.map((e) => store.edgeRef(e)));
    ui.clearPicks();
    if (kind === "fillet") void store.addFeature({ type: "fillet", edges, radius: 1 });
    else if (kind === "surface_extend") void store.addFeature({ type: "surface_extend", edges, distance: 5 });
    else void store.addFeature({ type: "chamfer", edges, distance: 1 });
  };

  /** Vaciado o desmolde con las caras ya elegidas; si no hay, se eligen en la caja del diálogo */
  const startFaces = async (kind: "shell" | "draft" | "delete_face") => {
    if (!store.result()?.body) return say(tr("Primero hace falta un sólido"));
    const picked = ui.picks().flatMap((p) => (p.kind === "face" ? [p.face] : []));
    const faces = await Promise.all(picked.map((f) => store.faceRef(f)));
    ui.clearPicks();
    if (kind === "shell") void store.addFeature({ type: "shell", faces, thickness: 1 });
    else if (kind === "delete_face") void store.addFeature({ type: "delete_face", faces });
    else void store.addFeature({ type: "draft", faces, neutral: { type: "xy" }, angle: 3 });
  };

  // El menú del visor las usa con lo elegido
  ui.setActions({
    sketch: () => void startSketch(),
    fillet: () => void startEdges("fillet"),
    chamfer: () => void startEdges("chamfer"),
    shell: () => void startFaces("shell"),
    draft: () => void startFaces("draft"),
  });

  const addPattern = (kind: "linear" | "circular" | "spiral" | "table" | "fill" | "points") => {
    const sel = selectedFeature();
    const features = sel && toolFeatures().includes(sel) ? [sel.id] : [];
    if (kind === "points") {
      // Los puntos: el último sketch con puntos sueltos que no sea el de lo que se repite
      const own = sel && "sketch" in sel.kind ? (sel.kind as { sketch: number }).sketch : undefined;
      const withPoints = sketches()
        .filter((s) => s.id !== own && s.kind.type === "sketch" && s.kind.sketch.entities.some((e) => e.geometry.type === "point" && !e.construction))
        .pop();
      if (!withPoints) return say(tr("Primero un sketch con puntos sueltos (y la operación que se repite)"));
      void store.addFeature({ type: "pattern", features, pattern: { type: "points", sketch: withPoints.id, points: [] } });
      return;
    }
    if (kind === "fill") {
      // La región a llenar: el último sketch con una región cerrada que no sea el de lo que se repite
      const own = sel && "sketch" in sel.kind ? (sel.kind as { sketch: number }).sketch : undefined;
      // (con el diálogo de una operación abierto la vista previa llega hasta ella: los sketches de
      // después todavía no tienen vista y cuentan)
      const region = sketches()
        .filter((s) => s.id !== own && (store.sketchView(s.id)?.regions.length ?? 1) > 0)
        .pop();
      if (!region) return say(tr("Primero un sketch con la región a llenar (y la operación que se repite)"));
      void store.addFeature({ type: "pattern", features, pattern: { type: "fill", sketch: region.id, regions: { type: "all" }, spacing: 10, hex: false, margin: 2 } });
      return;
    }
    void store.addFeature({
      type: "pattern",
      features,
      pattern:
        kind === "linear"
          ? { type: "linear", direction: [1, 0, 0], count: 3, spacing: 10 }
          : kind === "circular"
            ? { type: "circular", axis: { type: "z" }, count: 6, angle: 360 }
            : kind === "spiral"
              ? { type: "spiral", axis: { type: "z" }, count: 6, angle: 30, step: 5 }
            : { type: "table", offsets: [[20, 0, 0], [0, 20, 0]] },
    });
  };

  /** Partir las piezas elegidas (o todas) con el plano XY; en el diálogo se cambia por otro plano o por una pieza */
  const addSplitBy = () => {
    void store.addFeature({ type: "split_by", parts: pickedParts(), tool: { type: "plane", plane: { type: "custom", plane: offsetPlane("xy", 0) } } });
  };

  /** Superficies elegidas (o todas) */
  const surfaceParts = (): PartId[] => {
    const surfaces = (store.result()?.parts ?? []).filter((p) => p.surface);
    const picked = pickedParts().filter((id) => surfaces.some((s) => samePart(s.id, id)));
    return picked.length > 0 ? picked : surfaces.map((s) => s.id);
  };

  /** Recortar superficies con un plano: Cortar por plano con las superficies de alcance */
  const trimWithPlane = async () => {
    const parts = surfaceParts();
    if (parts.length === 0) return say(tr("No hay superficies para recortar"));
    const id = await store.addFeature({ type: "split", plane: { type: "custom", plane: offsetPlane("xy", 0) }, flip: false });
    void store.updateFeature(id, (f) => (f.scope = parts));
  };

  /** Recortar superficies con un sólido: booleana restar (en el diálogo, intersecar para quedarse con lo de adentro) */
  const trimWithSolid = () => {
    const parts = surfaceParts();
    if (parts.length === 0) return say(tr("No hay superficies para recortar"));
    const solids = pickedParts().filter((id) => !parts.some((p) => samePart(p, id)));
    void store.addFeature({ type: "boolean", op: "subtract", targets: parts, tools: solids, keep_tools: true });
  };

  /** Piezas de las caras, aristas o vértices elegidos en el visor (en orden) */
  const pickedParts = (): PartId[] => {
    const parts = store.result()?.parts ?? [];
    const out: PartId[] = [];
    for (const p of ui.picks()) {
      const face = p.kind === "face" ? p.face : undefined;
      const edge = p.kind === "edge" ? p.edge : undefined;
      const part = parts.find((x) => (face !== undefined && x.faces[0] <= face && face < x.faces[1]) || (edge !== undefined && x.edges[0] <= edge && edge < x.edges[1]));
      if (part && !out.some((o) => samePart(o, part.id))) out.push(part.id);
    }
    return out;
  };

  /**
   * Referencia nueva a partir de lo elegido: plano desplazado de la cara o el
   * plano elegido; eje de la arista o del cilindro; punto en el vértice o el
   * centro de la arista. Sin nada elegido, valores que se ajustan en el diálogo.
   */
  const addReference = async (kind: "plane" | "axis" | "point") => {
    const picks = ui.picks();
    // Por clics: lo que ya está elegido arma la referencia (el tipo se deduce)
    const refs: RefPick[] = [];
    for (const p of picks) {
      if (p.kind === "face") refs.push({ type: "face", face: await store.faceRef(p.face) });
      else if (p.kind === "edge") refs.push({ type: "edge", edge: await store.edgeRef(p.edge) });
      else if (p.kind === "plane") refs.push({ type: "plane", plane: { type: p.plane } });
      else if (p.kind === "refplane") refs.push({ type: "plane", plane: { type: "reference", feature: p.feature } });
      else if (p.kind === "vertex") {
        const point = await invoke<PointSpec>("cad_vertex_spec", { point: p.at }).catch((): PointSpec => ({ type: "at", point: p.at }));
        refs.push({ type: "point", point });
      }
    }
    if (refs.length) {
      ui.clearPicks();
      if (kind === "plane") return void store.addFeature({ type: "plane", def: { type: "picked", refs } });
      if (kind === "axis") return void store.addFeature({ type: "axis", def: { type: "picked", refs } });
      return void store.addFeature({ type: "point", def: { type: "picked", refs } });
    }
    // Sin nada elegido: el plano, desfasado de la planta; el eje y el punto, eligiendo en el visor
    if (kind === "plane") return void store.addFeature({ type: "plane", def: { type: "picked", refs: [{ type: "plane", plane: { type: "xy" } }], offset: 10 } });
    if (kind === "axis") return void store.addFeature({ type: "axis", def: { type: "picked", refs: [] } });
    void store.addFeature({ type: "point", def: { type: "picked", refs: [] } });
  };

  /**
   * Sistema de coordenadas: el origen en el vértice elegido (o en el centro de
   * la primera arista), Z a lo largo de la primera arista y X de la segunda.
   * Sin nada elegido, en el origen con Z arriba.
   */
  const addFrame = async () => {
    let origin: PointSpec | undefined;
    const edges: EdgeRef[] = [];
    for (const p of ui.picks()) {
      if (p.kind === "vertex" && !origin) origin = await invoke<PointSpec>("cad_vertex_spec", { point: p.at }).catch((): PointSpec => ({ type: "at", point: p.at }));
      else if (p.kind === "edge" && edges.length < 2) edges.push(await store.edgeRef(p.edge));
    }
    ui.clearPicks();
    const [z, x] = edges;
    void store.addFeature({
      type: "frame",
      origin: origin ?? (z ? { type: "center", edge: z } : { type: "at", point: [0, 0, 0] }),
      z: z ? { type: "edge", edge: z } : { type: "z" },
      ...(x ? { x: { type: "edge", edge: x } } : {}),
    });
  };

  /** Booleana: con piezas elegidas, la primera es la que queda y las demás, las que restan */
  const addBoolean = () => {
    const [first, ...rest] = pickedParts();
    ui.clearPicks();
    void store.addFeature({ type: "boolean", op: "subtract", targets: first ? [first] : [], tools: rest, keep_tools: false });
  };

  /** Piezas de otra pestaña de diseño (la primera que haya); la pestaña y las piezas se cambian en el panel */
  const addDerived = () => {
    const { tabs, active } = store.tabs();
    const other = tabs.find((x) => x.kind === "design" && x.id !== active);
    if (!other) return say(tr("No hay otra pestaña de diseño de donde traer piezas"));
    void store.addFeature({ type: "derived", studio: other.id, op: "new" });
  };

  const addMirror = () => {
    const sel = selectedFeature();
    const features = sel && toolFeatures().includes(sel) ? [sel.id] : [];
    void store.addFeature({ type: "mirror", features, plane: { type: "yz" } });
  };

  // ─── Archivos ─────────────────────────────────────────────────────────

  // El diálogo de archivos no bloquea la ventana: un segundo clic abría otro
  let choosingStep = false;
  const importStep = async () => {
    if (choosingStep) return;
    choosingStep = true;
    const path = await open({
      filters: [
        { name: "STEP / IGES", extensions: ["step", "stp", "igs", "iges"] },
        { name: "STEP", extensions: ["step", "stp"] },
        { name: "IGES", extensions: ["igs", "iges"] },
      ],
      multiple: false,
    }).finally(() => (choosingStep = false));
    if (typeof path !== "string") return;
    try {
      const note = await store.importStep(path);
      if (note) say(tBackend(note));
    } catch (e) {
      say(tBackend(String(e)));
    }
  };


  const addPrimitive = (shape: PrimitiveShape) => {
    // Con la pieza escaneada, cilindros, conos y cajas se apoyan donde se hace clic en ella,
    // con la base amoldada (PLAN_ESCANEO N4)
    if (hasScanPiece(store.doc()) && (shape.type === "cylinder" || shape.type === "cone" || shape.type === "box")) {
      const seated: PrimitiveShape = shape.type === "box" ? { ...shape, centered: true, centered_z: false } : shape;
      return ui.setPick({
        kind: "scan_point",
        prompt: tr("Clic en la pieza donde va"),
        done: (at, triangle) => {
          ui.setPick({ kind: "none" });
          void placeOnSkinAt(at, triangle, seated);
        },
      });
    }
    void store.addFeature(primitive(shape));
  };

  /**
   * Tornillo, tuerca o arandela como pieza nueva. Con el borde de un agujero
   * elegido se apoya ahí (medida y largo según el agujero); con una cara plana,
   * sobre ella; si no, en el origen.
   */
  const addStandard = async (kind: "bolt" | "nut" | "washer") => {
    const edge = ui.picks().find((p) => p.kind === "edge");
    const face = ui.picks().find((p) => p.kind === "face");
    let place: { origin: P3; z: P3; x: P3 } = { origin: [0, 0, 0], z: [0, 0, 1], x: [1, 0, 0] };
    let size = "M6";
    let depth: number | undefined;
    try {
      if (edge?.kind === "edge") {
        const seat = await store.edgeSeat(edge.edge);
        place = { origin: seat.origin, z: seat.z, x: seat.x };
        size = seat.size;
        depth = seat.depth ?? undefined;
      } else if (face?.kind === "face") {
        const f = await invoke<{ surface: string; point: P3; normal: P3 }>("cad_face_info", { face: face.face });
        if (f.surface !== "plane") return say(tr("Elige el borde de un agujero o una cara plana"));
        const n = f.normal;
        const a: P3 = Math.abs(n[0]) < 0.9 ? [1, 0, 0] : [0, 1, 0];
        // X: perpendicular a la normal
        const c: P3 = [a[1] * n[2] - a[2] * n[1], a[2] * n[0] - a[0] * n[2], a[0] * n[1] - a[1] * n[0]];
        const l = Math.hypot(...c);
        place = { origin: f.point, z: n, x: [c[0] / l, c[1] / l, c[2] / l] };
      }
    } catch (e) {
      return say(String(e));
    }
    ui.clearPicks();
    const shape: PrimitiveShape =
      kind === "bolt"
        ? { type: "bolt", size, length: depth ? boltLengthFor(size, depth, true) : 20, head: "socket" }
        : kind === "nut"
          ? { type: "nut", size }
          : { type: "washer", size };
    void store.addFeature({ type: "primitive", shape, ...place, op: "new" });
  };

  /** Engrane nuevo: apoyado sobre la cara plana elegida, o en el origen */
  const addGear = async () => {
    const face = ui.picks().find((p) => p.kind === "face");
    let place: { origin: P3; z: P3; x: P3 } = { origin: [0, 0, 0], z: [0, 0, 1], x: [1, 0, 0] };
    if (face?.kind === "face") {
      try {
        const f = await invoke<{ surface: string; point: P3; normal: P3 }>("cad_face_info", { face: face.face });
        if (f.surface === "plane") {
          const n = f.normal;
          const a: P3 = Math.abs(n[0]) < 0.9 ? [1, 0, 0] : [0, 1, 0];
          const c: P3 = [a[1] * n[2] - a[2] * n[1], a[2] * n[0] - a[0] * n[2], a[0] * n[1] - a[1] * n[0]];
          const l = Math.hypot(...c);
          place = { origin: f.point, z: n, x: [c[0] / l, c[1] / l, c[2] / l] };
        }
      } catch (e) {
        return say(String(e));
      }
      ui.clearPicks();
    }
    void store.addFeature({ type: "primitive", shape: { type: "gear", ...defaultGear() }, ...place, op: face ? "join" : "new" });
  };

  /**
   * Pieza de la biblioteca (motor, perfil, placa, imán…) como pieza aparte de
   * referencia: apoyada en la cara plana elegida (Z hacia afuera), o en el origen
   */
  const addLibrary = async (part: LibraryPart) => {
    const face = ui.picks().find((p) => p.kind === "face");
    let place: { origin: P3; z: P3; x: P3 } = { origin: [0, 0, 0], z: [0, 0, 1], x: [1, 0, 0] };
    if (face?.kind === "face") {
      const f = await invoke<{ surface: string; point: P3; normal: P3 }>("cad_face_info", { face: face.face });
      if (f.surface !== "plane") return say(tr("Elige una cara plana para apoyarla (o nada, para ponerla en el origen)"));
      const n = f.normal;
      const a: P3 = Math.abs(n[0]) < 0.9 ? [1, 0, 0] : [0, 1, 0];
      const c: P3 = [a[1] * n[2] - a[2] * n[1], a[2] * n[0] - a[0] * n[2], a[0] * n[1] - a[1] * n[0]];
      const l = Math.hypot(...c);
      place = { origin: f.point, z: n, x: [c[0] / l, c[1] / l, c[2] / l] };
      ui.clearPicks();
    }
    const items = await libraryCatalog();
    const color = items.find((i) => i.id === part.item)?.color;
    await store.addFeature({ type: "primitive", shape: { type: "library", ...part }, ...place, op: "new" }, libraryName(items, part), (d, id) => {
      if (color) d.parts = [...(d.parts ?? []), { part: { feature: id, index: 0 }, color }];
    });
  };

  return {
    notice,
    say,
    addGear,
    addLibrary,
    startSketch,
    pasteSketch,
    addExtrude,
    addRevolve,
    addSweep,
    addLoft,
    addHole,
    addTube,
    startRotateFace,
    addWrap,
    startSplitFaces,
    startVertexChamfer,
    startFullRound,
    startFaceBlend,
    addSurfaceSweep,
    addSurfaceLoft,
    addPrimitive,
    addSheetMetal,
    startFlange,
    addSurfaceExtrude,
    addSurfaceRevolve,
    startFill,
    addSew,
    addStandard,
    startEdges,
    startFaces,
    addPattern,
    addMirror,
    addCurvePattern,
    addChainPattern,
    addFlatSolid,
    addRefold,
    addSurfacePattern,
    addBoolean,
    pickedParts,
    addReference,
    addFrame,
    startThicken,
    startMoveFace,
    startRib,
    startThread,
    startReplaceFace,
    startFaceToScan,
    addSkinThickness,
    importStep,
    addRelief,
    placeOnSkin,
    placeOnSkinAt,
    addDerived,
    addSplitBy,
    trimWithPlane,
    trimWithSolid,
    addSplit: () => void store.addFeature({ type: "split", plane: { type: "custom", plane: offsetPlane("xy", 0) }, flip: false }),
    addSplitParts: () => void store.addFeature({ type: "split_parts", parts: pickedParts() }),
    addDeleteParts: () => void store.addFeature({ type: "delete_parts", parts: pickedParts() }),
    addHelix: () => void store.addFeature({ type: "helix", axis: { type: "z" }, radius: 10, pitch: 5, turns: 3, left: false }),
    /** Curvas de referencia con lo elegido: aristas (compuesta), caras (proyectada o de cruce) o vértices (por puntos) */
    addCurve: async (kind: "composite" | "projected" | "intersection" | "points") => {
      const picks = ui.picks();
      const edges = await Promise.all(picks.flatMap((p) => (p.kind === "edge" ? [store.edgeRef(p.edge)] : [])));
      const faces = await Promise.all(picks.flatMap((p) => (p.kind === "face" ? [store.faceRef(p.face)] : [])));
      const points = await Promise.all(
        picks.flatMap((p) =>
          p.kind === "vertex" ? [invoke<PointSpec>("cad_vertex_spec", { point: p.at }).catch((): PointSpec => ({ type: "at", point: p.at }))] : [],
        ),
      );
      ui.clearPicks();
      if (kind === "composite") return void store.addFeature({ type: "curve", def: { type: "composite", edges, curves: [] } });
      if (kind === "intersection") return void store.addFeature({ type: "curve", def: { type: "intersection", a: faces.slice(0, 1), b: faces.slice(1) } });
      if (kind === "projected") {
        const s = targetSketch();
        if (!s) return say(tr("Primero un sketch con las curvas a proyectar"));
        return void store.addFeature({ type: "curve", def: { type: "projected", sketch: s.id, entities: [], faces } });
      }
      const pts: PointSpec[] = points.length >= 2 ? points : [{ type: "at", point: [0, 0, 0] }, { type: "at", point: [20, 0, 0] }, { type: "at", point: [20, 20, 10] }];
      void store.addFeature({ type: "curve", def: { type: "points", points: pts, closed: false } });
    },
    /** Espiral plana de Arquímedes (resortes de reloj, bobinas) */
    addSpiral: () => void store.addFeature({ type: "helix", axis: { type: "z" }, radius: 2, pitch: 5, turns: 4, left: false, radius2: 20, flat: true }),
    /** Las regiones del sketch elegido (o del último) como superficie plana */
    addSurfacePlanar: () => {
      const s = targetSketch();
      if (!s) return say(tr("Primero hace falta un sketch con una región cerrada"));
      ui.clearPicks();
      void store.addFeature({ type: "surface_planar", sketch: s.id, regions: { type: "all" } });
    },
    /** Copia desfasada de las superficies elegidas (o de todas; con una pieza sólida elegida, su piel) */
    addSurfaceOffset: () => {
      const picked = pickedParts();
      const parts = picked.length > 0 ? picked : surfaceParts();
      if (parts.length === 0) return say(tr("Elegir una superficie (o una pieza) para desfasar"));
      ui.clearPicks();
      void store.addFeature({ type: "surface_offset", parts, distance: 5 });
    },
    addSketch3d: () => void store.addFeature({ type: "sketch3d", sketch: { points: [], entities: [], constraints: [], next_id: 1 } }),
    startSurfaceSketch,
    addScale: () => void store.addFeature({ type: "scale", factor: [2, 2, 2], center: { type: "at", point: [0, 0, 0] } }),
    /** Mover, girar o copiar piezas enteras (las elegidas, o todas) */
    addTransform: (motion: "translate" | "rotate", copy = false) =>
      void store.addFeature({
        type: "transform",
        parts: pickedParts(),
        motion: motion === "rotate" ? { type: "rotate", axis: { type: "z" }, angle: 90 } : { type: "translate", vector: [20, 0, 0] },
        copy,
      }),
    sketches,
    toolFeatures,
    selectedFeature,
  };
}

export type DesignActions = ReturnType<typeof createDesignActions>;
