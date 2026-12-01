//! Mecanismos de las articulaciones (PLAN_ARTICULADOS A2) sobre un cuadrúpedo de cubitos de 1 mm
//! con patas de 12×12 mm.

use std::collections::HashMap;

use pinocchio_math::Vector3;
use pinocchio_mesh::Mesh;
use pinocchio_print3d::{bend_range, build_joint, build_joints, compute_volume, overlap_volume, Band, MechanismError, MechanismKind, MechanismParams, PoseChecker};

type Box3 = ([i32; 3], [i32; 3]);

fn voxels(solid: &[Box3]) -> Mesh {
    let inside = |b: &Box3, p: [i32; 3]| (0..3).all(|k| p[k] >= b.0[k] && p[k] < b.1[k]);
    let filled = |p: [i32; 3]| solid.iter().any(|b| inside(b, p));
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for b in solid {
        for k in 0..3 {
            lo[k] = lo[k].min(b.0[k]);
            hi[k] = hi[k].max(b.1[k]);
        }
    }
    let mut ids: HashMap<[i32; 3], usize> = HashMap::new();
    let mut pos = Vec::new();
    let mut idx = Vec::new();
    for x in lo[0]..hi[0] {
        for y in lo[1]..hi[1] {
            for z in lo[2]..hi[2] {
                let c = [x, y, z];
                if !filled(c) {
                    continue;
                }
                for axis in 0..3 {
                    for dir in [-1, 1] {
                        let mut n = c;
                        n[axis] += dir;
                        if filled(n) {
                            continue;
                        }
                        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut q = [0usize; 4];
                        for (k, (s1, s2)) in [(0, 0), (1, 0), (1, 1), (0, 1)].into_iter().enumerate() {
                            let mut p = c;
                            p[axis] += if dir > 0 { 1 } else { 0 };
                            p[a1] += s1;
                            p[a2] += s2;
                            q[k] = *ids.entry(p).or_insert_with(|| {
                                pos.push(Vector3::new(p[0] as f64, p[1] as f64, p[2] as f64));
                                pos.len() - 1
                            });
                        }
                        if dir > 0 {
                            idx.push([q[0], q[1], q[2]]);
                            idx.push([q[0], q[2], q[3]]);
                        } else {
                            idx.push([q[0], q[2], q[1]]);
                            idx.push([q[0], q[3], q[2]]);
                        }
                    }
                }
            }
        }
    }
    Mesh::from_triangles(&pos, &idx)
}

/// Cuerpo de 48×36×12 sobre patas de 12×12×18
fn quadruped() -> Mesh {
    voxels(&[
        ([0, 0, 18], [48, 36, 30]),
        ([0, 0, 0], [12, 12, 18]),
        ([36, 0, 0], [48, 12, 18]),
        ([0, 24, 0], [12, 36, 18]),
        ([36, 24, 0], [48, 36, 18]),
    ])
}

fn leg_band(width: f64) -> Band {
    Band { center: [6.0, 6.0, 9.0], normal: [0.0, 0.0, 1.0], width, pick: [0.0, 6.0, 9.0] }
}

fn params(kind: MechanismKind) -> MechanismParams {
    MechanismParams::new(kind)
}

/// Las dos piezas cerradas, sin pisarse en reposo
fn assert_fits(parent: &Mesh, child: &Mesh) {
    assert!(parent.is_closed(), "cuerpo abierto");
    assert!(child.is_closed(), "parte abierta");
    let overlap = overlap_volume(parent, child).expect("cruce");
    assert!(overlap < 1e-3, "se pisan {overlap} mm³");
}

#[test]
fn rotula_en_la_pata() {
    let mesh = quadruped();
    let built = build_joint(&mesh, &leg_band(4.0), &params(MechanismKind::Ball)).expect("rótula");
    assert_fits(&built.parent, &built.child);
    assert!(built.extras.is_empty());
    // Bola de casi 7 mm en una pata de 12
    assert!(built.size > 6.0 && built.size < 8.3, "bola {}", built.size);
    // El pie ganó la bola y el cuello; el cuerpo, la copa menos el hueco
    let foot = 12.0 * 12.0 * 7.0;
    assert!(compute_volume(&built.child) > foot + 100.0, "pie {}", compute_volume(&built.child));
}

