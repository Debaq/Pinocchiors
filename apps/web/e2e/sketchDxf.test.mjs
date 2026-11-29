// Pruebas de la importación completa de DXF (lib/sketchFiles.ts): capas, tipos
// de línea, bloques, textos, rayados, cotas, binario, codificación y 3D.
//   node --test apps/web/e2e/sketchDxf.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";
import { addDxf, addDxfDims, addDxfTexts, addShapes, parseDxf } from "../src/lib/sketchFiles.ts";

const sketch = () => ({ origin: 0, points: [{ id: 0, x: 0, y: 0 }], entities: [], constraints: [] });
const near = (a, b, what = "") => assert.ok(Math.abs(a - b) < 1e-6, `${what} ${a} ≠ ${b}`);
const nearP = (p, q, what = "") => {
  near(p[0], q[0], `${what} x`);
  near(p[1], q[1], `${what} y`);
};

/** DXF de texto con tablas de capas, bloques y entidades */
function doc({ layers = [], blocks = [], entities = [], units = 4, header = [] }) {
  const out = ["0", "SECTION", "2", "HEADER", "9", "$INSUNITS", "70", String(units), ...header, "0", "ENDSEC"];
  out.push("0", "SECTION", "2", "TABLES", "0", "TABLE", "2", "LAYER");
  for (const l of layers) out.push("0", "LAYER", "2", l.name, "70", String(l.flags ?? 0), "62", String(l.color ?? 7), "6", l.ltype ?? "CONTINUOUS");
  out.push("0", "ENDTAB", "0", "ENDSEC", "0", "SECTION", "2", "BLOCKS");
  for (const b of blocks) out.push("0", "BLOCK", "2", b.name, "70", "0", "10", String(b.base?.[0] ?? 0), "20", String(b.base?.[1] ?? 0), ...b.body, "0", "ENDBLK");
  out.push("0", "ENDSEC", "0", "SECTION", "2", "ENTITIES", ...entities, "0", "ENDSEC", "0", "EOF");
  return out.join("\n");
}

test("capas: nombre, ocultas y bloqueadas; tipo de línea de eje → construcción", () => {
  const r = parseDxf(
    doc({
      layers: [{ name: "PIEZA" }, { name: "EJES", ltype: "CENTER" }, { name: "APAGADA", color: -3 }, { name: "FIJA", flags: 4 }],
      entities: [
        "0", "LINE", "8", "PIEZA", "10", "0", "20", "0", "11", "10", "21", "0",
        "0", "LINE", "8", "EJES", "10", "0", "20", "-5", "11", "0", "21", "5",
        "0", "CIRCLE", "8", "APAGADA", "10", "0", "20", "0", "40", "2",
        "0", "LINE", "8", "FIJA", "6", "DASHDOT", "10", "0", "20", "1", "11", "1", "21", "1",
        "0", "LINE", "8", "0", "10", "5", "20", "5", "11", "6", "21", "6",
      ],
    }),
  );
  assert.equal(typeof r, "object");
  assert.deepEqual(r.layers, [{ name: "PIEZA" }, { name: "EJES" }, { name: "APAGADA", hidden: true }, { name: "FIJA", locked: true }]);
  assert.equal(r.shapes[1].construction, true);
  assert.equal(r.shapes[3].construction, true, "tipo de línea propio de la entidad");
  assert.equal(r.shapes[0].construction, undefined);
  assert.equal(r.shapes[4].layer, undefined, "la capa 0 queda sin capa");
  const s = sketch();
  s.layers = [{ id: 1, name: "PIEZA" }];
  const { made } = addDxf(s, r);
  assert.equal(made.length, 5);
  assert.equal(s.layers.length, 4, "la capa que ya existía se reusa");
  const byName = Object.fromEntries(s.layers.map((l) => [l.name, l]));
  assert.equal(byName.APAGADA.hidden, true);
  assert.equal(byName.FIJA.locked, true);
  assert.equal(s.entities[0].layer, 1);
  assert.equal(s.entities[1].construction, true);
  assert.equal(s.entities[4].layer, undefined);
});

