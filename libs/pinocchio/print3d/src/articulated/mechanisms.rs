//! Mecanismos de las articulaciones (PLAN_ARTICULADOS A2)
//!
//! Se corta la franja (`band_cut`) y en el hueco se pone el mecanismo, armado
//! con sólidos simples y booleanas de mallas (manifold-rust):
//!
//! - **Rótula**: bola con cuello en la parte que cuelga; copa en el cuerpo con
//!   la boca un poco más chica que la bola, para que entre a presión y no se
//!   salga.
//! - **Bisagra**: lengüeta redondeada en la parte que cuelga, horquilla de dos
//!   mejillas en el cuerpo y un pasador que se imprime aparte (o filamento).
//! - **Giro**: eje con cabeza partida en la parte que cuelga, que entra a
//!   presión en un agujero con cámara del cuerpo y gira sin salirse.
//! - **Eslabón**: rótula chica, pensada para repetirse en cadena.
//!
//! Medidas en mm. Ejes locales: Z' va del cuerpo a la parte que cuelga, el
//! origen está en el plano del medio de la franja; la cara del cuerpo queda en
//! z' = −ancho/2 y la de la parte que cuelga en +ancho/2.

use manifold_rust::linalg::{Mat3x4, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{BooleanEngine, Error as MfError, MeshGL64};
use pinocchio_math::{Real, Vector3};
use pinocchio_mesh::Mesh;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::band::{band_cut, band_distance, band_preview, Band};
use super::local_cut::LocalCutError;
use crate::contact::plane_basis;

/// Tipo de mecanismo
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MechanismKind {
    Ball,
    Hinge,
    Swivel,
    Link,
}

/// Medidas de un mecanismo
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct MechanismParams {
    pub kind: MechanismKind,
    /// Medida principal (diámetro de la bola, del eje del giro o grosor de la lengüeta);
    /// 0 = la más grande que cabe con margen
    #[serde(default)]
    pub size: Real,
    /// Holgura entre piezas que se mueven (de la impresora y el material)
    pub clearance: Real,
    /// Pared mínima alrededor de huecos
    pub min_wall: Real,
    /// Bisagra: eje de giro (se usa su parte perpendicular a la franja); `None` = automático
    #[serde(default)]
    pub hinge_axis: Option<[Real; 3]>,
    /// «Dar más movimiento»: biselar en cono los bordes junto a la franja para doblar hasta este
    /// ángulo más (0 = sin bisel)
    #[serde(default)]
    pub bevel_deg: Real,
    /// Bisagra: dobla hacia un solo lado (un tope no la deja pasar de recta hacia el otro)
    #[serde(default)]
    pub hinge_one_way: bool,
    /// Bisagra: tope al doblar (grados; 0 = sin tope)
    #[serde(default)]
    pub hinge_max_deg: Real,
    /// Imprimir ya armado: las partes salen juntas, sin encajar (pasador impreso dentro, sin
    /// ranuras para ceder) y con techos en punta para no necesitar soportes adentro
    #[serde(default)]
    pub in_place: bool,
    /// Imprimiendo ya armado: hacia dónde queda arriba en la impresora (para los techos en punta)
    #[serde(default)]
    pub print_up: Option<[Real; 3]>,
}

impl MechanismParams {
    pub fn new(kind: MechanismKind) -> Self {
        Self { kind, size: 0.0, clearance: 0.3, min_wall: 1.6, hinge_axis: None, bevel_deg: 0.0, hinge_one_way: false, hinge_max_deg: 0.0, in_place: false, print_up: None }
    }
}

/// Por qué no se pudo poner un mecanismo
#[derive(Error, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum MechanismError {
    /// La franja no se puede cortar
    #[error("{issue}")]
    Cut { issue: LocalCutError },
    /// No cabe el mecanismo con esa medida (o la parte es muy delgada)
    #[error("no cabe: la parte es muy delgada para ese mecanismo (cabe hasta {max:.1} mm)")]
    TooThin { max: Real },
    /// La franja es muy angosta para la bisagra
    #[error("la franja es muy angosta para una bisagra: hazla de al menos {min:.1} mm")]
    BandTooNarrow { min: Real },
    /// Falló una booleana o el resultado quedó roto
    #[error("no se pudo armar el mecanismo: {message}")]
    Boolean { message: String },
}

impl From<LocalCutError> for MechanismError {
    fn from(issue: LocalCutError) -> Self {
        Self::Cut { issue }
    }
}

/// Resultado de poner un mecanismo en una franja
#[derive(Debug, Clone)]
pub struct JointBuild {
    /// El cuerpo con su parte del mecanismo
    pub parent: Mesh,
    /// La parte que cuelga con la suya
    pub child: Mesh,
    /// Piezas sueltas que se imprimen aparte (el pasador de la bisagra)
    pub extras: Vec<Mesh>,
    /// Medida principal que se usó (mm)
    pub size: Real,
    /// Tipo de mecanismo
    pub kind: MechanismKind,
    /// Centro de giro (centro de la bola, eje de la bisagra)
    pub pivot: [Real; 3],
    /// Dirección del cuerpo hacia la parte que cuelga
    pub axis: [Real; 3],
    /// Eje de la bisagra (X' local); en la rótula, una dirección de referencia para los lados
    pub side: [Real; 3],
    /// Hasta dónde mirar choques alrededor del centro de giro (mm)
    pub reach: Real,
    /// Avisos (por ejemplo, una rótula que al imprimir ya armada puede necesitar soporte)
    pub notes: Vec<String>,
}

