# Articulados: modelos que se arman y se mueven

Plan desde el 2026-11-30. Pedido del usuario: «ponerle articulaciones a los modelos 3D y que se
articulen y se conecten… armarlos como si fueran armables pero además movibles». Precisiones
suyas: él **elige dónde va cada articulación**; el volumen de esa zona **se saca y se reemplaza
por el mecanismo**; y el cortador de hoy **no sirve tal cual** porque corta con un plano sin
fin (cortar una pata corta también las otras).

Leyenda: ✅ hecho · 🟡 a medias · ❌ falta.

## La idea en simple

1. Marcas en el modelo dónde va una articulación: aparece una **franja** que rodea esa parte
   (por ejemplo el codo). La mueves, la giras y le cambias el ancho.
2. Eliges el tipo: **rótula**, **bisagra**, **giro** o **eslabón**.
3. La app saca lo que hay dentro de la franja y pone el mecanismo. Lo de un lado queda como una
   pieza y lo del otro como otra, unidas por el mecanismo.
4. El ancho de la franja decide cuánto dobla. La app muestra el ángulo hasta el choque.
5. Lo mueves en pantalla para probarlo y después imprimes las piezas para armarlas a presión.

```
  antes            después
 ██████          ███▌  ▐███
 ██████    →     ███▌●═▐███      ● = bola   ═ = copa
 ██████          ███▌  ▐███
   brazo        pieza A  pieza B
```

## Lo que ya existe y se reutiliza

- Corte por plano con tapas: `slicer::slice_by_plane` y `capping` (varios contornos, huecos,
  cóncavos; `build_loops` arma los anillos del corte).
- Uniones sobre tapas planas: `planar_joints` (pernos, terraza, bayoneta, riel). Sirven de
  modelo para medir el espacio libre (`free_depth`) y la pared mínima.
- Holguras por impresora y material: `fab::FabTolerances::derive` (la única fuente).
- Booleanas de mallas robustas: `manifold-rust` (ya en el workspace, lo usa `libs/cad/scan`).
- Esqueleto ajustado al modelo: `pinocchio_embedding::fit_skeleton`, `BodyPlan`, pose y rig.
- Choques y barrido de movimiento: la idea de `assembly::sweep_steps` / `first_clash` del CAD.
- Placas, orientación por pieza, etiquetas y «Preparar todo»: `nesting`, `orientation`,
  `labeling`, `print_all`.

## Fases (en el orden en que conviene hacerlas)

### A0 — Corte local ✅

Hecho el 2026-11-30: `articulated/local_cut.rs` con `local_cut(malla, plano, punto)` y
`local_ring` (vista previa sin cortar, para la franja de A1). Errores con aviso: `NoRing`,
`OpenRing`, `RingsTouch`, `NotSeparated`. Piezas sueltas que el corte no toca (ojos,
cavidades) van con el lado más cercano. 12 pruebas en `tests/local_cut.rs` (figuras de
cubitos: cuadrúpedo, pata hueca, arco, piezas que se tocan, plano inclinado y sobre
vértices, malla abierta). Todavía no está en la app: entra con la franja (A1).

Base de todo lo demás. Un plano cruza el modelo en varios anillos separados (uno por pata, por
la cola…). El corte local **solo usa el anillo donde hizo clic el usuario**:

- Calcular los tramos de intersección del plano con la malla y armar los anillos
  (`capping::build_loops`).
- Elegir el anillo que encierra (o está más cerca de) el punto del clic.
- Partir solo los triángulos que cruzan ese anillo. Separar la malla en dos partes recorriendo
  vecinos sin cruzar el anillo elegido. El resto del modelo queda igual.
- Tapar ese único anillo (con huecos si los tiene).
- **Avisos en vez de cortar mal:** si el anillo no cierra, si toca otro anillo (la cola pegada a
  una pierna) o si al recorrer vecinos el modelo no queda en dos partes (el anillo no aísla la
  pata, típico en hombros). El aviso sugiere mover o inclinar el plano.
