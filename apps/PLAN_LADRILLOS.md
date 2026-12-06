# Plan: modelos de ladrillos (interior estándar + cáscara a medida)

Pedido 2026-12-05: convertir cualquier forma (STL, sólido de Diseñar o modelo de la
app) en un modelo armable con ladrillos de encaje, pero de alta calidad: por dentro
ladrillos estándar, por fuera piezas propias que conservan la forma real. Sumar
métodos de tolerancia para que el encaje salga bien en cualquier impresora.

En los textos de la app se dice «ladrillos» o «ladrillos compatibles»; nunca una marca.

## Decisiones

- **Dónde vive**: panel izquierdo «Ladrillos» dentro de Preparar para imprimir, al
  lado de Articulados. No es área nueva ni modo de Diseñar.
- **Diseñar entra en dos puntos**: los ladrillos estándar están en la Biblioteca como
  piezas con medidas, y cualquier pieza generada se puede abrir en Diseñar, retocar y
  devolver al conjunto.
- **Camino mixto**: interior de ladrillos estándar (firme, se puede comprar o
  imprimir) + cáscara de piezas a medida (lisa, fiel a la forma).
- **Una sola entrada**: los tres orígenes se convierten primero en una malla cerrada;
  de ahí en adelante el camino es el mismo.
- **Tolerancias compartidas**: el valor medido de encaje se guarda por impresora +
  material y lo usan ladrillos, articulados y uniones.
- **Se rehace solo**: el resultado es una modificación del objeto; si cambia la forma
  o un ajuste, se vuelve a generar (salvo las piezas fijadas a mano).

## Medidas base

Sistema estándar (se guardan en un solo lugar, `BrickSystem`):

- Paso entre botones: 8,0 mm. Alto de ladrillo: 9,6 mm. Alto de placa: 3,2 mm (1/3).
- Botón: Ø 4,8 mm, alto 1,7 mm. Pared: 1,5 mm. Holgura lateral: 0,1 mm por lado.
- Tubo de abajo: Ø exterior 6,5 mm, interior 4,8 mm.

Tamaños disponibles:

- **Estándar (8 mm)**: compatible con ladrillos comprados. Va bien en resina y en
  filamento con boquilla fina.
- **Doble (16 mm)**: todo al doble; calza sobre el estándar. Recomendado para
  filamento con boquilla de 0,4.
- **Libre**: el usuario elige el paso (modelos gigantes o miniaturas); pierde la
  compatibilidad con piezas compradas y la app lo avisa.

## Fases

### L0 — Sistema de medidas
- `libs/pinocchio/print3d/src/bricks/` (módulo nuevo): `BrickSystem` con todas las
  medidas, los tres tamaños y la conversión mm ↔ botones/placas.
- Pruebas: medidas del estándar, el doble calza sobre el estándar.

### L1 — Ladrillos como piezas
- Generador con medidas: ladrillo, placa, baldosa lisa, pendiente, pendiente
  invertida, redondo, esquina. Entradas: ancho × largo en botones, alto en placas.
- Sale como sólido exacto (para Diseñar) y como malla (para imprimir).
- Abajo: tubos en piezas de 2 o más de ancho, barras en las de 1 de ancho.
- Biblioteca: pestaña «Ladrillos» con el generador; se insertan en cualquier diseño.
- Pruebas: cada tipo cierra bien, dos ladrillos apilados no se pisan.

### L2 — Encajes y tolerancias
Se apoya en lo que ya existe en `calibration.rs` (`clearance_test`,
`solve_hole_comp`) y en `Tolerances` de `config.rs`.

- **Tira de prueba de encaje**: una placa chica con botones a varias holguras
  (p. ej. −0,10 a +0,20 en pasos de 0,05) y su contraparte con huecos, cada una con
  su número grabado. El usuario imprime, prueba y dice cuál calza.
- **Ajuste «Encajes»** por impresora + material (en «Poner a punto»): guarda la
  holgura elegida. `Tolerances` gana `stud_fit`; articulados y uniones leen el mismo
  ajuste en vez de su valor fijo.
- **Compensación de agujeros y contornos**: los agujeros salen chicos y los botones
  grandes; se corrige en la pieza con el valor medido (el del bloque de calibración
  si ya existe, o el de la tira).
