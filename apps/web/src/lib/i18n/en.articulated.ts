// Articulados (PLAN_ARTICULADOS): franjas donde van las articulaciones (Fabricar → Articular) y los
// mensajes del corte local que llegan del backend

export const en_articulated: Record<string, string> = {
  Articular: "Articulate",
  Articulaciones: "Joints",
  Enderezar: "Straighten",
  "Carga un modelo para ponerle articulaciones.": "Load a model to add joints to it.",
  "Marca dónde va cada articulación. Lo que queda dentro de la franja se saca y ahí va el mecanismo; el ancho decide cuánto puede doblar.":
    "Mark where each joint goes. What lies inside the band is removed and the mechanism goes there; the width decides how far it can bend.",
  "Haz clic en el modelo, en la parte donde va la articulación.": "Click the model, on the part where the joint goes.",
  "Clic en la parte donde va la articulación (pata, brazo, cola…)": "Click the part where the joint goes (leg, arm, tail…)",
  "Agregar articulación": "Add joint",
  "Articulación {n}": "Joint {n}",
  "Ancho {w} mm · grosor adentro {d} mm": "Width {w} mm · inner thickness {d} mm",
  "Quitar la articulación": "Remove the joint",
  "Pone la franja derecha, atravesando la parte": "Straightens the band so it crosses the part",
  "Arrastra la manija en el visor para mover o girar la franja.": "Drag the handle in the viewport to move or rotate the band.",
  "Grosor adentro: {d} mm": "Inner thickness: {d} mm",
  "Muy delgado: no cabe un mecanismo con pared de {w} mm.": "Too thin: no mechanism fits with a {w} mm wall.",
  "Cabe un mecanismo de hasta {d} mm (con pared de {w} mm).": "A mechanism up to {d} mm fits (with a {w} mm wall).",
  "No hay modelo para cortar.": "There is no model to cut.",
  "La franja no cruza el modelo.": "The band does not cross the model.",
  "La malla tiene un agujero en esa zona: repárala o mueve la franja.": "The mesh has a hole there: repair it or move the band.",
  "Ahí la franja toca otra parte del modelo: muévela o inclínala.": "There the band touches another part of the model: move or tilt it.",
  "Esa franja no suelta la parte (sigue unida por otro lado): muévela o inclínala.": "That band does not free the part (it is still attached elsewhere): move or tilt it.",
  "La franja se mete en otra parte del modelo: hazla más angosta o muévela.": "The band runs into another part of the model: make it narrower or move it.",
  // Mensajes del backend (corte local)
  "la malla está vacía": "the mesh is empty",
  "el plano no cruza el modelo": "the plane does not cross the model",
  "el corte no cierra: la malla tiene un agujero en esa zona; repárala o mueve el corte": "the cut does not close: the mesh has a hole there; repair it or move the cut",
  "ahí el corte toca otra parte del modelo; mueve o inclina el corte": "there the cut touches another part of the model; move or tilt the cut",
  "ese corte no separa la parte: sigue unida por otro lado; mueve o inclina el corte": "that cut does not free the part: it is still attached elsewhere; move or tilt the cut",
  "la franja se mete en otra parte del modelo; hazla más angosta o muévela": "the band runs into another part of the model; make it narrower or move it",
  // Mecanismos (A2)
  Mecanismo: "Mechanism",
  Eslabón: "Link",
  "Bola y copa: gira para todos lados (hombros, caderas, cuello).": "Ball and socket: turns every way (shoulders, hips, neck).",
  "Dobla hacia un solo lado, con pasador aparte o filamento de 1,75 mm (codos, rodillas).": "Bends one way only, with a separate pin or 1.75 mm filament (elbows, knees).",
  "Gira sobre su eje sin doblar (cintura, muñeca).": "Turns on its axis without bending (waist, wrist).",
  "Rótula chica para repetir en cadena (colas, tentáculos).": "Small ball joint to repeat in a chain (tails, tentacles).",
  "0 = la más grande que cabe. En la rótula es el diámetro de la bola; en la bisagra, el grosor de la lengüeta; en el giro, el del eje.":
    "0 = the largest that fits. For the ball joint it is the ball diameter; for the hinge, the tongue thickness; for the swivel, the shaft's.",
  "Hacia dónde dobla": "Bend direction",
  "Gira el eje de la bisagra alrededor de la franja: 0° dobla hacia adelante y atrás; 90°, hacia los lados.":
    "Turns the hinge axis around the band: 0° bends forward and back; 90°, sideways.",
  "Aplicar articulaciones": "Apply joints",
  "Arma las piezas: el cuerpo, cada parte que cuelga y los pasadores. Quedan en Piezas para verlas, ponerlas en placas y exportarlas.":
    "Builds the pieces: the body, each hanging part and the pins. They go to Pieces to view them, put them on plates and export them.",
  "El modelo ya está cortado en piezas. Al aplicar las articulaciones esas piezas se reemplazan por las nuevas.":
    "The model is already cut into pieces. Applying the joints replaces those pieces with the new ones.",
  "Aplicar y reemplazar": "Apply and replace",
  "Armando las articulaciones...": "Building the joints...",
  "Articulaciones listas: {n} piezas": "Joints ready: {n} pieces",
  // Mensajes del backend (mecanismos)
  "No hay articulaciones para aplicar": "There are no joints to apply",
  "Articulación {n}: {e}": "Joint {n}: {e}",
  "no cabe: la parte es muy delgada para ese mecanismo (cabe hasta {max} mm)": "it does not fit: the part is too thin for that mechanism (up to {max} mm fits)",
  "la franja es muy angosta para una bisagra: hazla de al menos {min} mm": "the band is too narrow for a hinge: make it at least {min} mm",
  "no se pudo armar el mecanismo: {message}": "the mechanism could not be built: {message}",
  "la malla no está cerrada (repárala antes)": "the mesh is not closed (repair it first)",
  "Parte {n}": "Part {n}",
  "Pasador {n}": "Pin {n}",
  // Cuánto dobla (A3)
  "Cuánto dobla": "How far it bends",
  Tope: "Stop",
  "Afinar para doblar hasta": "Taper to bend up to",
  "Afina en cono la parte que cuelga, junto a la bola, para que no choque antes. 0 = no afinar. Lo más que dobla una rótula lo decide su cuello (unos 35°).":
    "Tapers the hanging part into a cone next to the ball so it does not hit earlier. 0 = no taper. How far a ball joint can bend is set by its neck (about 35°).",
  "Solo hacia un lado (como una rodilla)": "One way only (like a knee)",
  "Hasta dónde dobla (0 = libre). Los bordes junto a la bisagra se cortan en cuña y chocan justo en ese ángulo. Si dobla para el lado equivocado, suma 180° en «Hacia dónde dobla».":
    "How far it bends (0 = free). The edges next to the hinge are cut into wedges that meet right at that angle. If it bends the wrong way, add 180° to “Bend direction”.",
  "El giro da la vuelta entera sobre su eje; no dobla.": "The swivel turns all the way around its axis; it does not bend.",
  "Medir cuánto dobla": "Measure how far it bends",
  "Midiendo cuánto dobla...": "Measuring how far it bends...",
  "No dobla.": "It does not bend.",
  "Dobla {a}° hacia un lado y {b}° hacia el otro.": "Bends {a}° one way and {b}° the other.",
  "Dobla {a}° hacia cualquier lado.": "Bends {a}° in any direction.",
  "Dobla entre {a}° y {b}° según el lado.": "Bends between {a}° and {b}° depending on the side.",
  // Probar el movimiento (A4)
  "Probar el movimiento": "Test the movement",
  "Mueve las piezas armadas en el visor para ver cómo doblan y si chocan.": "Move the built pieces in the viewport to see how they bend and whether they collide.",
  "Elige una articulación y gírala con la manija del visor. Lo que cuelga de ella se mueve con ella; si algo choca, se pone rojo.":
    "Pick a joint and turn it with the handle in the viewport. What hangs from it moves with it; anything that collides turns red.",
  "Nada choca.": "Nothing collides.",
  "Choca: {list}": "Collides: {list}",
  "{a} con {b}": "{a} with {b}",
  "Volver a como se armó": "Back to as built",
  "Terminar de probar": "Stop testing",
  "Las piezas cambiaron: vuelve a aplicar las articulaciones": "The pieces changed: apply the joints again",
  // Propuestas desde el esqueleto (A5)
  "Proponer desde el esqueleto": "Suggest from the skeleton",
  "Pone una franja en cada articulación del esqueleto: rótula en hombros y caderas, bisagra en codos y rodillas, eslabones en la cola. Las partes muy finas, como los dedos, quedan afuera. Después corrige lo que quieras.":
    "Places a band at each skeleton joint: ball joints at shoulders and hips, hinges at elbows and knees, links along the tail. Very thin parts, like fingers, are left out. Then adjust whatever you like.",
  "Poses del esqueleto:": "Skeleton poses:",
  "No encontré patas, brazos ni cola en el esqueleto.": "I found no legs, arms or tail in the skeleton.",
  "Buscando dónde van las articulaciones...": "Finding where the joints go...",
  "Propuse {n} articulaciones; {m} quedaron afuera (muy delgadas o no se pudieron cortar).": "Suggested {n} joints; {m} were left out (too thin or could not be cut).",
  "Propuse {n} articulaciones.": "Suggested {n} joints.",
  // Imprimir y armar (A6)
  "Guardar la hoja de armado": "Save the assembly sheet",
  "Hoja de armado": "Assembly sheet",
  "Hoja de armado guardada": "Assembly sheet saved",
  "Pasos": "Steps",
  "Cada pieza lleva un número. Arma en este orden; si una unión entra muy dura, lija un poco la bola o el eje.":
    "Each piece has a number. Assemble in this order; if a joint is too tight, sand the ball or the shaft a little.",
  "Las piezas van numeradas: «1 Cuerpo», «2 Parte»… Las copas de las rótulas salen a la placa con la boca hacia arriba.":
    "Pieces are numbered: “1 Body”, “2 Part”… Ball joint cups go on the plate with the mouth up.",
  "Pon la lengüeta de «{child}» entre las dos mejillas de «{parent}» y pasa «{pin}» por los agujeros (sirve también un trozo de filamento de 1,75 mm).":
    "Put the tongue of “{child}” between the two cheeks of “{parent}” and push “{pin}” through the holes (a piece of 1.75 mm filament also works).",
  "Pon la lengüeta de «{child}» entre las dos mejillas de «{parent}» y pasa un pasador por los agujeros.":
    "Put the tongue of “{child}” between the two cheeks of “{parent}” and push a pin through the holes.",
  "Empuja el eje de «{child}» en el agujero de «{parent}» hasta que la cabeza pase y quede girando.":
    "Push the shaft of “{child}” into the hole of “{parent}” until the head passes and it turns freely.",
  "Empuja la bola de «{child}» en la copa de «{parent}» hasta que entre con un clic.": "Push the ball of “{child}” into the cup of “{parent}” until it clicks in.",
  "{n} Cuerpo": "{n} Body",
  "{n} Parte": "{n} Part",
  "{n} Pasador": "{n} Pin",
  // Ya armada (A7)
  "Imprimir ya armada (en una sola pieza)": "Print already assembled (as one piece)",
  "Sale de la impresora armada y moviéndose, sin encajar nada: de pie, con holgura de al menos 0,4 mm, el pasador impreso dentro y los techos en punta. Lamínala sin soportes. Prueba antes el movimiento con piezas sueltas: ya armada no se mueve en pantalla.":
    "It comes off the printer assembled and moving, nothing to snap together: standing, with at least 0.4 mm clearance, the pin printed inside and pointed roofs. Slice it without supports. Test the movement with separate pieces first: once assembled it does not move on screen.",
  "Figura lista para imprimir ya armada: lamínala sin soportes": "Figure ready to print assembled: slice it without supports",
  "1 Figura armada": "1 Assembled figure",
  "la bola queda colgando de su cuello: al imprimir ya armada puede necesitar un soporte debajo": "the ball hangs from its neck: printed assembled it may need a support underneath",
};