- Pruebas: cuadrúpedo sintético de cápsulas (como `embedding/tests/characters`): cortar una
  pata deja las otras tres intactas, y el volumen total se conserva.

### A1 — Franja ✅

Hecho el 2026-11-30 (falta probarlo en la app abierta):
- Lib `articulated/band.rs`: `Band`, `band_preview` (los dos anillos + círculo más grande que cabe
  adentro), `band_cut` (cuerpo, parte que cuelga y rebanada), `suggest_band` (al hacer clic:
  la dirección con el corte más chico, centrada en el anillo, ancho = ⅓ del grosor),
  `straighten_band` (busca hasta 40° alrededor de la dirección actual), `inner_circle`. Aviso nuevo
  `BandLeaks`: la rebanada se sale de la franja (un borde cayó en el cuerpo). 5 pruebas más en
  `tests/local_cut.rs`.
- Escritorio `apps/desktop/src/articulated.rs`: `articulated_suggest_band`, `articulated_preview_band`,
  `articulated_straighten_band` (la franja va en la escena, el ancho en mm).
- Interfaz: pestaña **Articular** en el editor de Fabricar (`ArticulatePanel.tsx`, `lib/articulated.ts`):
  agregar con un clic en el modelo (modo de clic `band`), lista con estado, ancho, Mover/Girar,
  Enderezar, grosor adentro y tamaño de mecanismo que cabe (pared 1,6 mm). Visor: `setBands`
  dibuja los anillos (naranja la elegida, rojo si no sirve) con manija (`TransformControls`); al
  soltarla se recalcula. Las franjas se ven solo con esa pestaña abierta y se borran al cargar otro
  modelo; todavía no se guardan en el proyecto (A6). Catálogo `i18n/en.articulated.ts`.

- Una franja = dos cortes locales paralelos en la misma parte: centro, dirección (se puede
  inclinar) y ancho. Resultado: pieza A, la rebanada que se tira y pieza B.
- En el visor: la franja se dibuja como un anillo semitransparente sobre el modelo, con manijas
  para mover, girar y cambiar el ancho. Se ve en vivo cuál anillo toma.
- Medidas de la zona: grosor interior (el círculo más grande que cabe dentro del anillo) para
  saber qué tamaño de mecanismo entra con la pared mínima.

### A2 — Mecanismos ✅

Hecho el 2026-11-30 (falta probarlo en la app abierta y en la impresora):
- Lib `articulated/mechanisms.rs` (dependencia nueva `manifold-rust`): `build_joint` (una franja),
  `build_joints` (varias: cada franja se busca en la pieza donde cae), `overlap_volume` (para
  choques), `hinge_axis` (eje automático girado N°). Rótula: copa hundida en el cuerpo (centro de
  la bola en su cara, así el ancho queda libre para doblar), boca de 0,92 × la bola. Bisagra:
  lengüeta redondeada + dos mejillas + pasador aparte (máx. 1,75 mm). Giro: eje con cabeza en cono
  partida por una ranura y cámara en el cuerpo. Eslabón = rótula chica (0,6 en vez de 0,85).
  Errores `TooThin {max}`, `BandTooNarrow {min}`, `Boolean`. 7 pruebas en `tests/mechanisms.rs`
  (cerradas y sin pisarse en reposo); `exportar_para_ver` (ignorada) saca cortes en STL.
- Escritorio: `articulated_apply` arma todo y deja el resultado en `print3d_pieces` (Cuerpo,
  Parte N, Pasador N), como «Dividir en piezas»; holgura = ajuste normal de la impresora.
- Interfaz: por articulación, tipo (4 botones), medida (0 = automática) y «Hacia dónde dobla»
  (bisagra); «Aplicar articulaciones» con deshacer y confirmación si ya había piezas; abre la
  vista de piezas.

Piezas paramétricas que se generan como malla y se unen o restan con `manifold-rust`. Tamaño
inicial según el grosor interior de la franja y holguras de `FabTolerances::derive`:

- **Rótula:** bola con cuello en A; copa en B con boca un poco más chica que la bola para que
  entre a presión y no se salga. Ranura opcional en la copa para que ceda al armar.