- **Primera capa**: bisel chico en la base de cada pieza para que el ensanche de la
  primera capa no trabe el encaje.
- **Encaje que perdona** (opción): botón hueco y tubo ranurado que ceden un poco;
  aguanta más error de impresora a cambio de algo menos de agarre.
- **Fuerza de agarre**: suave / normal / firme, que mueve la holgura alrededor del
  valor medido (un modelo de exhibición quiere firme; uno para armar y desarmar, suave).
- **Orientación**: botones siempre hacia arriba al imprimir; la app lo fija sola.
- **Resina**: tira de prueba propia y uso de las compensaciones que ya tiene.
- **Sin medir**: valores de partida razonables por tipo de impresora y un aviso de
  que conviene imprimir la tira antes de un modelo grande.
- Pruebas: la tira trae todas las holguras, el ajuste guardado cambia la pieza.

### L3 — Rejilla
- Entrada: malla cerrada (si no cierra, se ofrece Reparar antes).
- El usuario elige tamaño (alto en ladrillos o en mm), orientación y dónde apoya.
- Se llena una rejilla de celdas de 1 botón × 1 botón × 1 placa: cada celda queda
  como dentro, fuera o borde (la superficie pasa por ella).
- Vista previa en el visor: celdas de borde y de interior con colores distintos,
  contador de botones y tamaño real.
- Ajuste fino: mover la rejilla medio botón para que calce mejor con la forma
  (simetría, pies, base plana).
- Pruebas: esfera y cubo dan el número de celdas esperado; forma simétrica da
  rejilla simétrica.

### L4 — Interior de ladrillos estándar
- Las celdas de dentro se juntan en ladrillos y placas lo más grandes posible,
  usando solo los tipos que el usuario tiene marcados (lista de piezas disponibles).
- **Trabado**: cada capa cruza las juntas de la de abajo; se revisa con un grafo de
  conexiones que todo el modelo sea una sola pieza unida, sin columnas sueltas ni
  costuras verticales largas. Donde falla, se rehace esa zona con otra combinación.
- **Hueco**: opción de dejar solo una pared de N botones más columnas y vigas
  internas; ahorra muchas piezas en modelos grandes.
- **Estabilidad**: centro de peso sobre la base, aviso de partes que cuelgan con
  poco agarre (brazos, colas) y propuesta de refuerzo.
- Pruebas: ninguna celda queda sin pieza, todo conectado, ninguna pieza se pisa.

### L5 — Cáscara a medida
- Las celdas de borde se agrupan en piezas de buen tamaño (ni migas ni piezas
  enormes), siguiendo la forma: una pieza por zona suave, cortes en las aristas.
- Cada pieza: por fuera, la superficie real del modelo; por dentro, botones y
  huecos que calzan con el interior o con otras piezas de cáscara.
- **Reglas**: grosor mínimo, cada pieza agarra al menos N botones, se puede poner
  desde arriba sin chocar (orden de armado posible).
- **Casos sin encaje vertical** (bajo un voladizo, caras colgantes): encaje lateral
  o pieza que entra desde abajo; si no hay salida, se une a la pieza vecina.
- Detalles más finos que un botón quedan dentro de una sola pieza, sin cortarlos.
- Recortes con las booleanas de mallas grandes que ya tiene la app.
- Líneas de junta: opción de dejarlas a la vista (aspecto de ladrillos) o ajustadas
  (aspecto liso).
- Pruebas: cáscara + interior reconstruyen la forma dentro de una tolerancia,
  ninguna pieza queda sin agarre, el orden de armado existe.

### L6 — Colores
- Color por pieza desde la textura o el color del modelo; el interior va en un
  color cualquiera (no se ve).
- Paleta: los filamentos o resinas que el usuario tiene; cada color del modelo se
  acerca al más parecido.
- Pintar a mano piezas o zonas. Los cortes de la cáscara pueden seguir los cambios
  de color para que cada pieza sea de un solo color.
- Pruebas: modelo de dos colores da piezas de dos colores con el corte en el límite.

### L7 — Panel «Ladrillos»
Panel izquierdo en Preparar para imprimir, con pestañas:

