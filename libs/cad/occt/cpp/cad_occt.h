// Puente C ↔ OpenCASCADE para cad-occt.
//
// Convenciones:
// - Toda función que crea una forma devuelve un CadShape* nuevo (liberar con
//   cad_shape_free) o NULL si falló; el motivo queda en cad_last_error().
// - Las funciones nunca dejan escapar excepciones de C++.
// - Índices de caras/aristas: 0-based, en el orden de TopExp::MapShapes (estable
//   para una misma forma, NO entre recálculos: por eso el modelo guarda referencias
//   geométricas y las resuelve contra estos índices).
#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct CadShape CadShape;

// Último error del hilo actual ("" si no hubo).
const char* cad_last_error(void);
// 1 si el puente se compiló con OpenCASCADE, 0 si es el stub.
int32_t cad_available(void);
// Versión de OCCT ("" en el stub).
const char* cad_occt_version(void);

void cad_shape_free(CadShape* s);
CadShape* cad_shape_clone(const CadShape* s);
// Copia propia (topología y geometría, sin la triangulación): para otro hilo.
CadShape* cad_shape_deep_copy(const CadShape* s);
// 0 nulo, 1 compound, 2 compsolid, 3 solid, 4 shell, 5 face, 6 wire, 7 edge, 8 vertex.
int32_t cad_shape_kind(const CadShape* s);
int32_t cad_shape_is_valid(const CadShape* s);

// ---------------------------------------------------------------------------
// Curvas de perfil
//
// Una curva se codifica como (tipo, cantidad de doubles, doubles):
//   0 línea   : x0 y0 z0  x1 y1 z1
//   1 arco    : inicio(3) punto medio(3) fin(3)
//   2 círculo : centro(3) normal(3) radio
//   3 spline  : n puntos de paso (3n doubles), interpolada
// Un lazo es una secuencia de curvas encadenadas; `loop_sizes` dice cuántas curvas
// tiene cada lazo.
// ---------------------------------------------------------------------------

// Cara plana: el primer lazo es el borde exterior y los demás, agujeros.
CadShape* cad_make_face(const int32_t* kinds, const int32_t* counts, const double* data,
                        const int32_t* loop_sizes, int32_t n_loops);
// Alambre (abierto o cerrado) de un solo lazo: trayectorias de barrido, loft.
CadShape* cad_make_wire(const int32_t* kinds, const int32_t* counts, const double* data,
                        int32_t n_curves);

// ---------------------------------------------------------------------------
// Primitivas. `ax` = origen(3) + dirección Z(3) + dirección X(3).
// ---------------------------------------------------------------------------
CadShape* cad_make_box(const double* ax, double dx, double dy, double dz);
CadShape* cad_make_cylinder(const double* ax, double radius, double height);
CadShape* cad_make_cone(const double* ax, double r1, double r2, double height);
CadShape* cad_make_sphere(const double* center, double radius);
CadShape* cad_make_torus(const double* ax, double r1, double r2);

// ---------------------------------------------------------------------------
// Operaciones
// ---------------------------------------------------------------------------
CadShape* cad_prism(const CadShape* profile, double dx, double dy, double dz);
// Eje: origen(3) + dirección(3). Ángulo en radianes.
CadShape* cad_revol(const CadShape* profile, const double* axis, double angle);
// Barrido de un perfil (cara o alambre) a lo largo de un alambre.
CadShape* cad_pipe(const CadShape* profile, const CadShape* spine);
// Loft entre alambres cerrados.
CadShape* cad_loft(const CadShape* const* wires, int32_t n, int32_t solid, int32_t ruled);

// op: 0 unión, 1 resta (a − b), 2 intersección.
CadShape* cad_boolean(const CadShape* a, const CadShape* b, int32_t op);
// Unión de muchas formas a la vez (patrones): más rápido y robusto que en cadena.
CadShape* cad_fuse_many(const CadShape* const* shapes, int32_t n);
CadShape* cad_compound(const CadShape* const* shapes, int32_t n);

