# Plan: IGES en Diseñar (abrir y guardar)

**Estado (2026-11-29): I0–I6 en código, sin commitear.** Pruebas: 5 en
`libs/cad/occt/tests/occt.rs` (ida y vuelta sólido y caras, superficie abierta,
dibujo 2D, pulgadas, caras con rendijas), 1 en `libs/cad/model/tests/model.rs`
(importar IGES de caras al documento) y 2 en la app (exportar/importar/dibujo,
reconocer IGES en Android). Falta: medir cuánto crece la app (en el CI, la
primera release rehace la caché de OCCT) y probar con IGES reales en la app. El
conector MCP no tiene herramienta de importar: IGES quedó solo en `cad_export`.

Cómo quedó:
- Leer: `cad_read_iges` (C++) desde un archivo temporal (OCCT no lee IGES de
  memoria; en Android, en la caché de la app con `occt::set_temp_dir`). Cose
  con la resolución del archivo, limitada entre diagonal×1e-6 y ×1e-3, y si
  queda abierto reintenta ×10 hasta el tope. Un sólido que no queda válido
  sigue como superficie. El traductor IGES va con un candado (usa estado global
  de OCCT y se caía con hilos en paralelo).
- Con sólidos, la pieza tiene solo los sólidos (aviso con las superficies que
  quedaron fuera); sin sólidos, la superficie (aviso con los bordes abiertos);
  sin caras, error que manda al sketch.
- Guardar: `cad_write_iges` con XCAF (nombre y color por pieza), en mm. En la
  exportación del diseño: «IGES» (sólidos) e «IGES (caras)».
- Sketch: «Importar DXF, DWG o IGES…» → `cad_iges_drawing` → curvas vistas
  desde arriba (rectas, círculos, arcos, elipses, B-splines), sin las aristas
  verticales ni las repetidas.

2026-11-29. Diseñar abre STEP y BREP y guarda STEP, pero IGES no se puede ni
abrir ni guardar. IGES es viejo, pero sigue en todas partes: máquinas CNC,
proveedores, catálogos de piezas y programas antiguos que solo exportan eso.

## Cómo está hoy

- OCCT se compila mínimo (`scripts/build-occt.sh`): sin el módulo DataExchange,
  solo con `TKDESTEP` agregado a mano. IGES está en OCCT (`TKDEIGES` en 7.8+ y
  8.0) y no se compila.
- STEP entra por `cad_read_step` (cpp) → `Shape::from_step` →
  `FeatureKind::Import { format: ImportFormat::Step, data, op }`. Los bytes del
  archivo quedan dentro del proyecto y la pieza se rehace desde ahí.
- La interfaz tiene «Importar STEP» (`designActions.ts`, `importStep`) y la
  exportación del diseño (`cad_export`, `DESIGN_FORMATS` en `App.tsx`).

## En qué se diferencia IGES de STEP

- Muchos IGES **no traen sólidos**: traen caras sueltas (superficies recortadas,
  tipos 144/143) que tocan pero no están unidas, a veces con rendijas. Hay que
  coserlas y, si cierran, armar el sólido. Si no cierran, la pieza queda como
  superficie (el modelo ya tiene piezas de superficie) y se avisa cuántos bordes
  quedaron abiertos.
- Las unidades vienen en el encabezado del archivo. OCCT las pasa a mm, pero hay
  que verificar que un IGES en pulgadas llegue con el tamaño real.
- Hay IGES que son **solo dibujo 2D** (líneas y arcos, como un DXF).
- Al guardar: el modo BRep (tipos 186/514) lo leen los CAD modernos, y el modo
  de caras (144) lo leen los programas viejos y las CNC. Conviene ofrecer los
  dos y dejar BRep por defecto.

## Fases

- **I0 Compilar.** Agregar `TKDEIGES` a `TOOLKITS` en `scripts/build-occt.sh`
  y a la lista de `libs/cad/occt/build.rs`, con el mismo plan B que STEP para
  OCCT viejos (`TKIGES`/`TKXDEIGES`). Como cambia el script, la caché de OCCT
  del CI se rehace una vez (~30 min en Android). Medir cuánto crece la app.
- **I1 Leer.** `cad_read_iges` en C++: `IGESControl_Reader`, leer desde memoria
  si la versión lo permite (si no, archivo temporal), `TransferRoots`,
  `OneShape`. Después, coser con `BRepBuilderAPI_Sewing` con tolerancia según
  el tamaño de la pieza, armar los sólidos que cierren y `ShapeFix`. Devolver
  también un resumen: sólidos, superficies y bordes abiertos.
  `Shape::from_iges` en Rust y pruebas en `libs/cad/occt/tests`.
- **I2 En el modelo.** `ImportFormat::Iges`, que se guarda en el proyecto igual
  que STEP. Si es sólido: unir, restar o intersecar como hoy. Si es superficie:
  se agrega como pieza de superficie y se puede usar con Engrosar o con Coser.
  Proyectos viejos se siguen abriendo igual (el enum solo agrega un caso).
- **I3 Interfaz.** «Importar STEP» pasa a «Importar STEP o IGES…» (filtro
  `.step .stp .igs .iges`). El mensaje dice qué quedó: «2 sólidos» o «quedó como
  superficie: 14 bordes abiertos». También: abrir IGES con «Abrir con» en
  Android (`android_files.rs`), en la herramienta de importar del conector MCP y
  en los textos en inglés.
- **I4 Guardar.** `cad_write_iges` con `IGESControl_Writer` en mm, modo BRep o
  caras. Varias piezas con su nombre y color con `IGESCAFControl_Writer` (XCAF
  ya se enlaza para STEP). Agregar IGES a la lista de formatos del diseño, con
  la opción «para programas viejos/CNC» (modo caras).
- **I5 IGES de dibujo 2D.** Si el archivo trae solo curvas planas (líneas,
  arcos, cónicas, splines; tipos 110/100/104/126), ofrecer meterlas en un sketch
  como un DXF: se pasan a las formas de `sketchFiles.ts` (`Shape`) y se usa
  `addShapes` y la detección de relaciones que ya existen.
- **I6 Probar.** Ida y vuelta (guardar IGES → abrir → mismo volumen), un IGES
  en pulgadas, un IGES de solo caras con rendijas, uno 2D y una prueba del
  conector MCP. Después, probarlo en la app con archivos reales.

## Riesgos

- IGES mal hechos (rendijas grandes, caras dadas vuelta): si al coser no cierra,
  queda como superficie y se avisa. Nunca se arma un sólido falso.
- La tolerancia de costura: muy chica deja todo abierto y muy grande junta
  bordes que no van. Se parte de lo que diga el archivo (su resolución) y se
  limita según el tamaño de la pieza.
- La app crece unos MB con el traductor IGES (se mide en I0).
