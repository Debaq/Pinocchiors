//! Corte local (PLAN_ARTICULADOS A0): cortar una pata no toca las otras.
//!
//! Los modelos se arman con cubitos de 1 mm: la superficie sale cerrada y sin
//! fallas, y los volúmenes se saben de memoria.

use std::collections::HashMap;

use pinocchio_math::Vector3;
use pinocchio_mesh::Mesh;
use pinocchio_print3d::{compute_volume, local_cut, local_ring, LocalCutError, Plane};

type Box3 = ([i32; 3], [i32; 3]);

/// Superficie cerrada de la unión de cajas (con huecos: cajas que se restan)
fn voxels(solid: &[Box3], empty: &[Box3]) -> Mesh {
    let inside = |b: &Box3, p: [i32; 3]| (0..3).all(|k| p[k] >= b.0[k] && p[k] < b.1[k]);
    let filled = |p: [i32; 3]| solid.iter().any(|b| inside(b, p)) && !empty.iter().any(|b| inside(b, p));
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
    let mut vid = |p: [i32; 3], pos: &mut Vec<Vector3>| *ids.entry(p).or_insert_with(|| {
        pos.push(Vector3::new(p[0] as f64, p[1] as f64, p[2] as f64));
        pos.len() - 1
    });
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
                        // Cara del cubito en el lado `dir` del eje, mirando hacia afuera
                        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
                        let mut corner = |s1: i32, s2: i32| {
                            let mut p = c;
                            p[axis] += if dir > 0 { 1 } else { 0 };
                            p[a1] += s1;
                            p[a2] += s2;
                            vid(p, &mut pos)
                        };
                        let q = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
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

/// Dos mallas en una (piezas sueltas que se tocan o se meten una en otra)
fn join(a: &Mesh, b: &Mesh) -> Mesh {
    let tri = |m: &Mesh| -> Vec<[Vector3; 3]> {
        m.faces
            .iter()
            .map(|&e0| {
                let e1 = m.edges[e0].next;
                let e2 = m.edges[e1].next;
                [m.vertices[m.edges[e0].vertex].position, m.vertices[m.edges[e1].vertex].position, m.vertices[m.edges[e2].vertex].position]
            })
            .collect()
    };
    let mut pos = Vec::new();
    let mut idx = Vec::new();
    for t in tri(a).into_iter().chain(tri(b)) {
        let base = pos.len();
        pos.extend(t);
        idx.push([base, base + 1, base + 2]);
    }
    // Soldar vértices repetidos dentro de cada pieza
    let mut ids: HashMap<[i64; 3], usize> = HashMap::new();
    let mut wpos = Vec::new();
    let mut remap = Vec::new();
    for (i, p) in pos.iter().enumerate() {
        let shell = usize::from(i >= tri(a).len() * 3);
        let k = [(p.x() * 1000.0) as i64 * 2 + shell as i64, (p.y() * 1000.0) as i64, (p.z() * 1000.0) as i64];
        remap.push(*ids.entry(k).or_insert_with(|| {
            wpos.push(*p);
            wpos.len() - 1
        }));
    }
    let widx: Vec<[usize; 3]> = idx.iter().map(|t| [remap[t[0]], remap[t[1]], remap[t[2]]]).collect();
    Mesh::from_triangles(&wpos, &widx)
}

/// Cuerpo de 10×6×3 sobre cuatro patas de 2×2×4 y una cola de 3×2×1
fn quadruped() -> Mesh {
    voxels(
        &[
            ([0, 0, 4], [10, 6, 7]),
            ([0, 0, 0], [2, 2, 4]),
            ([8, 0, 0], [10, 2, 4]),
            ([0, 4, 0], [2, 6, 4]),
            ([8, 4, 0], [10, 6, 4]),
            ([10, 2, 5], [13, 4, 6]),
        ],
        &[],
    )
}

const QUAD_VOLUME: f64 = 10.0 * 6.0 * 3.0 + 4.0 * 16.0 + 6.0;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6 * b.max(1.0)
}