test("espacio papel: se usa solo si el modelo está vacío", () => {
  const both = parseDxf(doc({ entities: ["0", "LINE", "67", "1", "10", "0", "20", "0", "11", "1", "21", "0", "0", "CIRCLE", "10", "0", "20", "0", "40", "1"] }));
  assert.deepEqual(both.shapes.map((x) => x.kind), ["circle"]);
  const paper = parseDxf(doc({ entities: ["0", "LINE", "67", "1", "10", "0", "20", "0", "11", "1", "21", "0"] }));
  assert.deepEqual(paper.shapes.map((x) => x.kind), ["line"]);
});

test("bloques: copias sin deformar quedan como bloque; deformadas, desarmadas; la capa 0 toma la de la copia", () => {
  const text = doc({
    layers: [{ name: "TORNILLOS" }],
    blocks: [{ name: "TORN", base: [1, 0], body: ["0", "CIRCLE", "8", "0", "10", "1", "20", "0", "40", "1", "0", "LINE", "8", "0", "10", "0", "20", "0", "11", "2", "21", "0", "0", "TEXT", "8", "0", "10", "1", "20", "2", "40", "0.5", "1", "M3"] }],
    entities: [
      "0", "INSERT", "8", "TORNILLOS", "2", "TORN", "10", "10", "20", "0", "41", "2", "42", "2", "50", "90",
      "0", "INSERT", "8", "TORNILLOS", "2", "TORN", "10", "20", "20", "0", "41", "2", "42", "1",
    ],
  });
  // Sin keepBlocks: todo desarmado, como antes
  const flat = parseDxf(text);
  assert.equal(flat.blocks.length, 0);
  assert.equal(flat.shapes.filter((x) => x.kind === "circle").length, 1);
  assert.equal(flat.shapes.filter((x) => x.kind === "ellipse").length, 1, "escala dispareja: el círculo es elipse");
  assert.equal(flat.texts.length, 2);
  const r = parseDxf(text, { keepBlocks: true });
  assert.equal(r.blocks.length, 1);
  assert.equal(r.inserts.length, 1);
  const ins = r.inserts[0];
  nearP(ins.at, [10, 0], "inserción (la base va a la inserción)");
  near(ins.scale, 2, "escala");
  nearP([ins.frame[0], ins.frame[2]], [0, 1], "girado 90°");
  assert.equal(ins.layer, "TORNILLOS");
  // El bloque: base en el origen
  const circle = r.blocks[0].shapes.find((x) => x.kind === "circle");
  nearP(circle.c, [0, 0], "centro respecto de la base");
  // El texto del bloque va aparte con cada copia (la deformada también)
  assert.equal(r.texts.length, 2);
  nearP(r.texts[0].at, [10 - 4, 0], "texto girado con la copia");
  near(r.texts[0].degrees, 90);
  near(r.texts[0].height, 1);
  const s = sketch();
  const { made } = addDxf(s, r);
  assert.equal(s.blocks.length, 1);
  assert.equal(s.texts.length, 1);
  assert.equal(s.texts[0].block, s.blocks[0].id);
  const copy = s.entities.filter((e) => s.texts[0].entities.includes(e.id));
  assert.equal(copy.length, 2);
  const c = copy.find((e) => e.geometry.type === "circle");
  near(c.geometry.radius, 2, "radio escalado en la copia");
  const center = s.points.find((p) => p.id === c.geometry.center);
  nearP([center.x, center.y], [10, 0]);
  assert.ok(copy.every((e) => e.layer === s.layers.find((l) => l.name === "TORNILLOS").id));
  assert.ok(made.length >= 4);
});