#[test]
fn bisagra_en_la_pata() {
    let mesh = quadruped();
    let built = build_joint(&mesh, &leg_band(4.0), &params(MechanismKind::Hinge)).expect("bisagra");
    assert_fits(&built.parent, &built.child);
    assert_eq!(built.extras.len(), 1, "falta el pasador");
    let pin = &built.extras[0];
    assert!(pin.is_closed());
    // El pasador entra en los agujeros sin pisar nada
    assert!(overlap_volume(pin, &built.parent).unwrap() < 1e-3);
    assert!(overlap_volume(pin, &built.child).unwrap() < 1e-3);
}

#[test]
fn giro_en_la_pata() {
    let mesh = quadruped();
    let built = build_joint(&mesh, &leg_band(2.0), &params(MechanismKind::Swivel)).expect("giro");
    assert_fits(&built.parent, &built.child);
    assert!(built.size >= 2.0, "eje {}", built.size);
}

#[test]
fn eslabon_mas_chico_que_la_rotula() {
    let mesh = quadruped();
    let ball = build_joint(&mesh, &leg_band(4.0), &params(MechanismKind::Ball)).unwrap();
    let link = build_joint(&mesh, &leg_band(4.0), &params(MechanismKind::Link)).unwrap();
    assert!(link.size < ball.size);
    assert_fits(&link.parent, &link.child);
}

#[test]
fn medida_que_no_cabe() {
    let mesh = quadruped();
    let mut p = params(MechanismKind::Ball);
    p.size = 20.0;
    match build_joint(&mesh, &leg_band(4.0), &p).unwrap_err() {
        MechanismError::TooThin { max } => assert!(max > 7.0 && max < 9.0, "máximo {max}"),
        e => panic!("otro error: {e:?}"),
    }
}

#[test]
fn bisagra_en_franja_angosta() {
    let mesh = quadruped();
    assert!(matches!(build_joint(&mesh, &leg_band(1.0), &params(MechanismKind::Hinge)).unwrap_err(), MechanismError::BandTooNarrow { .. }));
}

#[test]
fn dos_articulaciones() {
    let mesh = quadruped();
    let other = Band { center: [42.0, 30.0, 9.0], normal: [0.0, 0.0, 1.0], width: 4.0, pick: [48.0, 30.0, 9.0] };
    let built = build_joints(&mesh, &[(leg_band(4.0), params(MechanismKind::Ball)), (other, params(MechanismKind::Hinge))]).expect("dos");
    assert_eq!(built.parts.len(), 3);
    assert_eq!(built.extras.len(), 1);
    assert!(built.parts.iter().all(|p| p.is_closed()));
    // El árbol: las dos patas cuelgan del cuerpo; el pasador es de la bisagra
    assert_eq!((built.joints[0].parent, built.joints[0].child), (0, 1));
    assert_eq!((built.joints[1].parent, built.joints[1].child), (0, 2));
    assert_eq!(built.joints[1].extras, vec![0]);

    // En reposo nada choca; la pata con rótula girada 90° se mete en el cuerpo
    let checker = PoseChecker::new(&built.parts).expect("revisor");
    let id = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
    assert!(checker.colliding(&[id; 3], &[]).unwrap().is_empty());
    let p = built.joints[0].pivot;
    // Giro de 90° sobre X alrededor del centro de la bola: (x, y, z) → (x, −(z − pz) + py, (y − py) + pz)
    let turned = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, p[1] + p[2], p[2] - p[1]];
    let hits = checker.colliding(&[id, turned, id], &[]).unwrap();
    assert!(hits.contains(&(0, 1)), "choques {hits:?}");
}