1. **Rejilla** — tamaño, orientación, apoyo (L3).
2. **Interior** — piezas disponibles, hueco, trabado, avisos (L4).
3. **Cáscara** — grosor, tamaño de pieza, juntas (L5).
4. **Colores** — paleta y pintado (L6).
5. **Encaje** — ajuste medido, fuerza de agarre, imprimir tira de prueba (L2).
6. **Salida** — lista, instrucciones, placas (L8).

- Panel derecho: resumen (botones, cantidad de piezas, peso, tiempo estimado) y
  botón para abrir el panel.
- Visor: vista armada, vista explotada, ver capa por capa, ver solo interior o solo
  cáscara, tocar una pieza para ver sus datos.
- Se guarda en el proyecto `.pinocchio` como modificación del objeto.
- Textos con `t()` y catálogo en inglés; atajos reasignables.

### L8 — Salida
- **Lista de piezas**: cuántas de cada tipo y color; las estándar separadas de las
  propias. Exporta a CSV y PDF.
- **Instrucciones de armado**: paso a paso por capas o por grupos, cada paso
  muestra las piezas nuevas resaltadas. En la app (con flechas) y en PDF.
- **Placas de impresión**: piezas acomodadas por color y por material, botones
  arriba, con el número de pieza grabado por dentro donde quepa.
- Elegir qué se imprime: todo, o solo la cáscara si los estándar se compran.
- Envío directo al laminador; exportar STL/3MF por pieza o por placa.

### L9 — Retocar piezas en Diseñar
- «Abrir en Diseñar» sobre una pieza: los ladrillos estándar llegan como sólido con
  medidas; las de cáscara, como malla con sus encajes como sólido encima.
- Al volver, la pieza queda **fijada**: no se regenera aunque cambien los ajustes;
  si deja de calzar con las vecinas, la app lo avisa.
- Piezas propias del usuario: diseñar una pieza especial con la rejilla de botones
  como guía y sumarla a la lista de piezas disponibles del interior.

### L10 — Conector para IA
- Herramientas: crear el modelo de ladrillos de un objeto, cambiar ajustes, pedir
  la lista de piezas, las instrucciones y las placas, generar la tira de prueba.
- Guía del conector actualizada.

### L11 — Pruebas reales
- Tira de prueba impresa en filamento y en resina; se guarda el ajuste.
- Modelo chico (unos 12 botones de alto) completo: imprimir, armar, revisar agarre
  y juntas. Mezclar con ladrillos comprados para confirmar compatibilidad.
- Modelo con voladizos y con dos colores.

## Segunda etapa: modo «de bloques» (decidido 2026-12-05)

Primera prueba real (un elefante de 18 botones por el conector): la cáscara a medida da
pedazos chiquitos, piezas sueltas y partidas, y el resultado parece un modelo liso
cortado, no algo armado con bloques. El usuario quiere lo contrario: **aproximar** el
modelo con piezas de catálogo, con los botones a la vista, como un set de marca
(referencia: `~/Descargas/Gonfoterio de bloques_ vistas de catálogo.png`). Tiene que
servir para **vender un servicio**: resultado limpio, armable y repetible, no un prototipo.

Regla nueva: el modo «de bloques» es el normal; la cáscara a medida pasa a ser la
opción «forma exacta». Ninguna pieza más chica que una placa 1×1. Piezas especiales
solo donde el usuario las marque.

### B0 — Criterio de calidad (antes de programar)
Qué se mide en cada modelo de prueba, para saber si está «para vender»:
- 0 piezas sueltas, 0 partidas, 0 más chicas que una placa 1×1; todo trabado.
- Parecido: distancia media y máxima entre el modelo y el armado, y vista de siluetas.
- Armable: cada paso se puede poner con la mano, sin piezas que tapen el camino.
- Imprimible sin soportes (o comprable: lista con piezas de catálogo conocidas).
Banco de modelos: elefante, gonfoterio, un busto, un auto, una pieza técnica.

### B1 — Borde con piezas de catálogo
- La rejilla decide cada celda de borde por **cuánto la llena** el modelo (ya existe
  `border_min_fill`): se llena con pieza estándar o se deja vacía. Sin cáscara.
- El reparto trabado de L4 cubre también el borde (mismo algoritmo, una sola pasada).
- Tamaño mínimo y limpieza: sin celdas aisladas, sin columnas de 1×1 colgando; lo fino
  (cola, colmillos) se engrosa hasta 1 botón o se marca como pieza especial (B4).