test("textos: TEXT alineado y girado, MTEXT con renglones y códigos, atributos", () => {
  const r = parseDxf(
    doc({
      entities: [
        "0", "TEXT", "8", "0", "10", "0", "20", "0", "11", "5", "21", "0", "40", "2", "72", "1", "73", "2", "50", "0", "1", "%%c10",
        "0", "MTEXT", "10", "0", "20", "10", "40", "1", "71", "1", "1", "{\\fArial|b0;Hola}\\PMundo\\~\\U+00F1",
        "0", "INSERT", "2", "NADA", "66", "1", "10", "0", "20", "0",
        "0", "ATTRIB", "10", "3", "20", "3", "40", "1", "1", "A-1", "70", "0",
        "0", "ATTRIB", "10", "3", "20", "4", "40", "1", "1", "oculto", "70", "1",
        "0", "SEQEND",
      ],
    }),
  );
  assert.equal(r.texts.length, 4);
  const [t, m1, m2, a] = r.texts;
  assert.equal(t.text, "Ø10");
  assert.equal(t.align, "center");
  nearP(t.at, [5, -1], "al medio: la base baja media altura");
  assert.equal(m1.text, "Hola");
  assert.equal(m2.text, "Mundo ñ");
  nearP(m1.at, [0, 9], "arriba a la izquierda: la base una altura abajo");
  near(m1.at[1] - m2.at[1], 5 / 3, "renglones");
  assert.equal(a.text, "A-1");
  assert.deepEqual(r.skipped, { INSERT: 1 });
  // Al sketch con una fuente de prueba (un cuadrado por letra)
  const font = {
    getAdvanceWidth: (s, size) => s.length * size,
    getPath: (s, x, y, size) => ({
      commands: [...s].flatMap((_, i) => [
        { type: "M", x: x + i * size, y },
        { type: "L", x: x + i * size + size * 0.8, y },
        { type: "L", x: x + i * size + size * 0.8, y: y - size },
        { type: "Z" },
      ]),
    }),
  };
  const s = sketch();
  const made = addDxfTexts(s, r.texts, font, "Prueba", new Map());
  assert.ok(made.length > 0);
  assert.equal(s.texts.length, 4);
  assert.equal(s.texts[0].style.align, "center");
  assert.equal(s.texts[0].font, "Prueba");
});

test("texto girado: el marco del sketch lleva el giro", () => {
  const r = parseDxf(doc({ entities: ["0", "TEXT", "10", "0", "20", "0", "40", "1", "50", "90", "1", "X"] }));
  const font = { getAdvanceWidth: () => 1, getPath: () => ({ commands: [{ type: "M", x: 0, y: 0 }, { type: "L", x: 1, y: 0 }, { type: "L", x: 1, y: -1 }, { type: "Z" }] }) };
  const s = sketch();
  addDxfTexts(s, r.texts, font, "Prueba", new Map());
  const f = s.texts[0].style.frame;
  nearP([f[0], f[2]], [0, 1]);
  // La letra va hacia arriba (el tramo de 1 de largo en x pasa a y)
  const ys = s.points.filter((p) => s.texts[0].points.includes(p.id)).map((p) => p.y);
  near(Math.max(...ys), 1);
});

test("rayados: el borde que repite lo dibujado no se duplica; uno suelto se agrega; el asociativo no", () => {
  const square = ["10", "0", "20", "0", "10", "10", "20", "0", "10", "10", "20", "10", "10", "0", "20", "10"];
  const r = parseDxf(
    doc({
      entities: [
        "0", "LWPOLYLINE", "90", "4", "70", "1", ...square,
        // Mismo cuadrado como borde de polilínea
        "0", "HATCH", "10", "0", "20", "0", "30", "0", "2", "SOLID", "70", "1", "71", "0", "91", "1", "92", "3", "72", "0", "73", "1", "93", "4", ...square, "97", "0",
        // Círculo de borde sin dibujar (arco de 360°) y una línea
        "0", "HATCH", "10", "0", "20", "0", "30", "0", "2", "SOLID", "70", "1", "71", "0", "91", "1", "92", "1", "93", "1", "72", "2", "10", "50", "20", "50", "40", "3", "50", "0", "51", "360", "73", "1", "97", "0",
        // Asociativo con su fuente: nada
        "0", "HATCH", "10", "0", "20", "0", "30", "0", "2", "SOLID", "70", "1", "71", "1", "91", "1", "92", "1", "93", "1", "72", "1", "10", "0", "20", "0", "11", "99", "21", "99", "97", "1", "330", "1F",
      ],
    }),
  );
  assert.deepEqual(r.shapes.map((x) => x.kind), ["line", "line", "line", "line", "circle"]);
  near(r.shapes[4].r, 3);
  assert.deepEqual(r.skipped, {});
});