/** Redondeo; con `radius2` distinto, variable del comienzo al final de cada arista */
CadShape* cad_fillet(const CadShape* s, const int32_t* edges, int32_t n, double radius, double radius2);
/** Chaflán: `mode` 0 igual, 1 dos distancias (`second`), 2 distancia y ángulo en grados (`second`) */
CadShape* cad_chamfer(const CadShape* s, const int32_t* edges, int32_t n, double distance, double second, int32_t mode,
                      int32_t flip);
// Ahueca el sólido quitando las caras indicadas; grosor negativo = hacia adentro.
CadShape* cad_shell(const CadShape* s, const int32_t* faces, int32_t n, double thickness);
// Barrido con la orientación del perfil (0 sigue el camino, 1 Frenet, 2 fija); sin `solid`,
// cada alambre del perfil da una superficie.
CadShape* cad_pipe_ex(const CadShape* profile, const CadShape* spine, int32_t mode, int32_t solid);
// Barrido con torsión: el perfil gira `twist` radianes alrededor del camino, parejo con el largo.
CadShape* cad_pipe_twist(const CadShape* profile, const CadShape* spine, double twist, int32_t solid);
// Cáscara con otro espesor en algunas caras (`ov[i]` con `ov_thickness[i]`).
CadShape* cad_shell_faces(const CadShape* s, const int32_t* faces, int32_t n, double thickness, const int32_t* ov,
                          const double* ov_thickness, int32_t n_ov);
// Las aristas de las formas encadenadas en alambres (uno, o un compuesto de los que queden sueltos).
CadShape* cad_chain(const CadShape* const* shapes, int32_t n);
// Curvas proyectadas sobre `target` a lo largo de `direction`, encadenadas.
CadShape* cad_project_curves(const CadShape* curves, const CadShape* target, const double* direction);
// Curvas donde se cruzan dos formas (caras o piezas), encadenadas.
CadShape* cad_intersect_curves(const CadShape* a, const CadShape* b);
// Redondeo de cara entre las caras `fa` y `fb` con una bola de radio `r`: `side` 0 lo deduce,
// 1 canto convexo (saca material), 2 rincón cóncavo (agrega).
CadShape* cad_face_blend(const CadShape* s, const int32_t* fa, int32_t na, const int32_t* fb, int32_t nb, double r, int32_t side);
// Parche sobre la superficie de `face`: `n` lazos en (u, v) (el primero el de afuera, los demás
// agujeros), `sizes[k]` puntos cada uno; la normal como la de la cara.
CadShape* cad_face_patch(const CadShape* face, const double* uv, const int32_t* sizes, int32_t n);
// Parte las caras `faces` donde las cruza `tool` (un plano grande o curvas sobre ellas), sin separar el sólido.
CadShape* cad_split_faces(const CadShape* s, const int32_t* faces, int32_t n, const CadShape* tool);
// Parte las caras por su silueta vista desde `dir` (donde la normal es perpendicular a la mirada).
CadShape* cad_split_silhouette(const CadShape* s, const int32_t* faces, int32_t n, const double* dir);
// La cara extendida `distance` por todos sus lados (siguiendo su superficie).
CadShape* cad_extend_face(const CadShape* face, double distance);
// Transición con punta (vértice al comienzo o al final, nulos si no) y cerrada (vuelve a la primera).
CadShape* cad_loft_ex(const CadShape* const* wires, int32_t n, int32_t solid, int32_t ruled, const double* start, const double* end,
                      int32_t closed);
// Transición por las secciones a lo largo de una línea central, con una curva guía opcional (nula si no).
CadShape* cad_loft_pipe(const CadShape* const* wires, int32_t n, const CadShape* spine, const CadShape* guide, int32_t solid);
// Transición que sale y/o llega perpendicular a la sección de la punta (peso ≤ 0: libre).
CadShape* cad_loft_tangent(const CadShape* const* wires, int32_t n, double start_w, double end_w, int32_t solid);
/* Como cad_loft_tangent; con caras (compuesto, o NULL) en una punta, la tangente sigue esas caras */
CadShape* cad_loft_tangent_faces(const CadShape* const* wires, int32_t n, double start_w, double end_w, const CadShape* faces0,
                                 const CadShape* faces1, int32_t solid);