#[test]
fn corta_solo_la_pata_elegida() {
    let mesh = quadruped();
    assert!(close(compute_volume(&mesh), QUAD_VOLUME));
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let cut = local_cut(&mesh, &plane, Vector3::new(0.0, 1.0, 2.5)).expect("corte");
    // Abajo queda solo el pie de esa pata: 2×2×2,5
    assert!(close(compute_volume(&cut.back), 10.0), "pie: {}", compute_volume(&cut.back));
    assert!(close(compute_volume(&cut.front), QUAD_VOLUME - 10.0));
    assert!(cut.back.is_closed() && cut.front.is_closed());
    // Las otras patas siguen enteras hasta el suelo
    let lowest_front = cut.front.vertices.iter().map(|v| v.position.z()).fold(f64::MAX, f64::min);
    assert!(lowest_front < 0.5);
    // El anillo es el de la pata elegida
    assert!(close(cut.ring.area, 4.0));
    assert!((cut.ring.centroid[0] - 1.0).abs() < 1e-9 && (cut.ring.centroid[1] - 1.0).abs() < 1e-9);
    assert!(cut.ring.holes.is_empty());
}

#[test]
fn elige_la_pata_mas_cercana_al_punto() {
    let mesh = quadruped();
    let plane = Plane::new(Vector3::new(0.0, 0.0, 1.5), Vector3::new(0.0, 0.0, 1.0));
    // Punto un poco afuera de la pata de atrás a la derecha
    let cut = local_cut(&mesh, &plane, Vector3::new(10.3, 5.0, 1.5)).expect("corte");
    assert!(close(compute_volume(&cut.back), 6.0));
    assert!((cut.ring.centroid[0] - 9.0).abs() < 1e-9 && (cut.ring.centroid[1] - 5.0).abs() < 1e-9);
}

#[test]
fn plano_justo_sobre_vertices() {
    let mesh = quadruped();
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.0), Vector3::new(0.0, 0.0, 1.0));
    let cut = local_cut(&mesh, &plane, Vector3::new(1.0, 1.0, 2.0)).expect("corte");
    assert!(close(compute_volume(&cut.back), 8.0));
    assert!(close(compute_volume(&cut.front) + compute_volume(&cut.back), QUAD_VOLUME));
    assert!(cut.back.is_closed() && cut.front.is_closed());
}

#[test]
fn plano_inclinado() {
    let mesh = quadruped();
    let plane = Plane::new(Vector3::new(1.0, 1.0, 2.0), Vector3::new(0.3, 0.2, 1.0));
    let cut = local_cut(&mesh, &plane, Vector3::new(1.0, 1.0, 2.0)).expect("corte");
    let (f, b) = (compute_volume(&cut.front), compute_volume(&cut.back));
    assert!(close(f + b, QUAD_VOLUME), "{f} + {b}");
    // Ese plano pasa también por las patas de al lado, pero solo se corta una
    assert!(b > 4.0 && b < 12.0, "pie: {b}");
    assert!(cut.back.is_closed() && cut.front.is_closed());
}