test("rayado con arco horario y elipse", () => {
  const r = parseDxf(
    doc({
      entities: [
        "0", "HATCH", "10", "0", "20", "0", "30", "0", "2", "ANSI31", "70", "0", "71", "0", "91", "1", "92", "1", "93", "2",
        "72", "2", "10", "0", "20", "0", "40", "1", "50", "0", "51", "90", "73", "0",
        "72", "3", "10", "5", "20", "5", "11", "2", "21", "0", "40", "0.5", "50", "0", "51", "360", "73", "1",
        "97", "0",
      ],
    }),
  );
  const [arc, ell] = r.shapes;
  assert.equal(arc.kind, "arc");
  // Horario de 0° a 90° medidos al revés: de −90° a 0° antihorario
  nearP(arc.a, [0, -1]);
  nearP(arc.b, [1, 0]);
  assert.equal(ell.kind, "ellipse");
  assert.equal(ell.start, undefined);
  nearP(ell.minor, [5, 6]);
});

test("cotas: horizontal, vertical, alineada, radio y diámetro sobre lo importado", () => {
  const r = parseDxf(
    doc({
      entities: [
        "0", "LWPOLYLINE", "90", "4", "70", "1", "10", "0", "20", "0", "10", "10", "20", "0", "10", "10", "20", "5", "10", "0", "20", "5",
        "0", "CIRCLE", "10", "20", "20", "0", "40", "2",
        "0", "CIRCLE", "10", "30", "20", "0", "40", "1",
        "0", "DIMENSION", "70", "32", "10", "0", "20", "-3", "13", "10", "23", "0", "14", "0", "24", "0", "50", "0", "42", "10",
        "0", "DIMENSION", "70", "32", "10", "-3", "20", "0", "13", "0", "23", "0", "14", "0", "24", "5", "50", "90",
        "0", "DIMENSION", "70", "33", "10", "0", "20", "0", "13", "0", "23", "0", "14", "10", "24", "5",
        "0", "DIMENSION", "70", "36", "10", "20", "20", "0", "15", "22", "25", "0",
        "0", "DIMENSION", "70", "35", "10", "29", "20", "0", "15", "31", "25", "0",
        "0", "DIMENSION", "70", "34", "10", "0", "20", "0", "13", "0", "23", "0", "14", "1", "24", "1", "15", "0", "25", "1", "16", "1", "26", "1",
        // Cota que no cae sobre nada: se ignora
        "0", "DIMENSION", "70", "33", "10", "0", "20", "0", "13", "100", "23", "100", "14", "200", "24", "100",
      ],
    }),
  );
  assert.equal(r.dims.length, 6);
  assert.deepEqual(r.skipped, { DIMENSION: 1 }, "la angular no se pasa");
  const s = sketch();
  const { made } = addDxf(s, r);
  const dims = addDxfDims(s, r.dims, made);
  assert.deepEqual(dims.map((d) => d.type), ["horizontal_distance", "vertical_distance", "distance", "radius", "diameter"]);
  near(dims[0].value, 10);
  near(dims[1].value, 5);
  near(dims[2].value, Math.hypot(10, 5));
  near(dims[3].value, 2);
  near(dims[4].value, 2);
  // Con signo: de izquierda a derecha
  const [a, b] = [s.points.find((p) => p.id === dims[0].a), s.points.find((p) => p.id === dims[0].b)];
  assert.ok(b.x > a.x);
  assert.equal(s.constraints.length, 5);
});