// Extiende las superficies por los bordes libres `edges`, `distance` más allá (cada cara por sus lados).
CadShape* cad_extend_surface(const CadShape* s, const int32_t* edges, int32_t n, double distance);
// Saca caras y cierra el hueco extendiendo las vecinas (BRepAlgoAPI_Defeaturing).
CadShape* cad_remove_faces(const CadShape* s, const int32_t* faces, int32_t n);
// Redondeo de radio variable por puntos: `law` = `np` pares (fracción 0..1 del largo, radio).
CadShape* cad_fillet_points(const CadShape* s, const int32_t* edges, int32_t n, const double* law, int32_t np);
// Ángulo de desmolde (rad) a las caras indicadas respecto de `dir`, con plano neutro.
CadShape* cad_draft(const CadShape* s, const int32_t* faces, int32_t n, const double* dir,
                    double angle, const double* neutral_origin, const double* neutral_normal);

// Matriz 3×4 por filas (rotación+escala | traslación).
CadShape* cad_transform(const CadShape* s, const double* m12);
CadShape* cad_mirror(const CadShape* s, const double* origin, const double* normal);
// Conserva la parte del lado al que apunta la normal del plano.
CadShape* cad_split_keep(const CadShape* s, const double* origin, const double* normal);

// Sólido a partir de una malla triangular (cosido). Sirve para mezclar escaneos con CAD.
CadShape* cad_from_mesh(const double* verts, int32_t n_verts, const int32_t* tris,
                        int32_t n_tris, double tolerance);

// ---------------------------------------------------------------------------
// Topología
// ---------------------------------------------------------------------------
int32_t cad_count_faces(const CadShape* s);
int32_t cad_count_edges(const CadShape* s);

typedef struct {
    // 0 plano, 1 cilindro, 2 cono, 3 esfera, 4 toro, 5 b-spline/bezier, 6 revolución,
    // 7 extrusión, 8 offset, 9 otra
    int32_t surface;
    double area;
    double center[3];  // centro de masa de la cara
    double normal[3];  // normal saliente en el punto de la cara más cercano al centro
    double point[3];   // ese punto (sobre la cara)
    double axis_origin[3];  // cilindro/cono/esfera/toro: eje (esfera: centro)
    double axis_dir[3];
    double radius;      // cilindro/esfera/toro (mayor)/cono (en el origen)
} CadFaceInfo;

typedef struct {
    // 0 recta, 1 círculo, 2 elipse, 3 b-spline/bezier, 4 otra
    int32_t curve;
    double length;
    double start[3];
    double end[3];
    double mid[3];
    double tangent[3];  // en el punto medio
    double center[3];   // círculos
    double axis[3];
    double radius;
    int32_t closed;
} CadEdgeInfo;

// Clase de cada cara sin medir áreas (barato aun con cientos de caras de forma libre): superficie
// (mismos códigos que CadFaceInfo), si la cara está invertida (hueco), y para planos origen y normal
// saliente, para cilindros/conos/toros el eje y el radio.
typedef struct {
    int32_t surface;
    int32_t reversed;
    double origin[3];
    double dir[3];
    double radius;
    double angle;  // conos: semiángulo (la generatriz con el eje); el radio crece como tan(ángulo) a lo largo de dir
} CadFaceClass;

int32_t cad_face_classes(const CadShape* s, CadFaceClass* out, int32_t n);
int32_t cad_face_info(const CadShape* s, int32_t index, CadFaceInfo* out);
int32_t cad_edge_info(const CadShape* s, int32_t index, CadEdgeInfo* out);
// Caras adyacentes a una arista (hasta 2); devuelve cuántas escribió.
int32_t cad_edge_faces(const CadShape* s, int32_t edge, int32_t* out2);

// Cara más cercana a `point`. Si `normal` no es NULL, solo considera caras cuya
// normal en el punto más cercano forme con ella un coseno ≥ `min_cos`.
// Devuelve el índice (o -1) y escribe la distancia en `dist`.
int32_t cad_closest_face(const CadShape* s, const double* point, const double* normal,
                         double min_cos, double* dist);