### B2 — Pendientes y curvas
- Catálogo: pendientes 1×2, 2×2, 2×3, 2×4 (33° y 45°, normales e invertidas), curvas
  (pendiente redondeada 1×2, 1×3, 2×2, 2×4), cuñas en planta, redondos 1×1 y 2×2,
  baldosas. `BrickKind` ya tiene Slope, SlopeInverted, Round, Corner, Tile: faltan las
  curvas y las cuñas, y sus mallas en `parts.rs`.
- En el borde, se elige la pieza cuya cara inclinada sigue mejor la superficie del
  modelo (normal media de la celda), respetando el trabado.
- Baldosas arriba solo donde el usuario pida «liso»; por defecto botones a la vista.

### B3 — Escala y detalle
- Asistente de tamaño: muestra el modelo a 20, 30, 40, 60 botones con piezas, costo y
  parecido, y recomienda el más chico que pasa el criterio de B0.
- Rejilla más fina en vertical (ya es por placas) y medio botón de corrimiento donde
  mejora la silueta (existe `best_offset`; llevarlo por zonas).

### B4 — Piezas especiales marcadas
- El usuario marca zonas (pintando o por objeto): «esta parte es una pieza especial»
  (colmillos, cuernos, ojos). Sale como pieza a medida con botón o hueco estándar y
  tamaño mínimo garantizado; el resto del modelo nunca lleva piezas a medida.

### B5 — Color de verdad
- Arreglar que el color del modelo llegue al reparto (hoy un PLY con colores sale de
  un solo color) y que las piezas se vean con su color en el visor y en Fabricar.
- Paleta de ladrillos comprables (nombres de color comunes) y placas por color reales.

### B6 — Salida de producto
- Instrucciones de armado en PDF como un set: portada, lista de piezas con dibujo,
  un paso por página con las piezas nuevas resaltadas, sub-armados.
- Lista de piezas exportable para comprar (formatos de las tiendas de piezas sueltas).
- Render de catálogo (frente, lado, 3/4, arriba) con el motor de render de la app.

### B7 — Partes y articulaciones
- Separar el modelo en sub-armados (cabeza, patas, cuerpo) que se arman aparte.
- Uniones móviles con piezas de catálogo (bisagra, rótula) entre sub-armados.
- Botones de lado (placas con botones hacia afuera) para costados lisos: lo último,
  es lo más difícil de automatizar.

### B8 — Prueba real y ajuste
- Imprimir y armar el banco de B0; corregir encajes y reglas con lo que salga.

Orden: B0 → B1 → B5 → B2 → B3 → B6 → B4 → B7 → B8. Con B1 + B5 ya se ve el cambio;
B2 es lo que lo hace verse profesional; B6 es lo que se entrega al cliente.

## Orden sugerido

L0 → L1 → L2 (ya deja algo útil: ladrillos sueltos que encajan) → L3 → L4 →
L5 (la parte más difícil) → L7 → L8 → L6 → L9 → L10 → L11.

## Riesgos

- **Cáscara** (L5): agrupar el borde en piezas armables y bonitas es lo más
  difícil; se parte con una versión simple (una pieza por columna de borde) y se
  mejora después.
- **Encaje en filamento a 8 mm**: está al límite; por eso existe el tamaño doble y
  el encaje que perdona.
- **Cantidad de piezas**: un modelo grande puede dar miles; la rejilla y el
  trabado tienen que ser rápidos y el visor mostrar las piezas por instancias.
- **Paredes finas** del modelo (orejas, alas) más delgadas que un botón: quedan
  como una sola pieza de cáscara sin interior.

## Avance

- 2026-12-05: plan escrito.
- 2026-12-05: L0 hecho (sin commitear): `libs/pinocchio/print3d/src/bricks/` con
  `system.rs` (`BrickSystem`, tamaños estándar/doble/libre) y `types.rs` (lo que se
  pasan las fases: `BrickGrid`, `BrickPiece`, `ShellPiece`, `BrickModel`, `BrickFit`).
  6 pruebas pasan. Ejes: Y arriba; celda = botón × placa × botón.
- Reparto: la librería de L1, L2 y L3 va primero (`parts.rs`, `strip.rs`,
  `voxel.rs`); lo que se ve en la app de L1 (pestaña de la Biblioteca) y de L2
  (ajuste «Encajes» en Poner a punto) entra junto con el panel (L7).