const SEGMENTS: i32 = 48;

/// Pone el mecanismo en la franja
pub fn build_joint(mesh: &Mesh, band: &Band, params: &MechanismParams) -> Result<JointBuild, MechanismError> {
    let preview = band_preview(mesh, band)?;
    let cut = band_cut(mesh, band)?;
    let n = Vector3::new(band.normal[0], band.normal[1], band.normal[2]).try_normalize().unwrap_or(Vector3::new(0.0, 0.0, 1.0));
    let z = if cut.child_in_front { n } else { n * -1.0 };
    let origin = Vector3::new(preview.inner_center[0], preview.inner_center[1], preview.inner_center[2]);
    let (x, y) = frame_axes(z, params);
    let frame = Frame { origin, x, y, z };
    // Arriba de la impresora en los ejes locales (para los techos en punta al imprimir ya armado)
    let up = params.print_up.filter(|_| params.in_place).and_then(|u| Vector3::new(u[0], u[1], u[2]).try_normalize()).map(|u| [u.dot(&x), u.dot(&y), u.dot(&z)]);
    let ctx = Ctx { w: band.width, r_in: preview.inner_radius, c: params.clearance.max(0.0), wall: params.min_wall.max(0.4), in_place: params.in_place, up };

    let parent = to_manifold(&cut.parent)?;
    let child = to_manifold(&cut.child)?;
    let parts = match params.kind {
        MechanismKind::Ball => ball(&ctx, params.size, 0.85)?,
        MechanismKind::Link => ball(&ctx, params.size, 0.6)?,
        MechanismKind::Hinge => hinge(&ctx, params.size)?,
        MechanismKind::Swivel => swivel(&ctx, params.size)?,
    };
    let notes = parts.notes.clone();
    let place = |m: &Manifold| m.transform(&frame.matrix());
    let reach = 4.0 * ctx.r_in + ctx.w + 2.0;
    // Biseles y topes, antes del mecanismo para no comerse la copa ni el cuello
    // Bisagra con topes: la rebanada de la franja (un poco más gruesa, para que pegue bien) se reparte
    // entre las dos partes en cuñas
    let slab = if params.kind == MechanismKind::Hinge && (params.hinge_max_deg > 0.0 || params.hinge_one_way) {
        let thick = Band { width: band.width + 1.0, ..*band };
        let removed = band_cut(mesh, &thick).map(|c| c.removed).or_else(|_| band_cut(mesh, band).map(|c| c.removed))?;
        Some(to_manifold(&removed)?)
    } else {
        None
    };
    let (parent, child) = shape_for_bending(&ctx, &parts, params, parent, child, slab.as_ref(), &place)?;
    let mut p = parent;
    for add in &parts.parent_add {
        p = check(p.union_with_engine(&place(add), BooleanEngine::Auto))?;
    }
    for sub in &parts.parent_sub {
        p = check(p.difference_with_engine(&place(sub), BooleanEngine::Auto))?;
    }
    let mut ch = child;
    for add in &parts.child_add {
        ch = check(ch.union_with_engine(&place(add), BooleanEngine::Auto))?;
    }
    for sub in &parts.child_sub {
        ch = check(ch.difference_with_engine(&place(sub), BooleanEngine::Auto))?;
    }
    Ok(JointBuild {
        parent: single(&p, "el cuerpo")?,
        child: single(&ch, "la parte que cuelga")?,
        extras: parts.extras.iter().map(|m| from_manifold(&place(m))).collect(),
        size: parts.size,
        kind: params.kind,
        pivot: { let p = frame.origin + frame.z * parts.pivot_z; [p.x(), p.y(), p.z()] },
        axis: [frame.z.x(), frame.z.y(), frame.z.z()],
        side: [frame.x.x(), frame.x.y(), frame.x.z()],
        reach,
        notes,
    })
}

/// Hasta cuánto dobla una dirección: hacia dónde va la punta (ángulo alrededor de la franja,
/// 0 = hacia `side`) y el ángulo del primer choque
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BendLimit {
    pub azimuth_deg: Real,
    pub max_deg: Real,
}