// Arista más cercana; con `dir`, solo aristas cuya tangente cumpla |cos| ≥ `min_cos`.
int32_t cad_closest_edge(const CadShape* s, const double* point, const double* dir,
                         double min_cos, double* dist);

// Distancia de un punto a una cara / arista concreta (−1 si falla).
double cad_face_distance(const CadShape* s, int32_t index, const double* point);
double cad_edge_distance(const CadShape* s, int32_t index, const double* point);
// 1 si `a` y `b` son la misma forma (TopoDS_Shape::IsSame).
int32_t cad_is_same(const CadShape* a, const CadShape* b);
// Las dos de arriba por lote (`kind` 0 caras, 1 aristas): out[i] = −1 si falla.
int32_t cad_sub_distances(const CadShape* s, int32_t kind, const int32_t* idx, int32_t n, const double* point, double* out);

// Sólidos de la forma (un sólido suelto, o los de un compuesto).
int32_t cad_count_solids(const CadShape* s);
// Para cada cara de `child` (que salió de `parent`), su índice en `parent` (−1 si no está).
int32_t cad_face_indices_in(const CadShape* parent, const CadShape* child, int32_t* out);
// Cara (kind 0), arista (1), vértice (2) o sólido (3) `index` de la forma, como forma propia.
CadShape* cad_sub_shape(const CadShape* s, int32_t kind, int32_t index);
int32_t cad_count_vertices(const CadShape* s);
// Coordenadas del vértice `index` (0 si no existe).
int32_t cad_vertex_point(const CadShape* s, int32_t index, double* out3);
// Vértice suelto en un punto.
CadShape* cad_make_vertex(const double* p);
// Distancia mínima entre dos formas y los puntos más cercanos de cada una (−1 si falla).
double cad_min_distance(const CadShape* a, const CadShape* b, double* pa, double* pb);

// STEP con varias piezas, cada una con su nombre (UTF-8) y color (r, g, b en 0..1
// por pieza; r < 0 = sin color).
int32_t cad_write_step_parts(const CadShape* const* shapes, const char* const* names, const double* colors,
                             int32_t n, uint8_t** out, size_t* len);

// STEP de ensamble con árbol: piezas (cada una una vez, en sus coordenadas, con nombre y color),
// ensambles (el 0 es la raíz) y componentes: en el ensamble `comp_parent[i]` va la pieza
// (`comp_kind` 0) o el subensamble (1) número `comp_ref[i]`, ubicado con la matriz 3×4 rígida
// `comp_matrix[12 i ..]` (por filas) y con su nombre.
int32_t cad_write_step_assembly(const CadShape* const* shapes, const char* const* names, const double* colors, int32_t n_parts,
                                const char* const* asm_names, int32_t n_asm, const int32_t* comp_parent, const int32_t* comp_kind,
                                const int32_t* comp_ref, const double* comp_matrix, const char* const* comp_names, int32_t n_comp,
                                uint8_t** out, size_t* len);

// Primer cruce de la semirrecta origen + t·dir (t > 0) con las caras de la forma; −1 si no hay.
double cad_ray_hit(const CadShape* s, const double* origin, const double* dir);
// Prisma de una cara plana hacia su normal, con las paredes inclinadas `angle` (rad;
// positivo = se angosta).
CadShape* cad_draft_prism(const CadShape* face, double height, double angle);
// Cara plana desplazada `distance` hacia afuera (negativo = hacia adentro), esquinas redondeadas.
CadShape* cad_offset_face(const CadShape* face, double distance);

// Hélice como alambre: eje (origen y dirección), radio, paso, vueltas; `left` = a izquierdas.
CadShape* cad_make_helix(const double* origin, const double* dir, double radius, double pitch, double turns,
                         int32_t left);
// Hélice por tramos (OCCT 8, TKHelix): n tramos de paso pitches[i] y turns[i]
// vueltas; el diámetro pasa de diams[i] a diams[i+1] (n+1 valores). Con OCCT
// anterior falla con un mensaje.
CadShape* cad_make_helix_parts(const double* origin, const double* dir, const double* xdir, const double* diams,
                               const double* pitches, const double* turns, int32_t n, int32_t left);