- 2026-12-05: L1, L2 y L3 hechos en la librería (sin commitear): `parts.rs`
  (`brick_mesh`, `brick_catalog`; solo malla, falta el sólido para Diseñar),
  `strip.rs` (`fit_strip`, `solve_fit`), `voxel.rs` (`voxelize`, `fit_scale`,
  `best_offset`, `grid_preview`, `seal_grid`). La tira y los ladrillos aplican la
  holgura a las mismas dos medidas (pared interior y tubo).
- 2026-12-05: L5 hecho en la librería (sin commitear): `shell.rs` con
  `prepare_grid` (va antes de armar el interior), `plan_shell` (reparto rápido),
  `build_shell` (forma de cada pieza) y `assembly_order`. Versión simple: franjas
  de un ladrillo y baldosas de 4 botones corridas en franjas alternas; huecos
  redondos para los botones. Falta: cortes que sigan aristas, encaje
  lateral para las piezas sueltas, y sumar a la tira de prueba el hueco redondo.
- 2026-12-05: L6 y L8 hechos en la librería: `colors.rs` (paleta, color por celda
  y por pieza, pintado a mano, uso por color) y `output.rs` (`parts_list`,
  `parts_csv`, `build_steps`, `print_plates`). La cáscara corta por el límite de
  color (`plan_shell_colored`). Falta grabar el número en cada pieza.
- 2026-12-05: L4 hecho en la librería (sin commitear): `layout.rs`
  (`layout_interior`, `piece_links`, `build_order`): cursos de 3 placas, llenado
  goloso con dirección alternada, fusión y reparación local. Esfera de 150 000
  celdas en ~3 s, sin grupos sueltos. Falta: vigas en el modo hueco y proponer
  refuerzos (los agarres débiles solo se informan).
- 2026-12-05: `pipeline.rs` (sin commitear): `BrickJob` (lo que se guarda),
  `plan_bricks` (rápido, vista previa) y `build_bricks` (forma de la cáscara).
  Prueba de punta a punta con una esfera de dos colores. 57 pruebas pasan en total.
- Commit `0cdd9e6`: todo lo anterior menos `layout.rs` y `pipeline.rs`.
- 2026-12-05: L9 hecho en código (sin commitear, sin probar en la app):
  - Biblioteca: pestaña «Ladrillos» (`libs/cad/model/src/library/bricks.rs`): ladrillo, placa,
    baldosa, pendiente, pendiente invertida, redondo y esquina como sólidos exactos, con las
    mismas medidas y tolerancias que `brick_mesh` (prueba: volumen igual a la malla ±1 %).
    Variante «AxLxP» (+ «-d» doble); `LibraryPart.brick` lleva sistema y encaje propios. Los
    ladrillos no son comprados: se fabrican.
  - Cáscara fijada: `LockedShell` (celdas, astillas, botones y huecos al fijarla) en
    `BrickJob.shell_locked`; `plan_shell_locked` la reserva con su número y sus encajes, no la
    junta ni la parte; si la rejilla cambió va a `stale` (aviso, no error). Las fijadas del
    interior que ya no caben, igual (`BrickPlanned.stale`). Ningún número de fijada pasa a
    otra pieza (`LayoutConfig.reserved`). `build_shell_with` / `build_bricks_with` usan la
    malla retocada; `check_retouched` revisa que no pise a las vecinas y conserve botones y huecos.
  - Diseñar: la malla retocada vive en una pestaña de diseño del proyecto; `BrickJob.retouched`
    guarda su número. `ImportFormat::Mesh` (malla dentro del documento, pieza de malla con
    booleanas por triángulos) para las piezas de cáscara. Comandos `bricks_open_piece` y
    `bricks_return_piece`; panel Salida → «Retocar piezas» (Retocar en Diseñar, Devolver al
    modelo, Soltar con confirmación) e Interior → «Tamaños propios».
  - Falta: probar en la app; diseñar una pieza propia con la rejilla de botones como guía
    (forma libre para el interior: fuera de alcance por ahora).
- 2026-12-05: L10 hecho (sin commitear): herramientas `print_bricks_*` en
  `apps/desktop/src/mcp/tools/bricks.rs`, tema `bricks` en la guía, comandos
  `bricks_*_impl` anotados en la tabla interna de `cad.rs`. Prueba de punta a
  punta `bricks_from_a_block` en `apps/mcp/tests/mesh.rs`.