/// Cuánto dobla una articulación ya armada: se gira la parte que cuelga sobre el centro de giro,
/// de a poco, hasta que choca con el cuerpo (cerca de la articulación). Rótula y eslabón: 8
/// direcciones; bisagra: hacia cada lado de su eje; giro: no dobla (lista vacía)
pub fn bend_range(built: &JointBuild) -> Result<Vec<BendLimit>, MechanismError> {
    let v = |a: [Real; 3]| Vector3::new(a[0], a[1], a[2]);
    let (pivot, z, x) = (v(built.pivot), v(built.axis), v(built.side));
    let y = z.cross(&x);
    let dirs: Vec<(Real, Vector3)> = match built.kind {
        MechanismKind::Swivel => return Ok(Vec::new()),
        // Girar sobre +X' lleva la punta hacia −Y' (−90°); sobre −X', hacia +Y' (90°)
        MechanismKind::Hinge => vec![(-90.0, x), (90.0, x * -1.0)],
        MechanismKind::Ball | MechanismKind::Link => (0..8)
            .map(|k| {
                let a = (k as Real * 45.0).to_radians();
                let d = x * a.cos() + y * a.sin();
                (k as Real * 45.0, z.cross(&d))
            })
            .collect(),
    };
    let clip = Manifold::sphere(built.reach, SEGMENTS).translate(Vec3::new(pivot.x(), pivot.y(), pivot.z()));
    let parent = check(to_manifold(&built.parent)?.intersection_with_engine(&clip, BooleanEngine::Auto))?;
    let child = check(to_manifold(&built.child)?.intersection_with_engine(&clip, BooleanEngine::Auto))?;
    // Chocan si se pisan más que un rastro numérico
    let tol = (1e-4 * built.size.powi(3)).max(1e-3);
    let hits = |axis: Vector3, deg: Real| -> Result<bool, MechanismError> {
        let moved = child.transform(&rotation_about(pivot, axis, deg));
        let both = check(parent.intersection_with_engine(&moved, BooleanEngine::Auto))?;
        Ok(!both.is_empty() && both.volume().abs() > tol)
    };
    let mut out = Vec::new();
    for (azimuth, axis) in dirs {
        let mut free = 0.0;
        let mut limit = 180.0;
        let mut step = 10.0;
        while free + step <= 180.0 {
            if hits(axis, free + step)? {
                limit = free + step;
                break;
            }
            free += step;
        }
        if limit < 180.0 {
            // Afinar entre lo último libre y el choque
            for _ in 0..5 {
                step /= 2.0;
                if hits(axis, free + step)? {
                    limit = free + step;
                } else {
                    free += step;
                }
            }
        }
        out.push(BendLimit { azimuth_deg: azimuth, max_deg: if limit >= 180.0 { 180.0 } else { free } });
    }
    Ok(out)
}