#[test]
fn cola_con_corte_vertical() {
    let mesh = quadruped();
    let plane = Plane::new(Vector3::new(11.5, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    let cut = local_cut(&mesh, &plane, Vector3::new(11.5, 3.0, 6.0)).expect("corte");
    // La punta de la cola: 1,5×2×1
    assert!(close(compute_volume(&cut.front), 3.0));
}

#[test]
fn pata_hueca_con_su_hueco() {
    // Pata de 4×4 con una cavidad cerrada de 2×2 de z=1 a z=3
    let mesh = voxels(&[([0, 0, 4], [8, 8, 6]), ([0, 0, 0], [4, 4, 4]), ([5, 5, 0], [8, 8, 4])], &[([1, 1, 1], [3, 3, 3])]);
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let total = compute_volume(&mesh);
    let ring = local_ring(&mesh, &plane, Vector3::new(0.0, 2.0, 2.5)).expect("anillo");
    assert_eq!(ring.holes.len(), 1);
    assert!(close(ring.area, 16.0 - 4.0));
    let cut = local_cut(&mesh, &plane, Vector3::new(0.0, 2.0, 2.5)).expect("corte");
    // Pie: 4×4×2,5 menos la cavidad de 2×2×1,5
    assert!(close(compute_volume(&cut.back), 40.0 - 6.0), "pie: {}", compute_volume(&cut.back));
    assert!(close(compute_volume(&cut.front) + compute_volume(&cut.back), total));
    // La otra pata sigue entera
    assert!(cut.front.vertices.iter().any(|v| v.position.x() > 5.0 && v.position.z() < 0.5));
}

#[test]
fn punto_en_el_hueco_corta_la_pata_de_afuera() {
    let mesh = voxels(&[([0, 0, 4], [8, 8, 6]), ([0, 0, 0], [4, 4, 4])], &[([1, 1, 1], [3, 3, 3])]);
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let ring = local_ring(&mesh, &plane, Vector3::new(2.0, 2.0, 2.5)).expect("anillo");
    assert!(close(ring.area, 12.0));
}

#[test]
fn arco_no_se_separa() {
    // Base, dos pilares y un techo: cortar un pilar no suelta nada
    let mesh = voxels(&[([0, 0, 0], [6, 2, 1]), ([0, 0, 1], [1, 2, 4]), ([5, 0, 1], [6, 2, 4]), ([0, 0, 4], [6, 2, 5])], &[]);
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let err = local_cut(&mesh, &plane, Vector3::new(0.5, 1.0, 2.5)).unwrap_err();
    assert_eq!(err, LocalCutError::NotSeparated);
}

#[test]
fn partes_que_se_tocan_avisan() {
    // Una pata y otra pieza suelta metida en ella
    let leg = voxels(&[([0, 0, 0], [4, 4, 6])], &[]);
    let tail = voxels(&[([2, 1, 0], [7, 3, 4])], &[]);
    let mesh = join(&leg, &tail);
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let err = local_cut(&mesh, &plane, Vector3::new(0.0, 2.0, 2.5)).unwrap_err();
    assert_eq!(err, LocalCutError::RingsTouch);
}

#[test]
fn pieza_suelta_va_con_su_lado() {
    // Un "ojo" suelto dentro del cuerpo, debajo de la altura del corte pero lejos de la pata
    let body = quadruped();
    let eye = voxels(&[([8, 2, 1], [9, 3, 2])], &[]);
    let mesh = join(&body, &eye);
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let cut = local_cut(&mesh, &plane, Vector3::new(0.0, 1.0, 2.5)).expect("corte");
    // El pie cortado no se lleva el cubito: queda con el resto (está junto a las patas de atrás)
    assert!(close(compute_volume(&cut.back), 10.0));
}

#[test]
fn plano_que_no_toca_nada() {
    let mesh = quadruped();
    let plane = Plane::new(Vector3::new(0.0, 0.0, 50.0), Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(local_cut(&mesh, &plane, Vector3::zero()).unwrap_err(), LocalCutError::NoRing);
}

#[test]
fn malla_abierta_avisa() {
    // Sin la cara de abajo de una pata: el anillo igual cierra (el agujero no está en el corte),
    // pero si se quita una cara justo donde corta, no
    let mesh = quadruped();
    let plane = Plane::new(Vector3::new(0.0, 0.0, 2.5), Vector3::new(0.0, 0.0, 1.0));
    let tri = |m: &Mesh, f: usize| {
        let e0 = m.faces[f];
        let e1 = m.edges[e0].next;
        let e2 = m.edges[e1].next;
        [m.edges[e0].vertex, m.edges[e1].vertex, m.edges[e2].vertex]
    };
    let mut idx = Vec::new();
    let mut removed = false;
    for f in 0..mesh.faces.len() {
        let t = tri(&mesh, f);
        let zs: Vec<f64> = t.iter().map(|&i| mesh.vertices[i].position.z()).collect();
        let xs: Vec<f64> = t.iter().map(|&i| mesh.vertices[i].position.x()).collect();
        let crosses = zs.iter().any(|&z| z < 2.5) && zs.iter().any(|&z| z > 2.5);
        if !removed && crosses && xs.iter().all(|&x| x < 0.5) {
            removed = true;
            continue;
        }
        idx.push(t);
    }
    let pos: Vec<Vector3> = mesh.vertices.iter().map(|v| v.position).collect();
    let open = Mesh::from_triangles(&pos, &idx);
    assert_eq!(local_cut(&open, &plane, Vector3::new(0.0, 1.0, 2.5)).unwrap_err(), LocalCutError::OpenRing);
}

// ── Franja (A1) ──

use pinocchio_print3d::{band_at, band_cut, band_preview, straighten_band, suggest_band, Band};

#[test]
fn franja_en_la_pata() {
    let mesh = quadruped();
    let band = Band { center: [1.0, 1.0, 2.5], normal: [0.0, 0.0, 1.0], width: 1.0, pick: [0.0, 1.0, 2.5] };
    let preview = band_preview(&mesh, &band).expect("vista previa");
    assert!(close(preview.back.area, 4.0) && close(preview.front.area, 4.0));
    // Cabe un círculo de radio 1 en la pata de 2×2
    assert!((preview.inner_radius - 1.0).abs() < 0.02, "radio {}", preview.inner_radius);
    assert!((preview.inner_center[0] - 1.0).abs() < 0.05 && (preview.inner_center[2] - 2.5).abs() < 1e-9);

    let cut = band_cut(&mesh, &band).expect("corte");
    assert!(close(compute_volume(&cut.removed), 4.0));
    assert!(close(compute_volume(&cut.child), 8.0));
    assert!(close(compute_volume(&cut.parent), QUAD_VOLUME - 12.0));
    assert!(!cut.child_in_front);
    assert!(cut.parent.is_closed() && cut.child.is_closed() && cut.removed.is_closed());
}

#[test]
fn franja_propuesta_atraviesa_la_pata() {
    let mesh = quadruped();
    // Clic en el costado de la pata, mirando hacia −X
    let band = suggest_band(&mesh, Vector3::new(0.0, 1.0, 2.5), Vector3::new(-1.0, 0.0, 0.0)).expect("franja");
    assert!(band.normal[2].abs() > 0.99, "normal {:?}", band.normal);
    assert!((band.center[0] - 1.0).abs() < 0.05 && (band.center[1] - 1.0).abs() < 0.05, "centro {:?}", band.center);
    // Un tercio del grosor (2,26 mm de diámetro equivalente)
    assert!(band.width > 0.5 && band.width < 1.0, "ancho {}", band.width);
    band_cut(&mesh, &band).expect("se puede cortar");
}

#[test]
fn franja_propuesta_en_la_cola() {
    let mesh = quadruped();
    // Clic en el costado de la cola (y = 2 mira a −Y)
    let band = suggest_band(&mesh, Vector3::new(11.5, 2.0, 5.5), Vector3::new(0.0, -1.0, 0.0)).expect("franja");
    assert!(band.normal[0].abs() > 0.99, "normal {:?}", band.normal);
    let preview = band_preview(&mesh, &band).expect("vista previa");
    // La cola es de 2×1: cabe un círculo de radio 0,5
    assert!((preview.inner_radius - 0.5).abs() < 0.02, "radio {}", preview.inner_radius);
}

#[test]
fn franja_que_pisa_el_cuerpo_avisa() {
    let mesh = quadruped();
    // Ancho tan grande que el corte de arriba cae en el cuerpo: ahí el anillo es el del cuerpo entero
    let band = Band { center: [1.0, 1.0, 3.0], normal: [0.0, 0.0, 1.0], width: 3.0, pick: [0.0, 1.0, 3.0] };
    assert_eq!(band_cut(&mesh, &band).unwrap_err(), LocalCutError::BandLeaks);
    assert_eq!(band_preview(&mesh, &band).unwrap_err(), LocalCutError::BandLeaks);
}

#[test]
fn enderezar_una_franja_torcida() {
    let mesh = quadruped();
    // Franja inclinada 25° sobre la pata
    let t = 25f64.to_radians();
    let band = Band { center: [1.0, 1.0, 2.0], normal: [t.sin(), 0.0, t.cos()], width: 0.8, pick: [0.0, 1.0, 2.0] };
    let fixed = straighten_band(&mesh, &band).expect("enderezar");
    assert!(fixed.normal[2] > 0.99, "normal {:?}", fixed.normal);
    assert!((fixed.center[0] - 1.0).abs() < 0.05 && (fixed.center[1] - 1.0).abs() < 0.05);
    assert_eq!(fixed.width, 0.8);
}

#[test]
fn franja_en_un_hueso() {
    let mesh = quadruped();
    // El "hueso" de la pata baja por el medio: la franja se centra en la pata y mira a lo largo
    let band = band_at(&mesh, Vector3::new(1.0, 1.0, 2.5), Vector3::new(0.0, 0.0, -1.0)).expect("franja");
    assert!((band.center[0] - 1.0).abs() < 1e-9 && (band.center[1] - 1.0).abs() < 1e-9);
    assert!(band.normal[2] < -0.99);
    band_cut(&mesh, &band).expect("se puede cortar");
}