test("DXF binario (R13 en adelante, códigos de 2 bytes)", () => {
  const parts = [];
  const enc = new TextEncoder();
  const code = (c) => {
    const b = new Uint8Array(2);
    new DataView(b.buffer).setUint16(0, c, true);
    parts.push(b);
  };
  const str = (c, v) => {
    code(c);
    parts.push(enc.encode(v), new Uint8Array([0]));
  };
  const dbl = (c, v) => {
    code(c);
    const b = new Uint8Array(8);
    new DataView(b.buffer).setFloat64(0, v, true);
    parts.push(b);
  };
  const i16 = (c, v) => {
    code(c);
    const b = new Uint8Array(2);
    new DataView(b.buffer).setInt16(0, v, true);
    parts.push(b);
  };
  parts.push(enc.encode("AutoCAD Binary DXF\r\n\x1a\0"));
  str(0, "SECTION");
  str(2, "HEADER");
  str(9, "$INSUNITS");
  i16(70, 5);
  str(0, "ENDSEC");
  str(0, "SECTION");
  str(2, "ENTITIES");
  str(0, "LINE");
  str(8, "Capa ñ");
  dbl(10, 0);
  dbl(20, 0);
  dbl(11, 3);
  dbl(21, 4);
  str(0, "ENDSEC");
  str(0, "EOF");
  const bytes = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let o = 0;
  for (const p of parts) {
    bytes.set(p, o);
    o += p.length;
  }
  const r = parseDxf(bytes);
  assert.equal(typeof r, "object", String(r));
  assert.equal(r.shapes.length, 1);
  nearP(r.shapes[0].b, [30, 40], "en cm");
  assert.equal(r.shapes[0].layer, "Capa ñ");
  // Cortado: mensaje
  assert.equal(typeof parseDxf(bytes.subarray(0, bytes.length - 20)), "string");
});

test("codificación: DXF viejo en Windows-1252 con acentos", () => {
  const text = doc({ header: ["9", "$DWGCODEPAGE", "3", "ANSI_1252"], entities: ["0", "LINE", "8", "Ñandú", "10", "0", "20", "0", "11", "1", "21", "0"] });
  const bytes = new Uint8Array([...text].map((ch) => ({ Ñ: 0xd1, ú: 0xfa })[ch] ?? ch.charCodeAt(0)));
  const r = parseDxf(bytes);
  assert.equal(r.shapes[0].layer, "Ñandú");
  // UTF-8 con BOM
  const utf = parseDxf(new Uint8Array([0xef, 0xbb, 0xbf, ...new TextEncoder().encode(text)]));
  assert.equal(utf.shapes[0].layer, "Ñandú");
});

test("DWG: mensaje claro", () => {
  assert.match(parseDxf(new TextEncoder().encode("AC1032\0\0\0\0")), /DWG/);
});

test("3D: círculo en un plano inclinado se ve como elipse; 3DFACE, SOLID, XLINE y malla de caras", () => {
  const r = parseDxf(
    doc({
      entities: [
        // Normal (1, 0, 1)/√2: visto desde arriba, el círculo se achica en un eje
        "0", "CIRCLE", "10", "0", "20", "0", "30", "0", "40", "2", "210", "1", "220", "0", "230", "1",
        "0", "3DFACE", "10", "0", "20", "0", "30", "0", "11", "1", "21", "0", "31", "5", "12", "1", "22", "1", "32", "0", "13", "1", "23", "1", "33", "0", "70", "2",
        "0", "SOLID", "10", "0", "20", "0", "11", "1", "21", "0", "12", "0", "22", "1", "13", "1", "23", "1",
        "0", "XLINE", "10", "1", "20", "1", "11", "1", "21", "0",
        "0", "POLYLINE", "70", "64", "71", "4", "72", "1",
        "0", "VERTEX", "10", "0", "20", "0", "70", "192",
        "0", "VERTEX", "10", "5", "20", "0", "70", "192",
        "0", "VERTEX", "10", "5", "20", "5", "70", "192",
        "0", "VERTEX", "10", "0", "20", "5", "70", "192",
        "0", "VERTEX", "70", "128", "71", "1", "72", "2", "73", "3",
        "0", "VERTEX", "70", "128", "71", "1", "72", "3", "73", "-4",
        "0", "SEQEND",
      ],
    }),
  );
  const kinds = r.shapes.map((x) => x.kind);
  assert.equal(kinds[0], "ellipse");
  const e = r.shapes[0];
  const ax = [Math.hypot(e.major[0] - e.c[0], e.major[1] - e.c[1]), Math.hypot(e.minor[0] - e.c[0], e.minor[1] - e.c[1])].sort();
  near(ax[0], 2 / Math.SQRT2, "semieje achicado");
  near(ax[1], 2, "semieje entero");
  // 3DFACE: 4 bordes menos el oculto (bit 2 = segundo) y el de largo cero
  const face = r.shapes.slice(1, 3);
  assert.deepEqual(face.map((x) => x.kind), ["line", "line"]);
  // SOLID: contorno 1-2-4-3 (cuadrado, no moño)
  const solid = r.shapes.slice(3, 7);
  assert.equal(solid.length, 4);
  nearP(solid[1].b, [1, 1]);
  const xl = r.shapes[7];
  assert.equal(xl.infinite, true);
  assert.equal(xl.construction, true);
  // Malla: 5 bordes únicos visibles (el 3-4 está oculto con −4… el borde que sale de −4 también)
  const mesh = r.shapes.slice(8);
  assert.ok(mesh.length >= 4 && mesh.every((x) => x.kind === "line"));
  const s = sketch();
  addShapes(s, [xl]);
  assert.equal(s.entities[0].infinite, true);
});