- **Bisagra:** lengüeta en A y horquilla en B, con pasador impreso aparte (o filamento de
  1,75 mm como eje). Topes para que doble solo hacia un lado y hasta un ángulo.
- **Giro:** eje con cabeza que entra a presión en B y gira sin salirse.
- **Eslabón:** bisagra o rótula chica pensada para repetirse en cadena (colas, tentáculos).
- Revisar pared mínima y avisar si el mecanismo no cabe. Ofrecer el tamaño más grande que sí
  cabe.
- Pruebas: cada mecanismo cerrado y sin fallas (sirve para imprimir); la holgura medida
  coincide con la pedida.

### A3 — Cuánto dobla ✅

Hecho el 2026-11-30 (falta probarlo en la app abierta y en la impresora):
- `bend_range(&JointBuild)`: gira la parte que cuelga sobre el centro de giro (de a 10° y afinando a
  ~0,3°) hasta que se pisa con el cuerpo, recortando las dos a una esfera alrededor de la
  articulación (`reach` = 4 × radio interior + ancho). Rótula/eslabón: 8 direcciones; bisagra: los
  dos lados; giro: no dobla. `JointBuild` lleva `pivot`, `axis`, `side`, `reach`.
- Rótula: lo que la frena es el cuello contra la boca (~30–35°); cuello bajado a 0,45 × bola.
  `bevel_deg` = «afinar para doblar hasta»: cono en la parte que cuelga entre el borde de la boca y el
  mínimo que deja el cuello (el cuerpo no se toca: la copa es el tope).
- Bisagra: topes con cuñas. La rebanada de la franja (1 mm más gruesa para que pegue) se reparte:
  la parte que cuelga se queda la cuña ±`half` y el cuerpo la de `half + tope` a `360 − half − atrás`
  (sin la punta redonda ni, en el cuerpo, la ranura de la lengüeta). «Solo hacia un lado» = 3° atrás.
  Medido: tope 45° → 45° y 3°. (Intento descartado: puentes entre mejillas, quedaban sueltos;
  recortar sin rellenar no frena: frente a la parte que cuelga el cuerpo no tiene material.)
- Escritorio `articulated_bend`; interfaz: «Afinar para doblar hasta» (rótula), «Solo hacia un lado»
  y «Tope» (bisagra), «Medir cuánto dobla» con el resultado en palabras.
- 3 pruebas más en `tests/mechanisms.rs`.

- Girar B sobre el centro del mecanismo, paso a paso, hasta el primer choque con A: ese es el
  ángulo máximo hacia cada lado. Mostrarlo junto a la franja.
- Opción «Dar más movimiento»: biselar los bordes de A y B junto a la franja (corte en cono) para
  que doble más sin agrandar la franja.
- Los topes de la bisagra respetan el ángulo que elija el usuario.

### A4 — Probar en pantalla ✅ (menos el esqueleto, que pasa a A5)

Hecho el 2026-11-30 (falta probarlo en la app abierta):
- Lib: `build_joints` devuelve `ArticulatedBuild { parts, extras, joints: Vec<JointLink> }` (madre,
  hija, centro, ejes, pasadores). `PoseChecker`: sólidos armados una vez, pares que se pisan con
  matrices 3×4 (caja movida primero, después booleana).
- Escritorio: `AppState::articulated_rig` (se guarda al aplicar; vale mientras las piezas tengan los
  mismos vértices), `articulated_rig`, `articulated_rig_mesh` (binario por pieza),
  `articulated_check_pose` (matrices de la escena → mm Z arriba: R·A·R⁻¹; verificado con números
  después de un error de columnas). Los pasadores no cuentan para choques.
- Interfaz: `lib/articulatedPose.ts` (`poseMatrices`, `gizmoPlacement`, `turnFromGizmo`, prueba
  `e2e/articulatedPose.test.mjs`); visor `setArticulatedPreview/Pose/Gizmo` (piezas de colores en
  lugar del modelo, manija de giro: bisagra solo su eje, giro solo Z); sección «Probar el
  movimiento» en Articular (elegir articulación, choques en rojo y en texto, volver a como se armó).