- 2026-12-05: el color de la superficie (vértices × material × textura) ya llega al
  reparto (`surface_colors` en `apps/desktop/src/bricks.rs`).
- Comprobado al cierre: `tsc --noEmit`, `cargo check -p pinocchio-app`, 61 pruebas
  de ladrillos, 26 del conector y la de punta a punta.

- 2026-12-05: cáscara (sin probar en la app): las piezas ya no doblan aristas vivas
  (`ShellConfig.follow_edges`, zonas por dirección de la superficie); las piezas sin
  botones que pueden entrar de lado llevan espiga lateral hacia su vecina de cáscara
  (`side_pegs`, `ShellPlan.side_links`) y van al final del armado; el interior también
  se sella bajo los voladizos (antes quedaban ladrillos a la vista por debajo). 64 pruebas.

- 2026-12-05 (segunda tanda, sin probar en la app): ajuste «Encajes» por impresora +
  material desde el panel (`lib/slicerTarget.ts`); tira de prueba con huecos redondos
  (`BrickFit.round_extra`, `solve_fit_round`, clave `brick_round_extra`) y la cáscara la
  usa; número grabado en una cara escondida de cada pieza de cáscara (`engrave.rs`);
  vigas en el modo hueco (`beam_every`, `beam_plates`) y propuesta de refuerzos
  (`LayoutReport.reinforcements`, `apply_reinforcements`); pintar a mano
  (`paintPiece`), color en el nombre de cada pieza y piezas juntas por color; resumen
  en el panel derecho; reparto que se recalcula al entrar a la pestaña; tocar una
  pieza en el visor (`bricks_pick`), deslizador «Separar»; conector:
  `print_bricks_piece_open/return/release`.

- 2026-12-05 (calibración del encaje, sin probar en impresora): paso «Encaje de ladrillos»
  en «Poner a punto» (prueba `brick_fit`, avanzado; también en el conector); la tira
  sale compensada con el botón medido (`solve_contour`, clave `brick_contour_comp`);
  `brick_round_extra` ahora sí se guarda (faltaba registrar la clave); elegir posición
  ya no borra contornos ni bisel; «Imprimir ladrillos de confirmación» (`bricks_fit_check`:
  2×2, 2×4 y placa 2×2 con el encaje elegido).

- 2026-12-06 (B0, B1, B5 en código; probado por el conector con el elefante, no en la
  ventana de la app): modo «de bloques» por defecto (`BrickJob.mode`, `blocks.rs`:
  llenado por volumen, partes finas, migas), zonas de color en el reparto
  (`LayoutConfig.zones`: una pieza no junta dos colores), medida de calidad
  (`blocks_quality`), color de PLY corregido (se leía como lineal), colores que
  sobreviven a reparar la malla, piezas con su color real en las vistas. Elefante a 33
  botones: 1170 piezas, calidad OK, gris con colmillos blancos.
- 2026-12-06 (B2, primera parte, en código): pendientes en los escalones
  (`plan_slopes`, `BlocksConfig.slopes`): donde la superficie sube un ladrillo, la pieza
  de la orilla es una pendiente 2×1 o 2×2. Entran como piezas ya puestas; si alguna
  debilita el armado se dejan fuera por tandas. Elefante a 33 botones: 35 pendientes,
  calidad OK. Falta de B2: pendientes invertidas (panza), curvas y esquinas.
- 2026-12-06 (B3 en código): asistente de tamaño (`size_options`, comando `bricks_sizes`,
  herramienta `print_bricks_sizes`, botón «Ayúdame a elegir el tamaño»): mide el armado
  en varios anchos sin repartir (7 tamaños del elefante en 11 s), con piezas estimadas y
  parecido al modelo, y recomienda el más chico que ya se parece (≥ 85 % y sin engrosar
  partes finas).
- 2026-12-06 (B6, primera parte, en código): instructivo de armado en PDF
  (`booklet.rs`, comando `bricks_booklet`, herramienta `print_bricks_booklet`, botón
  «Guardar instructivo (PDF)»): portada, lista de piezas con dibujo y un paso por
  página con las piezas nuevas a color sobre lo ya armado. Elefante de 611 piezas:
  80 páginas, 6 MB. Las piezas escondidas toman el color que más se ve (no suman un
  color a la compra). Falta de B6: nombres de piezas traducidos en el PDF, dibujo real
  de la pendiente, lista en formato de tiendas, renders de catálogo.