test("ida y vuelta: bloques (girado y espejado), capas y construcción", async () => {
  const { createBlock, insertBlock } = await import("../src/lib/sketchBlocks.ts");
  const { addEntity, addPoint } = await import("../src/lib/cad.ts");
  const { sketchToDxf } = await import("../src/lib/sketchFiles.ts");
  const s = sketch();
  s.layers = [{ id: 1, name: "Agujeros" }];
  // Bloque: un círculo de radio 1 y una línea (marca) hacia +x, con origen en el centro
  const c = addPoint(s, [0, 0]);
  const circle = addEntity(s, { type: "circle", center: c, radius: 1 });
  const p2 = addPoint(s, [2, 0]);
  const line = addEntity(s, { type: "line", start: c, end: p2 });
  for (const e of s.entities) e.layer = 1;
  const first = createBlock(s, [circle, line, c], "Agujero ñ");
  assert.equal(typeof first, "object");
  const blockId = s.blocks[0].id;
  insertBlock(s, blockId, [10, 0], 90, 2);
  insertBlock(s, blockId, [20, 0], 0, 1, { anchor: addPoint(s, [20, 0]), id: 9999, frame: [-1, 0, 0, 1] });
  // Construcción suelta
  const a = addPoint(s, [0, -5]);
  const b = addPoint(s, [0, 5]);
  const axis = addEntity(s, { type: "line", start: a, end: b });
  s.entities.find((e) => e.id === axis).construction = true;
  const text = sketchToDxf(s);
  assert.match(text, /\nBLOCK\n/);
  assert.equal((text.match(/\nINSERT\n/g) ?? []).length, 3);
  const r = parseDxf(text, { keepBlocks: true });
  assert.equal(typeof r, "object");
  assert.deepEqual(r.skipped, {});
  assert.equal(r.blocks.length, 1);
  assert.equal(r.inserts.length, 3);
  const t = sketch();
  addDxf(t, r);
  assert.equal(t.blocks.length, 1);
  assert.equal(t.texts.length, 3);
  assert.deepEqual(t.layers.map((l) => l.name), ["AGUJEROS"]);
  // La línea de cada copia: dónde termina la marca (de largo 2 × escala)
  const tip = (copy) => {
    const ln = t.entities.find((e) => copy.entities.includes(e.id) && e.geometry.type === "line");
    const anchor = t.points.find((p) => p.id === copy.anchor);
    const ends = [ln.geometry.start, ln.geometry.end].map((id) => t.points.find((p) => p.id === id));
    const far = ends.reduce((m, p) => (Math.hypot(p.x - anchor.x, p.y - anchor.y) > Math.hypot(m.x - anchor.x, m.y - anchor.y) ? p : m));
    return [far.x, far.y];
  };
  const byX = [...t.texts].sort((u, v) => t.points.find((p) => p.id === u.anchor).x - t.points.find((p) => p.id === v.anchor).x);
  nearP(tip(byX[0]), [2, 0], "original");
  nearP(tip(byX[1]), [10, 4], "girada 90° y al doble");
  nearP(tip(byX[2]), [18, 0], "espejada");
  const cons = t.entities.filter((e) => e.construction);
  assert.equal(cons.length, 1, "la construcción vuelve como construcción");
});