- Falta: pegar las piezas a los huesos para usar poses y animaciones → con A5.

- Las piezas forman un árbol (el cuerpo en la raíz y cada articulación cuelga de su pieza
  madre). Se mueven rígidas: sin deformar la malla.
- Mover con el mouse: arrastrar una pieza la gira sobre su articulación, dentro del rango de A3.
- Choques en vivo marcados en rojo.
- Si el modelo tiene esqueleto, cada pieza se pega a su hueso y se pueden usar las poses y
  animaciones que ya existen para probar.

### A5 — Propuestas desde el esqueleto ✅

Hecho el 2026-11-30 (falta probarlo en la app abierta):
- Lib `band_at(malla, punto, dirección)`; escritorio `articulated_propose`: por hueso prueba la franja
  en varias fracciones (la base suele estar dentro del cuerpo) y devuelve la primera que sirve.
- `lib/articulatedProposals.ts`: `proposeJoints` sobre `analyzeBody` (patas/brazos/alas: rótula en la
  base y bisagra en las del medio con el eje según cómo dobla; cola/tentáculo/trompa: eslabones;
  cabeza: rótula; dedos fuera por nombre), `hingeTurnDeg`, `boneWorldRotations`, `poseTurns` (cada
  pieza sigue al tramo de su hija; el cuerpo a la raíz). Se descartan las que no se cortan, las
  que no dejan 3 mm de mecanismo y las que caen encima de otra franja.
- Botón «Proponer desde el esqueleto»; al probar el movimiento, las poses de fábrica del esqueleto
  (agachado, sentado, brazos arriba…) mueven las piezas y se revisan choques.
- Probado con esbuild + node en el scratchpad (humanoide con cola sintético: propuestas, eje de la
  rodilla, pose agachado = giro de la rodilla).
- No hecho: las animaciones (solo poses) y la dirección de doblez con «Solo hacia un lado»
  automática (queda apagada; el usuario la prende y gira 180° si hace falta).

### A6 — Imprimir y guardar ✅ (menos números en relieve)

Hecho el 2026-11-30 (falta probarlo en la app abierta y en la impresora):
- Piezas numeradas: «1 Cuerpo», «N Parte», «N Pasador» (lista, placas, hoja de armado; catálogo
  con `{n} Cuerpo`…). No van en relieve sobre la pieza.
- Placas: la pieza que lleva copas de rótula/eslabón sale con la boca hacia arriba (si sus copas
  miran más o menos al mismo lado). `ArticulatedRig.ups` → `print_ups(state)`; `plate_sources` lo
  anota en un `thread_local` (`PRINT_UPS`) y `plan_plates` lo usa justo después (mismo hilo; así no
  cambia la firma que usan el laminador y la resina). Solo con el objeto activo.
- Hoja de armado: botón en Articular, HTML con las piezas y un paso por articulación (rótula: empujar
  la bola en la copa; bisagra: lengüeta entre mejillas + pasador; giro: empujar el eje). `RigJoint.pins`.
- Guardar: `ProjectState.articulated_rig` (`RigDto`, también entra en las copias de deshacer);
  franjas, aplicado y huesos en `ui.json` (`print3d.articulated`). `articulated_apply` en
  `REPLAYABLE` (se rearma si cambia el modelo).
- Conector con IA: `print_articulate` (puntos y direcciones como se ven, Z arriba, mm; tipo, medida,
  ancho, giro de bisagra, un solo lado, tope, afinar) + guía; despacho `articulated_band_at`,
  `articulated_apply`, `articulated_rig`. Prueba `apps/mcp/tests/mesh.rs::articulate_a_leg_and_export_plates`.

### A7 — En una sola pieza ✅