- 2026-12-06 (corrección del usuario: «muchas placas y demasiadas piezas; debió hacer
  piezas propias centrales para el volumen»): por defecto en el modo de bloques
  `bricks_only` (la rejilla se ajusta a pisos de un ladrillo, `snap_to_bricks`; el
  reparto pone primero ladrillos de alto completo, `LayoutConfig.tall_first`, y placas
  solo para trabar) y `core` (`plan_core`: cajas grandes propias en el centro que no se
  ve, hasta 10 botones de lado y 6 ladrillos de alto, con botones arriba y encaje abajo).
  Las zonas de color ahora pasan hacia adentro (`spread_zones`): antes el color obligaba
  a poner una placa en toda la superficie. Elefante a 33 botones: de 1170 a 602 piezas,
  20 núcleos, 76 pendientes, 6 % de placas 1×1, calidad OK.
- 2026-12-06 (segunda corrección: «602 piezas solo para imprimir un elefante es
  descabellado; una pieza central grande y que crezca hacia los lados»): **piezas unidas**
  (`fuse.rs`, `BlocksConfig.fuse_studs`, 16 por defecto, 0 = no unir). Los ladrillos
  vecinos del mismo color se imprimen como una sola pieza grande (`fuse_pieces`) con base
  plana, botones en cada techo libre y el encaje solo abajo (`lump_mesh`); un ladrillo
  puede sobresalir un botón como alero, con rampa por debajo, así nada pide soportes.
  Nunca se traban entre sí (una no queda encima y debajo de otra). Van en `planned.lumps`
  y, para la app, como piezas de `plan.pieces` / `model.shell` con la etiqueta «pieza
  unida». Elefante a 33 botones: de 602 a 80 piezas. Se midió antes un núcleo con botones
  hacia los costados cubierto con placas: da más piezas (787), no menos, porque las curvas
  parten cada cara en terrazas chicas. Lo que frena unir más es solo la regla de «sin
  soportes» (voladizos de más de un botón). Falta: marcar las costuras de los ladrillos
  en las piezas unidas (hoy salen lisas de costado), bisel de base, y que el dibujo del
  instructivo muestre las rampas.
- 2026-12-06 (el usuario eligió «aspecto de gonfoterio con pocas piezas»): **costados con
  botones y juntas** (`BlocksConfig.side_look`, activado). Las piezas unidas llevan en los
  costados botones de adorno cada un paso y líneas de junta repartidas como placas puestas
  de lado (`lump_mesh` con `Lump.sides`). `plan_sides` decide dónde caben: un botón de
  costado se mete en la columna vecina, así que las piezas de esa columna que van más arriba
  se arman después y las de más abajo antes; si eso contradice el orden, ese costado queda
  liso. El orden de armado sale de ahí. La imagen del conector ahora sombrea plano las
  piezas (`mcp/model.rs`). Falta de esta tanda: colmillos y cola como piezas propias con su
  forma real, articulaciones, y probar en la impresora cómo salen los botones de costado.

## Pendiente

- Encaje: los valores de partida y el rango de la tira son estimados; corregirlos con
  la primera tira impresa de verdad. Agujeros (`hole_comp`) queda en 0 al usar la tira.

- L11: probar en la app y en la impresora (tira de prueba, modelo chico, mezcla
  con ladrillos comprados). Nada de la segunda tanda se ha visto en pantalla.
- Una pieza suelta cuya única vecina es un ladrillo del interior sigue yendo pegada
  (a un ladrillo estándar no se le puede abrir un agujero).
- Color: las piezas de Fabricar no tienen color propio; va en el nombre y en el
  orden. Faltan piezas coloreadas en el visor y placas realmente separadas por color.
- Número grabado: solo en piezas de cáscara (las estándar se reconocen por la forma).
- Conector: falta herramienta para la tira de huecos redondos (`bricks_solve_fit_round`
  ya está en la tabla interna).
- Vista armada con la forma real después de «Crear ladrillos».
- Al quitar un color de la paleta no se reacomodan las piezas pintadas a mano.