// Engrosa una cara (o un conjunto de caras) hasta un sólido de espesor `thickness`
// (hacia su normal; negativo = hacia atrás).
/** Macho roscado: núcleo de radio menor + filete ISO (60°) de `length` desde `origin` hacia `dir`;
 *  la cresta pasa por `origin + r·xdir` (la fase de la hélice) */
CadShape* cad_make_thread(const double* origin, const double* dir, const double* xdir, double r_minor, double r_major, double pitch,
                          double length, int32_t left, int32_t chamfer);
CadShape* cad_make_thread_trapezoid(const double* origin, const double* dir, const double* xdir, double r_minor, double r_major,
                                    double lead, int32_t starts, double hw_in, double hw_out, double length, int32_t left);
CadShape* cad_thicken(const CadShape* faces, double thickness);
// Copia de la forma desfasada `distance` sobre la normal de sus caras (de un sólido, su piel).
CadShape* cad_offset_shape(const CadShape* s, double distance);
/* Superficie que llena un borde cerrado de aristas (con `faces[i]` no nula,
   tangente a esa cara a lo largo de la arista i) y pasa por los puntos. */
CadShape* cad_fill(const CadShape* const* edges, const CadShape* const* faces, int32_t n, const double* points,
                   int32_t n_points);
// Superficie por una grilla de puntos (rows × cols, fila a fila) recortada por
// un borde cerrado de nb puntos: pasa por los puntos (tol <= 0) o a menos de tol.
CadShape* cad_grid_face(const double* grid, int32_t rows, int32_t cols, double tol, const double* boundary, int32_t nb);
/* Une superficies por sus bordes; con `solid`, cada concha cerrada se vuelve sólido. */
CadShape* cad_sew(const CadShape* const* shapes, int32_t n, double tolerance, int32_t solid);
/* Parte `s` con las herramientas (caras, superficies o sólidos): todos los pedazos. */
CadShape* cad_split_by(const CadShape* s, const CadShape* const* tools, int32_t n);

// `n` puntos a distancias iguales a lo largo de un alambre (o arista), con la
// tangente en cada uno: out_p y out_t tienen 3n valores.
int32_t cad_wire_sample(const CadShape* wire, int32_t n, double* out_p, double* out_t);

// Líneas de una vista (algoritmo exacto de líneas ocultas): `eye` apunta hacia quien
// mira y `xdir` es la derecha de la hoja. Salida en dobles: cantidad de líneas y, por
// línea, tipo (0 arista visible, 1 contorno visible, 2 arista oculta, 3 contorno oculto,
// 4 arista suave visible), cantidad de puntos y sus (x, y).
int32_t cad_hlr(const CadShape* s, const double* eye, const double* xdir, double deflection, uint8_t** out, size_t* len);

// Para cada recta (punto en `origins`, 3n valores; dirección `dir`, entera, sin
// sentido) out[i] = 1 si cruza alguna cara de la forma.
int32_t cad_lines_hit(const CadShape* s, const double* origins, int32_t n, const double* dir, uint8_t* out);

// Puntos de la arista `index` en fracciones de su parámetro (0 = inicio, 1 = fin).
int32_t cad_edge_points(const CadShape* s, int32_t index, const double* fractions, int32_t n, double* out);

// Superficie de la cara `index`: sus límites de parámetros en `bounds` (umin,
// umax, vmin, vmax) y, por cada par (u, v) de `uv`, 12 valores en `out`: punto,
// derivadas en u y en v, normal hacia afuera de la cara.
int32_t cad_face_eval(const CadShape* s, int32_t index, const double* uv, int32_t n, double* bounds, double* out);

// Puntos donde las aristas de la forma cruzan el plano (hasta `max`, 3 por
// punto); devuelve cuántos (−1 si falla).
int32_t cad_plane_hits(const CadShape* s, const double* origin, const double* normal, double* out, int32_t max);

// Curvas donde el plano corta la forma (compuesto de aristas).
CadShape* cad_section(const CadShape* s, const double* origin, const double* normal);