Hecho el 2026-12-01, antes de probar A0–A6 en la impresora (pedido del usuario; falta probar todo
en la app y en la impresora):
- `MechanismParams.in_place` + `print_up`: rótula con techo de la copa en punta (cono a 45° tangente,
  recortado para no pasar la pared) y aviso si la bola queda colgando de su cuello (parte que cuelga
  arriba); bisagra con el pasador impreso dentro (unido a las mejillas, radio
  `min(0,45 ρ, ρ − holgura − 0,8)`) y agujero de la lengüeta en gota hacia arriba
  (`Manifold::hull`), sin pasador suelto; giro sin la ranura de la cabeza. `JointBuild.notes`,
  `ArticulatedBuild.notes`. 3 pruebas (`*_ya_armad*`); los cortes dibujados se ven bien.
- Escritorio: `articulated_apply(..., in_place)`: holgura mínima 0,4 mm, arriba = Z del modelo (de pie),
  todas las partes en una sola pieza «1 Figura armada» (varias cáscaras) con `ups` = Z para que la
  placa no la acueste; sin árbol (no se mueve en pantalla ni hay hoja de armado). Devuelve `ApplyResult`
  (piezas + avisos + `in_place`).
- Interfaz: casilla «Imprimir ya armada (en una sola pieza)» junto a Aplicar; se guarda en el
  proyecto. Conector: `in_place` en `print_articulate` (prueba en `apps/mcp/tests/mesh.rs`).
- Ojo al imprimir: la cara de abajo del cuerpo y de la copa queda sobre la parte de abajo con el
  hueco de la franja (puente sobre aire); laminar sin soportes. Falta probar qué holgura y qué ancho
  de franja funcionan de verdad.

### Conector con IA completo ✅

2026-12-01 (pedido: «todo se conecta con la IA?»). Además de `print_articulate`:
- `print_articulate_suggest` (solo mira): propone desde el esqueleto del modelo. Versión en Rust de las
  propuestas (`skeleton_chains` + `chain_role` por nombres; la app sigue usando `analyzeBody`), prueba la
  franja a lo largo del hueso (`band_along`) y devuelve `joints` listos para `print_articulate`.
  `commands::skeleton_data_impl` separado de `get_skeleton_data`.
- `print_articulate_check` (solo mira): cuánto dobla cada articulación (`articulated_bend_all`, con
  `size`/`reach` guardados en `RigJoint`) y, con `pose`, qué piezas chocan (`articulated_pose_check`).
- `print_assembly_sheet` (escribe): la hoja de armado en HTML (`articulated_sheet`).
- Pruebas: `apps/mcp/tests/mesh.rs::articulate_a_leg_and_export_plates` (medir, pose que choca, hoja,
  aviso sin esqueleto) y `articulated::tests::cadenas_y_papeles_del_esqueleto`. Falta probar la propuesta
  con un esqueleto real por el conector (no hay herramienta de esqueleto en el conector).

## Dónde va el código

- Biblioteca: módulo nuevo `articulated/` en `libs/pinocchio/print3d/src` (`local_cut.rs`,
  `band.rs`, `mechanisms.rs`, `range.rs`, `tree.rs`, `from_skeleton.rs`). La lib trabaja en
  Z arriba y mm, como el resto de print3d. `print3d` suma la dependencia `manifold-rust`
  (workspace).
- Escritorio: comandos nuevos en `apps/desktop/src/articulated.rs`, con la conversión de espacio
  de `print_prep.rs` (`to_print_space` / `from_print_space`).
- Interfaz: en el panel derecho, solo «Hacer articulable» y el resumen. El trabajo va en un
  editor a la izquierda con pestañas **Articulaciones** (franjas y tipos), **Probar** (mover y
  choques) e **Imprimir**. Catálogo `i18n/en.articulated.ts`. Confirmaciones con
  `ConfirmDialog`.

## Notas para trabajar

- Hacer A0 primero y probarlo bien: si el corte local falla, nada de lo demás sirve.
- Booleanas solo con mallas cerradas: si el modelo tiene fallas, pasar antes por reparar
  (`pinocchio-repair`) y avisar.
- No commitear `apps/web/src` entero: agregar archivos por ruta (otra sesión comparte el repo).
- e2e solo si el usuario lo pide.