/// Exporta cortes a la mitad de cada mecanismo para mirarlos: `VER_MECANISMOS=dir cargo test -- --ignored`
#[test]
#[ignore]
fn exportar_para_ver() {
    use pinocchio_print3d::{slice_by_plane, Plane};
    let Ok(dir) = std::env::var("VER_MECANISMOS") else { return };
    let write = |name: &str, m: &Mesh| {
        let mut out = Vec::new();
        out.extend([0u8; 80]);
        out.extend((m.faces.len() as u32).to_le_bytes());
        for &e0 in &m.faces {
            let e1 = m.edges[e0].next;
            let e2 = m.edges[e1].next;
            out.extend([0u8; 12]);
            for e in [e0, e1, e2] {
                let p = m.vertices[m.edges[e].vertex].position;
                for c in [p.x(), p.y(), p.z()] {
                    out.extend((c as f32).to_le_bytes());
                }
            }
            out.extend([0u8; 2]);
        }
        std::fs::write(format!("{dir}/{name}.stl"), out).unwrap();
    };
    let mesh = quadruped();
    let stops = |p: &mut MechanismParams| {
        p.hinge_one_way = true;
        p.hinge_max_deg = 45.0;
    };
    type Edit<'a> = &'a dyn Fn(&mut MechanismParams);
    let cases: Vec<(&str, MechanismKind, f64, Edit)> = vec![
        ("Ball", MechanismKind::Ball, 4.0, &|_| {}),
        ("Hinge", MechanismKind::Hinge, 4.0, &|_| {}),
        ("Swivel", MechanismKind::Swivel, 2.0, &|_| {}),
        ("HingeStops", MechanismKind::Hinge, 4.0, &stops),
        ("BallBevel", MechanismKind::Ball, 2.0, &|p| p.bevel_deg = 60.0),
        ("BallPIP", MechanismKind::Ball, 4.0, &|p| {
            p.in_place = true;
            p.clearance = 0.4;
            p.print_up = Some([0.0, 0.0, 1.0]);
        }),
        ("HingePIP", MechanismKind::Hinge, 4.0, &|p| {
            p.in_place = true;
            p.clearance = 0.4;
            p.print_up = Some([0.0, 0.0, 1.0]);
        }),
    ];
    for (name, kind, w, edit) in cases {
        let mut p = params(kind);
        edit(&mut p);
        let built = build_joint(&mesh, &leg_band(w), &p).unwrap();
        let kind = name;
        // Corte por el medio; en la bisagra, por el plano donde dobla (YZ del modelo)
        let cut = if name.starts_with("Hinge") {
            Plane::new(Vector3::new(6.0, 6.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
        } else {
            Plane::new(Vector3::new(6.0, 6.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
        };
        let back = if name.starts_with("Hinge") {
            Plane::new(Vector3::new(14.0, 6.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
        } else {
            Plane::new(Vector3::new(6.0, 14.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
        };
        let half = |m: &Mesh| {
            let front = slice_by_plane(m, &cut).map(|(f, _)| f).unwrap_or_else(|_| m.clone());
            slice_by_plane(&front, &back).map(|(_, b)| b).unwrap_or(front)
        };
        write(&format!("{kind}_cuerpo"), &half(&built.parent));
        write(&format!("{kind}_parte"), &half(&built.child));
        for (i, x) in built.extras.iter().enumerate() {
            write(&format!("{kind}_extra{i}"), x);
        }
        let limits: Vec<String> = bend_range(&built).unwrap().iter().map(|l| format!("{}°→{:.0}°", l.azimuth_deg, l.max_deg)).collect();
        println!("{name}: {}", limits.join(" "));
    }
}

// ── Cuánto dobla (A3) ──

fn limits(kind: MechanismKind, width: f64, edit: impl Fn(&mut MechanismParams)) -> Vec<(f64, f64)> {
    let mut p = params(kind);
    edit(&mut p);
    let built = build_joint(&quadruped(), &leg_band(width), &p).expect("armar");
    assert_fits(&built.parent, &built.child);
    bend_range(&built).expect("medir").into_iter().map(|l| (l.azimuth_deg, l.max_deg)).collect()
}

#[test]
fn rotula_dobla_y_el_bisel_da_mas() {
    // Franja angosta: frenan los bordes de las partes antes que el cuello
    let plain = limits(MechanismKind::Ball, 2.0, |_| {});
    assert_eq!(plain.len(), 8);
    let min = plain.iter().map(|l| l.1).fold(f64::MAX, f64::min);
    assert!(min > 5.0 && min < 90.0, "sin bisel {plain:?}");
    let beveled = limits(MechanismKind::Ball, 2.0, |p| p.bevel_deg = 60.0);
    let min_b = beveled.iter().map(|l| l.1).fold(f64::MAX, f64::min);
    assert!(min_b > min + 10.0, "con bisel {min_b} vs {min}");
}

#[test]
fn bisagra_hacia_un_lado_con_tope() {
    let free = limits(MechanismKind::Hinge, 4.0, |_| {});
    assert_eq!(free.len(), 2);
    let stopped = limits(MechanismKind::Hinge, 4.0, |p| {
        p.hinge_one_way = true;
        p.hinge_max_deg = 45.0;
        p.bevel_deg = 90.0;
    });
    // Hacia el lado permitido (−90°) frena cerca de 45°; hacia el otro casi no se mueve
    let (allowed, back) = (stopped[0].1, stopped[1].1);
    assert!(allowed > 35.0 && allowed < 50.0, "permitido {allowed} (libre {free:?})");
    assert!(back < 10.0, "al revés {back}");
}

#[test]
fn giro_no_dobla() {
    assert!(limits(MechanismKind::Swivel, 2.0, |_| {}).is_empty());
}

// ── Ya armado (A7) ──

fn in_place(kind: MechanismKind, up: [f64; 3]) -> MechanismParams {
    let mut p = params(kind);
    p.in_place = true;
    p.clearance = 0.4;
    p.print_up = Some(up);
    p
}

#[test]
fn rotula_ya_armada() {
    let mesh = quadruped();
    // De pie: la pata abajo, la bola sobre su cuello y la copa con techo en punta
    let standing = build_joint(&mesh, &leg_band(4.0), &in_place(MechanismKind::Ball, [0.0, 0.0, 1.0])).expect("de pie");
    assert_fits(&standing.parent, &standing.child);
    assert!(standing.notes.is_empty(), "{:?}", standing.notes);
    // El techo en punta agranda el hueco: el cuerpo pesa menos que con la copa redonda
    let mut round = params(MechanismKind::Ball);
    round.clearance = 0.4;
    let plain = build_joint(&mesh, &leg_band(4.0), &round).unwrap();
    assert!(compute_volume(&standing.parent) < compute_volume(&plain.parent) - 1.0);
    // Al revés la bola cuelga de su cuello: avisa
    let upside = build_joint(&mesh, &leg_band(4.0), &in_place(MechanismKind::Ball, [0.0, 0.0, -1.0])).expect("al revés");
    assert!(!upside.notes.is_empty());
}

#[test]
fn bisagra_ya_armada() {
    let mesh = quadruped();
    let built = build_joint(&mesh, &leg_band(4.0), &in_place(MechanismKind::Hinge, [0.0, 0.0, 1.0])).expect("bisagra");
    // El pasador va impreso en el cuerpo: sin piezas sueltas, y la lengüeta no lo toca
    assert!(built.extras.is_empty());
    assert_fits(&built.parent, &built.child);
    // Dobla como la de pasador aparte
    let range = bend_range(&built).unwrap();
    assert!(range.iter().all(|l| l.max_deg > 20.0), "{range:?}");
}

#[test]
fn giro_ya_armado() {
    let mesh = quadruped();
    let built = build_joint(&mesh, &leg_band(2.0), &in_place(MechanismKind::Swivel, [0.0, 0.0, 1.0])).expect("giro");
    assert_fits(&built.parent, &built.child);
}