/// Giro de `deg` grados alrededor del eje `axis` que pasa por `pivot`
fn rotation_about(pivot: Vector3, axis: Vector3, deg: Real) -> Mat3x4 {
    let u = axis.normalize();
    let (s, c) = deg.to_radians().sin_cos();
    let k = 1.0 - c;
    let (x, y, z) = (u.x(), u.y(), u.z());
    let r = [
        [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
        [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
        [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
    ];
    let rp = |i: usize| r[i][0] * pivot.x() + r[i][1] * pivot.y() + r[i][2] * pivot.z();
    let t = Vec3::new(pivot.x() - rp(0), pivot.y() - rp(1), pivot.z() - rp(2));
    Mat3x4::from_cols(Vec3::new(r[0][0], r[1][0], r[2][0]), Vec3::new(r[0][1], r[1][1], r[2][1]), Vec3::new(r[0][2], r[1][2], r[2][2]), t)
}

/// Una articulación dentro del modelo armado: qué pieza cuelga de cuál y cómo gira
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JointLink {
    pub kind: MechanismKind,
    /// Índice (en `parts`) de la pieza de la que cuelga
    pub parent: usize,
    /// Índice (en `parts`) de la pieza que cuelga
    pub child: usize,
    pub pivot: [Real; 3],
    pub axis: [Real; 3],
    pub side: [Real; 3],
    /// Índices (en `extras`) de sus piezas sueltas (el pasador)
    pub extras: Vec<usize>,
    /// Medida principal y hasta dónde mirar choques (mm), para medir cuánto dobla después
    pub size: Real,
    pub reach: Real,
}

/// El modelo con todas sus articulaciones
#[derive(Debug, Clone)]
pub struct ArticulatedBuild {
    /// Piezas: la primera es el cuerpo; cada articulación agrega la que cuelga
    pub parts: Vec<Mesh>,
    /// Piezas sueltas que se imprimen aparte
    pub extras: Vec<Mesh>,
    /// Una por articulación, en el orden pedido (las madres antes que las hijas)
    pub joints: Vec<JointLink>,
    /// Avisos de cada articulación («Articulación N: …»)
    pub notes: Vec<String>,
}

/// Varias articulaciones sobre un modelo: cada franja se busca en la pieza donde cae (después de
/// cada corte el modelo ya son varias). Si una falla, cuál y por qué
pub fn build_joints(mesh: &Mesh, joints: &[(Band, MechanismParams)]) -> Result<ArticulatedBuild, (usize, MechanismError)> {
    let mut out = ArticulatedBuild { parts: vec![mesh.clone()], extras: Vec::new(), joints: Vec::new(), notes: Vec::new() };
    for (i, (band, params)) in joints.iter().enumerate() {
        // La pieza donde la franja se puede cortar; si ninguna, el error de la primera
        let mut first_err = None;
        let mut done = false;
        // Primero la pieza donde cae el punto marcado: el corte toma el anillo más cercano, y en
        // otra pieza (el cuerpo, cuando la pata ya se separó) cortaría una parte que no es
        let mut order: Vec<(usize, Real)> = (0..out.parts.len()).filter_map(|j| band_distance(&out.parts[j], band).map(|d| (j, d))).collect();
        order.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (j, _) in order {
            match build_joint(&out.parts[j], band, params) {
                Ok(built) => {
                    out.notes.extend(built.notes.iter().map(|n| format!("Articulación {}: {n}", i + 1)));
                    out.parts[j] = built.parent;
                    out.parts.push(built.child);
                    let first_extra = out.extras.len();
                    out.extras.extend(built.extras);
                    out.joints.push(JointLink {
                        kind: built.kind,
                        parent: j,
                        child: out.parts.len() - 1,
                        pivot: built.pivot,
                        axis: built.axis,
                        side: built.side,
                        extras: (first_extra..out.extras.len()).collect(),
                        size: built.size,
                        reach: built.reach,
                    });
                    done = true;
                    break;
                }
                Err(e) => {
                    // Una franja que no cruza esta pieza se busca en la siguiente
                    let skip = matches!(e, MechanismError::Cut { issue: LocalCutError::NoRing });
                    if !skip && first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        if !done {
            return Err((i, first_err.unwrap_or(MechanismError::Cut { issue: LocalCutError::NoRing })));
        }
    }
    Ok(out)
}

/// Revisa choques entre piezas en una pose: cada pieza con su transformación (matriz 3×4 por
/// columnas: ejes X, Y, Z y traslación). Las sólidas se arman una vez
pub struct PoseChecker {
    solids: Vec<Manifold>,
    /// Caja de cada pieza en reposo
    boxes: Vec<([Real; 3], [Real; 3])>,
    tol: Real,
}

impl PoseChecker {
    pub fn new(meshes: &[Mesh]) -> Result<Self, MechanismError> {
        let solids = meshes.iter().map(to_manifold).collect::<Result<Vec<_>, _>>()?;
        let boxes: Vec<([Real; 3], [Real; 3])> = meshes
            .iter()
            .map(|m| {
                let (mut lo, mut hi) = ([Real::MAX; 3], [Real::MIN; 3]);
                for v in &m.vertices {
                    let p = [v.position.x(), v.position.y(), v.position.z()];
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
                (lo, hi)
            })
            .collect();
        // Rastro numérico tolerado: proporcional a la pieza más chica
        let smallest = boxes.iter().map(|(lo, hi)| (0..3).map(|k| hi[k] - lo[k]).fold(Real::MAX, Real::min)).fold(Real::MAX, Real::min);
        let tol = (1e-4 * smallest.powi(3)).max(1e-3);
        Ok(Self { solids, boxes, tol })
    }

    /// Pares de piezas (de `pairs`, o todas si está vacío) que se pisan con esas transformaciones
    pub fn colliding(&self, transforms: &[[Real; 12]], pairs: &[(usize, usize)]) -> Result<Vec<(usize, usize)>, MechanismError> {
        let n = self.solids.len().min(transforms.len());
        let all: Vec<(usize, usize)> = if pairs.is_empty() { (0..n).flat_map(|a| (a + 1..n).map(move |b| (a, b))).collect() } else { pairs.to_vec() };
        let mat = |t: &[Real; 12]| Mat3x4::from_cols(Vec3::new(t[0], t[1], t[2]), Vec3::new(t[3], t[4], t[5]), Vec3::new(t[6], t[7], t[8]), Vec3::new(t[9], t[10], t[11]));
        // Caja de cada pieza movida (las 8 esquinas de la de reposo)
        let moved_box = |i: usize| {
            let (lo, hi) = self.boxes[i];
            let t = &transforms[i];
            let (mut a, mut b) = ([Real::MAX; 3], [Real::MIN; 3]);
            for c in 0..8 {
                let p = [if c & 1 == 0 { lo[0] } else { hi[0] }, if c & 2 == 0 { lo[1] } else { hi[1] }, if c & 4 == 0 { lo[2] } else { hi[2] }];
                for k in 0..3 {
                    let q = t[k] * p[0] + t[3 + k] * p[1] + t[6 + k] * p[2] + t[9 + k];
                    a[k] = a[k].min(q);
                    b[k] = b[k].max(q);
                }
            }
            (a, b)
        };
        let boxes: Vec<([Real; 3], [Real; 3])> = (0..n).map(moved_box).collect();
        let mut moved: Vec<Option<Manifold>> = vec![None; n];
        let mut out = Vec::new();
        for (a, b) in all {
            if a >= n || b >= n {
                continue;
            }
            let (ba, bb) = (boxes[a], boxes[b]);
            if (0..3).any(|k| ba.1[k] < bb.0[k] || bb.1[k] < ba.0[k]) {
                continue;
            }
            for i in [a, b] {
                if moved[i].is_none() {
                    moved[i] = Some(self.solids[i].transform(&mat(&transforms[i])));
                }
            }
            let both = check(moved[a].as_ref().unwrap().intersection_with_engine(moved[b].as_ref().unwrap(), BooleanEngine::Auto))?;
            if !both.is_empty() && both.volume().abs() > self.tol {
                out.push((a, b));
            }
        }
        Ok(out)
    }
}

/// Volumen donde dos piezas se pisan (0 si no se tocan): sirve para revisar choques
pub fn overlap_volume(a: &Mesh, b: &Mesh) -> Result<Real, MechanismError> {
    let both = check(to_manifold(a)?.intersection_with_engine(&to_manifold(b)?, BooleanEngine::Auto))?;
    Ok(if both.is_empty() { 0.0 } else { both.volume().abs() })
}

// ── Medidas y formas de cada mecanismo (en ejes locales) ──

struct Ctx {
    /// Ancho de la franja
    w: Real,
    /// Radio del círculo que cabe adentro
    r_in: Real,
    /// Holgura
    c: Real,
    /// Pared mínima
    wall: Real,
    /// Imprimir ya armado
    in_place: bool,
    /// Arriba de la impresora en ejes locales (solo imprimiendo ya armado)
    up: Option<[Real; 3]>,
}

#[derive(Default)]
struct Parts {
    parent_add: Vec<Manifold>,
    parent_sub: Vec<Manifold>,
    child_add: Vec<Manifold>,
    child_sub: Vec<Manifold>,
    extras: Vec<Manifold>,
    size: Real,
    /// Centro de giro sobre Z'
    pivot_z: Real,
    /// Rótula: ángulo del borde de la boca visto desde el centro y el mínimo que deja el cuello
    /// (grados desde Z'): la parte que cuelga se afina en cono entre esos dos
    mouth_deg: Real,
    neck_deg: Real,
    /// Bisagra: radio libre alrededor del eje (punta redonda + holgura) y medio ancho de la ranura
    /// entre las mejillas (lengüeta + holgura)
    hinge_clear_r: Real,
    hinge_slot: Real,
    /// Avisos para el usuario
    notes: Vec<String>,
}

/// Cuánto se mete cada sólido dentro de la pieza para quedar bien pegado
fn embed(ctx: &Ctx, size: Real) -> Real {
    (0.6 * size).max(2.0).min(ctx.r_in.max(1.0))
}

/// Cilindro a lo largo de Z' de `z0` a `z1`
fn cyl_z(r0: Real, r1: Real, z0: Real, z1: Real) -> Manifold {
    Manifold::cylinder(z1 - z0, r0, r1, SEGMENTS).translate(Vec3::new(0.0, 0.0, z0))
}

/// Cilindro a lo largo de X' centrado en (0, 0, z) de largo `len`
fn cyl_x(r: Real, len: Real, cx: Real, z: Real) -> Manifold {
    Manifold::cylinder_centered(len, r, r, SEGMENTS, true).rotate(0.0, 90.0, 0.0).translate(Vec3::new(cx, 0.0, z))
}

/// Caja de esquina `lo` a `hi`
fn boxed(lo: [Real; 3], hi: [Real; 3]) -> Manifold {
    Manifold::cube(Vec3::new(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]), false).translate(Vec3::new(lo[0], lo[1], lo[2]))
}

fn sphere_at(r: Real, z: Real) -> Manifold {
    Manifold::sphere(r, SEGMENTS).translate(Vec3::new(0.0, 0.0, z))
}

/// Biseles y topes de las partes junto a la articulación (dentro de una esfera alrededor del
/// centro de giro). Rótula: la parte que cuelga se afina en cono para doblar hasta `bevel_deg`
/// (el tope lo pone la boca de la copa). Bisagra: cuñas en las dos partes; donde se tocan las
/// cuñas está el tope de cada lado
fn shape_for_bending(
    ctx: &Ctx,
    parts: &Parts,
    params: &MechanismParams,
    parent: Manifold,
    child: Manifold,
    slab: Option<&Manifold>,
    place: &dyn Fn(&Manifold) -> Manifold,
) -> Result<(Manifold, Manifold), MechanismError> {
    let rb = 2.0 * ctx.r_in + ctx.w + 2.0;
    let around = Manifold::sphere(rb, SEGMENTS);
    let at = |m: Manifold| place(&m.translate(Vec3::new(0.0, 0.0, parts.pivot_z)));
    let cut = |m: Manifold, keep: Manifold| check(m.difference_with_engine(&at(around.difference(&keep)), BooleanEngine::Auto));
    match params.kind {
        MechanismKind::Ball | MechanismKind::Link if params.bevel_deg > 0.0 => {
            let alpha = (parts.mouth_deg - params.bevel_deg).clamp(parts.neck_deg + 1.0, 89.0).to_radians();
            Ok((parent, cut(child, Manifold::cylinder(rb, 0.0, rb * alpha.tan(), SEGMENTS))?))
        }
        MechanismKind::Hinge => {
            let Some(slab) = slab else { return Ok((parent, child)) };
            // Tope hacia el lado que dobla (+) y hacia el otro (−)
            let plus = if params.hinge_max_deg > 0.0 { params.hinge_max_deg } else { 120.0 };
            let minus = if params.hinge_one_way { 3.0 } else { plus };
            let (plus, minus) = (plus.clamp(5.0, 150.0), minus.clamp(3.0, 150.0));
            // Media cuña de la parte que cuelga: ancha, pero que al cuerpo le queden al menos 90°
            let half = 60f64.min((270.0 - plus - minus) / 2.0).max(20.0);
            let child_keep = wedge(&around, -half, half);
            let (a, b) = (half + plus, 360.0 - half - minus);
            let mid = (a + b) / 2.0;
            let parent_keep = wedge(&around, a, mid).union(&wedge(&around, mid, b));
            // Lo que se reparte no toca la punta redonda ni (el cuerpo) la ranura de la lengüeta
            let len = 4.0 * rb;
            let core = cyl_x(parts.hinge_clear_r, len, 0.0, 0.0);
            let slot = boxed([-parts.hinge_slot, -rb, -rb], [parts.hinge_slot, rb, rb]);
            let child_fill = check(slab.intersection_with_engine(&place(&child_keep.difference(&core)), BooleanEngine::Auto))?;
            let parent_fill = check(slab.intersection_with_engine(&place(&parent_keep.difference(&core).difference(&slot)), BooleanEngine::Auto))?;
            let parent = check(cut(parent, parent_keep)?.union_with_engine(&parent_fill, BooleanEngine::Auto))?;
            let child = check(cut(child, child_keep)?.union_with_engine(&child_fill, BooleanEngine::Auto))?;
            Ok((parent, child))
        }
        _ => Ok((parent, child)),
    }
}

/// Cuña alrededor de X' entre los ángulos `a` y `b` (grados, `b − a` ≤ 180), medidos desde +Z'
/// hacia −Y' (hacia donde lleva girar sobre +X')
fn wedge(around: &Manifold, a: Real, b: Real) -> Manifold {
    // Dirección en el plano Y'Z' a un ángulo φ
    let d = |phi: Real| {
        let r = phi.to_radians();
        Vec3::new(0.0, -r.sin(), r.cos())
    };
    around.trim_by_plane(d(a + 90.0), 0.0).trim_by_plane(d(b - 90.0), 0.0)
}

/// Rótula (y eslabón, con `auto` más chico)
fn ball(ctx: &Ctx, size: Real, auto: Real) -> Result<Parts, MechanismError> {
    let Ctx { w, r_in, c, wall, .. } = *ctx;
    // Bola + holgura + pared de la copa dentro del grosor de la parte
    let r_max = r_in - wall - c;
    let r = if size > 0.0 { size / 2.0 } else { auto * r_max };
    if r_max < 0.8 || r > r_max + 1e-9 {
        return Err(MechanismError::TooThin { max: 2.0 * r_max.max(0.0) });
    }
    let rc = r + c;
    let ro = rc + wall.min(r_in - rc).max(0.8);
    // La boca de la copa mide 0,92 de la bola: entra a presión y no se sale
    let mouth = 0.92 * r;
    let h = (rc * rc - mouth * mouth).max(0.0).sqrt();
    let gap = (2.0 * c).max(0.4);
    // La copa se hunde en el cuerpo (centro de la bola en su cara): el hueco de la franja queda libre
    // para doblar; si la franja es muy angosta, la bola baja más para que la boca no toque la otra parte
    let sc = (-w / 2.0).min(w / 2.0 - gap - h);
    let e = embed(ctx, 2.0 * r);
    // Copa: cilindro desde dentro del cuerpo hasta el centro y esfera, cortada en la boca
    let mut cup = sphere_at(ro, sc);
    if sc > -w / 2.0 - e + 1e-6 {
        cup = cup.union(&cyl_z(ro, ro, -w / 2.0 - e, sc));
    }
    let cup = cup.trim_by_plane(Vec3::new(0.0, 0.0, -1.0), -(sc + h));
    let mut cavity = sphere_at(rc, sc);
    let mut notes = Vec::new();
    if let Some(u) = ctx.up {
        if u[2] > 0.5 {
            // La parte que cuelga queda arriba: la bola cuelga de su cuello sobre el hueco de la copa
            notes.push("la bola queda colgando de su cuello: al imprimir ya armada puede necesitar un soporte debajo".to_string());
        } else {
            // Techo de la copa en punta (45°), sin pasar la pared de la copa
            let roof = teardrop_roof(rc, sc, u).intersection(&sphere_at((ro - 0.6).max(rc), sc));
            cavity = cavity.union(&roof);
        }
    }
    // Cuello más angosto que la boca, para que gire
    let rn = (0.45 * r).min(mouth - c - 0.2).max(0.4);
    let knob = sphere_at(r, sc).union(&cyl_z(rn, rn, sc, w / 2.0 + e));
    let edge = (mouth * mouth + h * h).sqrt();
    Ok(Parts {
        parent_add: vec![cup],
        parent_sub: vec![cavity],
        child_add: vec![knob],
        size: 2.0 * r,
        pivot_z: sc,
        mouth_deg: mouth.atan2(h).to_degrees(),
        neck_deg: (rn / edge).min(1.0).asin().to_degrees(),
        notes,
        ..Default::default()
    })
}

/// Bisagra con pasador aparte
fn hinge(ctx: &Ctx, size: Real) -> Result<Parts, MechanismError> {
    let Ctx { w, r_in, c, wall, .. } = *ctx;
    // Medio grosor de la lengüeta = radio de la punta redonda; tiene que girar dentro del hueco
    let rho_max = (w / 2.0 - c).min(0.45 * r_in);
    let rho = if size > 0.0 { size / 2.0 } else { rho_max };
    if rho_max < 0.8 || rho > rho_max + 1e-9 {
        if w / 2.0 - c < 0.8 || (size > 0.0 && size / 2.0 > w / 2.0 - c) {
            let need = 2.0 * (if size > 0.0 { size / 2.0 } else { 0.8 } + c);
            return Err(MechanismError::BandTooNarrow { min: need });
        }
        return Err(MechanismError::TooThin { max: 2.0 * rho_max.max(0.0) });
    }
    // Ancho a lo largo del eje: el rectángulo de la bisagra dentro del círculo, con algo de pared
    let reach = r_in - 0.5 * wall;
    let a = (reach * reach - rho * rho).max(0.0).sqrt();
    let tongue = a;
    let cheek = a / 2.0 - c;
    if cheek < 1.0 || tongue < 1.5 {
        return Err(MechanismError::TooThin { max: 2.0 * rho_max.max(0.0) });
    }
    let e = embed(ctx, 2.0 * rho);
    let pin = (0.875f64).min(0.45 * rho);
    let half_t = tongue / 2.0;
    let lug = boxed([-half_t, -rho, 0.0], [half_t, rho, w / 2.0 + e]).union(&cyl_x(rho, tongue, 0.0, 0.0));
    let mut fork: Option<Manifold> = None;
    for side in [-1.0, 1.0] {
        let (x0, x1) = (half_t + c, half_t + c + cheek);
        let (lo, hi) = if side > 0.0 { (x0, x1) } else { (-x1, -x0) };
        let one = boxed([lo, -rho, -w / 2.0 - e], [hi, rho, 0.0]).union(&cyl_x(rho, cheek, (lo + hi) / 2.0, 0.0));
        fork = Some(match fork {
            Some(f) => f.union(&one),
            None => one,
        });
    }
    let fork = fork.expect("dos mejillas");
    let span = 2.0 * (half_t + c + cheek);
    if ctx.in_place {
        // Ya armada: el pasador sale impreso de mejilla a mejilla y la lengüeta gira a su alrededor;
        // su agujero lleva techo en punta para no colgar sobre el pasador
        let pin = (0.45 * rho).min(rho - c - 0.8).max(0.5);
        let mut hole = cyl_x(pin + c, tongue + 0.2, 0.0, 0.0);
        if let Some(u) = ctx.up {
            hole = hole.union(&teardrop_hole_x(pin + c, tongue + 0.2, u).intersection(&cyl_x((rho - 0.5).max(pin + c), tongue + 0.2, 0.0, 0.0)));
        }
        return Ok(Parts {
            parent_add: vec![fork.union(&cyl_x(pin, span, 0.0, 0.0))],
            child_add: vec![lug],
            child_sub: vec![hole],
            size: 2.0 * rho,
            hinge_clear_r: rho + c,
            hinge_slot: half_t + c,
            ..Default::default()
        });
    }
    Ok(Parts {
        parent_add: vec![fork],
        parent_sub: vec![cyl_x(pin + 0.5 * c, span + 2.0, 0.0, 0.0)],
        child_add: vec![lug],
        child_sub: vec![cyl_x(pin + c, tongue + 0.2, 0.0, 0.0)],
        extras: vec![cyl_x(pin, span, 0.0, 0.0)],
        size: 2.0 * rho,
        hinge_clear_r: rho + c,
        hinge_slot: half_t + c,
        ..Default::default()
    })
}

/// Giro: eje con cabeza partida que entra a presión
fn swivel(ctx: &Ctx, size: Real) -> Result<Parts, MechanismError> {
    let Ctx { w, r_in, c, wall, .. } = *ctx;
    let lip_of = |rp: Real| (0.15 * rp).clamp(0.3, 0.6);
    let rp_max = r_in - wall - c - lip_of(r_in);
    let rp = if size > 0.0 { size / 2.0 } else { 0.6 * rp_max };
    if rp_max < 1.0 || rp > rp_max + 1e-9 || rp < 1.0 {
        return Err(MechanismError::TooThin { max: 2.0 * rp_max.max(0.0) });
    }
    let lip = lip_of(rp);
    let head = (0.8 * rp).max(1.2);
    let depth = (1.5 * rp).max(2.5) + head;
    let tip = -w / 2.0 - depth;
    let e = embed(ctx, 2.0 * rp);
    // Cabeza en cono para que entre, con el escalón que la retiene arriba
    let peg = cyl_z(rp, rp, tip + head, w / 2.0 + e).union(&cyl_z((rp - 0.2).max(0.5), rp + lip, tip, tip + head));
    // Ranura que parte la cabeza en dos para que ceda al entrar
    let slot_w = (0.35 * rp).max(0.6);
    let slot = boxed([-slot_w / 2.0, -(rp + lip + 1.0), tip - 1.0], [slot_w / 2.0, rp + lip + 1.0, tip + head + 1.2 * rp]);
    let hole = cyl_z(rp + c, rp + c, tip - c, -w / 2.0 + 1.0).union(&cyl_z(rp + lip + c, rp + lip + c, tip - c, tip + head + c));
    // Ya armado no hace falta que la cabeza ceda: sin ranura
    let child_sub = if ctx.in_place { Vec::new() } else { vec![slot] };
    Ok(Parts { parent_sub: vec![hole], child_add: vec![peg], child_sub, size: 2.0 * rp, ..Default::default() })
}

/// Techo en punta sobre una esfera hueca de radio `r` centrada en (0, 0, `z`): un cono a 45°
/// hacia `up` (ejes locales), tangente a la esfera, para imprimirla sin soportes adentro
fn teardrop_roof(r: Real, z: Real, up: [Real; 3]) -> Manifold {
    let u = Vector3::new(up[0], up[1], up[2]).normalize();
    let (a, b) = plane_basis(u);
    let c = Vector3::new(0.0, 0.0, z);
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let mut pts: Vec<Vec3> = (0..32)
        .map(|k| {
            let t = k as Real / 32.0 * std::f64::consts::TAU;
            let p = c + u * (r * h) + (a * t.cos() + b * t.sin()) * (r * h);
            Vec3::new(p.x(), p.y(), p.z())
        })
        .collect();
    let apex = c + u * (r * std::f64::consts::SQRT_2);
    pts.push(Vec3::new(apex.x(), apex.y(), apex.z()));
    Manifold::hull(&pts)
}

/// Agujero a lo largo de X' (radio `r`, largo `len`) con techo en punta hacia `up`: la punta va en
/// la parte de `up` perpendicular a X'. Si el agujero queda casi vertical, no hace falta
fn teardrop_hole_x(r: Real, len: Real, up: [Real; 3]) -> Manifold {
    let d = (up[1], up[2]);
    let n = (d.0 * d.0 + d.1 * d.1).sqrt();
    if n < 0.7 {
        return cyl_x(r, len, 0.0, 0.0);
    }
    let (dy, dz) = (d.0 / n, d.1 / n);
    let mut pts = Vec::new();
    for x in [-len / 2.0, len / 2.0] {
        for k in 0..32 {
            let t = k as Real / 32.0 * std::f64::consts::TAU;
            pts.push(Vec3::new(x, r * t.cos(), r * t.sin()));
        }
        pts.push(Vec3::new(x, dy * r * std::f64::consts::SQRT_2, dz * r * std::f64::consts::SQRT_2));
    }
    Manifold::hull(&pts)
}

// ── Ejes locales y conversiones ──

struct Frame {
    origin: Vector3,
    x: Vector3,
    y: Vector3,
    z: Vector3,
}

impl Frame {
    fn matrix(&self) -> Mat3x4 {
        let v = |p: Vector3| Vec3::new(p.x(), p.y(), p.z());
        Mat3x4::from_cols(v(self.x), v(self.y), v(self.z), v(self.origin))
    }
}

/// Eje de una bisagra para una franja: el automático (de lado a lado del modelo) girado `turn_deg`
/// alrededor de la dirección de la franja. Así la interfaz elige hacia dónde dobla con un ángulo
pub fn hinge_axis(band_normal: [Real; 3], turn_deg: Real) -> [Real; 3] {
    let z = Vector3::new(band_normal[0], band_normal[1], band_normal[2]).try_normalize().unwrap_or(Vector3::new(0.0, 0.0, 1.0));
    let (x, y) = frame_axes(z, &MechanismParams::new(MechanismKind::Hinge));
    let t = turn_deg.to_radians();
    let a = x * t.cos() + y * t.sin();
    [a.x(), a.y(), a.z()]
}

/// Ejes X' (el de la bisagra) e Y' perpendiculares a Z'
fn frame_axes(z: Vector3, params: &MechanismParams) -> (Vector3, Vector3) {
    let project = |a: Vector3| (a - z * a.dot(&z)).try_normalize().filter(|p| p.length() > 0.5);
    let wanted = params.hinge_axis.map(|a| Vector3::new(a[0], a[1], a[2])).and_then(project);
    // Automático: el eje X del modelo (de lado a lado), o Y si la franja mira hacia X
    let x = wanted.or_else(|| project(Vector3::new(1.0, 0.0, 0.0))).or_else(|| project(Vector3::new(0.0, 1.0, 0.0))).unwrap_or_else(|| plane_basis(z).0);
    let y = z.cross(&x).normalize();
    (x, y)
}

pub(super) fn check(m: Manifold) -> Result<Manifold, MechanismError> {
    match m.status() {
        MfError::NoError => Ok(m),
        e => Err(MechanismError::Boolean { message: format!("{e:?}") }),
    }
}

pub(super) fn to_manifold(mesh: &Mesh) -> Result<Manifold, MechanismError> {
    let mut tri_verts = Vec::with_capacity(mesh.faces.len() * 3);
    for &e0 in &mesh.faces {
        let e1 = mesh.edges[e0].next;
        let e2 = mesh.edges[e1].next;
        for e in [e0, e1, e2] {
            tri_verts.push(mesh.edges[e].vertex as u64);
        }
    }
    let gl = MeshGL64 { num_prop: 3, vert_properties: mesh.vertices.iter().flat_map(|v| [v.position.x(), v.position.y(), v.position.z()]).collect(), tri_verts, ..Default::default() };
    let strict = Manifold::from_mesh_gl64(&gl);
    if strict.status() == MfError::NoError {
        return Ok(strict);
    }
    let robust = Manifold::from_mesh_gl64_robust(&gl);
    match robust.status() {
        MfError::NoError => Ok(robust),
        MfError::NotClosed => Err(MechanismError::Boolean { message: "la malla no está cerrada (repárala antes)".into() }),
        e => Err(MechanismError::Boolean { message: format!("la malla no sirve para la booleana ({e:?})") }),
    }
}

pub(super) fn from_manifold(m: &Manifold) -> Mesh {
    let gl = m.get_mesh_gl64(0);
    let np = (gl.num_prop as usize).max(3);
    let v: Vec<Vector3> = gl.vert_properties.chunks(np).map(|c| Vector3::new(c[0], c[1], c[2])).collect();
    let t: Vec<[usize; 3]> = gl.tri_verts.chunks(3).map(|c| [c[0] as usize, c[1] as usize, c[2] as usize]).collect();
    Mesh::from_triangles(&v, &t)
}

/// La pieza tiene que quedar de una sola parte (sin contar astillas)
fn single(m: &Manifold, what: &str) -> Result<Mesh, MechanismError> {
    let mut pieces: Vec<(Real, Manifold)> = m.decompose().into_iter().map(|p| (p.volume().abs(), p)).collect();
    pieces.sort_by(|a, b| b.0.total_cmp(&a.0));
    let largest = pieces.first().map_or(0.0, |p| p.0);
    let real: Vec<&Manifold> = pieces.iter().filter(|p| p.0 > largest * 1e-4).map(|p| &p.1).collect();
    match real.len() {
        0 => Err(MechanismError::Boolean { message: format!("{what} quedó vacío") }),
        1 => Ok(from_manifold(real[0])),
        n => Err(MechanismError::Boolean { message: format!("{what} quedó partido en {n} pedazos") }),
    }
}