// Líneas visibles de la forma vista desde la normal del plano (aristas, contornos y
// aristas suaves), proyectadas sobre el plano (compuesto de aristas en 3D).
CadShape* cad_outline(const CadShape* s, const double* origin, const double* normal, const double* xdir);

// Las dos caras de cada arista (−1 si falta): out tiene 2 × cad_count_edges.
int32_t cad_edge_face_pairs(const CadShape* s, int32_t* out);

typedef struct {
    double volume;
    double area;
    double center[3];
    double bbox_min[3];
    double bbox_max[3];
    // Momentos principales de inercia respecto al centro de masa, con densidad 1
    // (mm⁵ si las medidas son mm), y sus ejes (3 × 3, uno por fila).
    double inertia[3];
    double axes[9];
} CadMassInfo;

int32_t cad_mass_info(const CadShape* s, CadMassInfo* out);
int32_t cad_bounds(const CadShape* s, double* out6);

// ---------------------------------------------------------------------------
// Teselado
// ---------------------------------------------------------------------------
typedef struct {
    double* positions;       // 3 por vértice
    double* normals;         // 3 por vértice
    uint32_t* triangles;     // 3 por triángulo
    int32_t* triangle_face;  // índice de cara por triángulo
    size_t n_vertices;
    size_t n_triangles;
    double* edge_points;     // polilíneas de aristas, 3 por punto
    size_t* edge_offsets;    // n_edges + 1 offsets (en puntos)
    size_t n_edges;          // = cad_count_edges
} CadMesh;

// deflexión lineal (mm) y angular (rad). Devuelve 1 si salió bien.
int32_t cad_tessellate(const CadShape* s, double linear, double angular, CadMesh* out);
void cad_mesh_free(CadMesh* m);

// ---------------------------------------------------------------------------
// Archivos. Los buffers devueltos se liberan con cad_bytes_free.
// ---------------------------------------------------------------------------
int32_t cad_write_step(const CadShape* s, uint8_t** out, size_t* len);
CadShape* cad_read_step(const uint8_t* data, size_t len);
// Nombre de cada sólido del STEP, uno por línea (en el orden de cad_count_solids).
int32_t cad_step_solid_names(const uint8_t* data, size_t len, uint8_t** out, size_t* out_len);
int32_t cad_write_brep(const CadShape* s, uint8_t** out, size_t* len);
CadShape* cad_read_brep(const uint8_t* data, size_t len);
// IGES desde un archivo (OCCT no lo lee de memoria). Cose las caras sueltas y arma los
// sólidos que cierren. info (5): sólidos, superficies abiertas, bordes abiertos, curvas
// sueltas, resolución del archivo en mm.
// names_out: nombre de cada sólido, uno por línea (se libera como los demás bytes; puede ser NULL)
CadShape* cad_read_iges(const char* path, double* info, uint8_t** names_out, size_t* names_len);
// IGES con varias piezas (nombre y color como en cad_write_step_parts), en mm.
// brep = 1: sólidos (tipos 186/514, CAD modernos); 0: caras sueltas (144, CNC y programas viejos).
int32_t cad_write_iges(const CadShape* const* shapes, const char* const* names, const double* colors, int32_t n,
                       int32_t brep, uint8_t** out, size_t* len);
// Aristas vistas desde arriba como rectas, círculos, arcos, elipses y B-splines (ver el .cpp).
int32_t cad_curves_2d(const CadShape* s, uint8_t** out, size_t* len);
void cad_bytes_free(uint8_t* p);

// ---------------------------------------------------------------------------
// Historia de la última operación del hilo (booleanas, unión múltiple,
// redondeo, chaflán, cáscara, desmolde, transformar, espejar, cortar). Entrada
// i: caras del resultado que salieron de la cara i de las entradas (contadas
// entrada por entrada, en el orden de TopExp) y, en redondeo/chaflán, después
// las caras que generó cada arista elegida. Se vacía al leerla.
// ---------------------------------------------------------------------------
typedef struct {
    int32_t* offsets;  // n + 1
    int32_t* faces;
    int32_t n;
} CadHistory;

int32_t cad_take_history(CadHistory* out);
void cad_history_free(CadHistory* h);

#ifdef __cplusplus
}
#endif
