//! Instructivo de armado: las páginas (SVG) de un cuadernillo como el de un set
//!
//! - **Portada**: el modelo armado, sus medidas y cuántas piezas lleva.
//! - **Piezas**: cada forma y color con su dibujo y cuántas son.
//! - **Pasos**: una página por paso, con el modelo hasta ahí; las piezas nuevas van a
//!   todo color y las ya puestas, apagadas. Al lado, las piezas que pide el paso.
//!
//! Los dibujos son en vista isométrica desde arriba y adelante (se ven el techo y las
//! caras `+X` y `+Z`). Se pinta celda por celda de atrás hacia adelante, solo las caras
//! a la vista, con línea donde cambia la pieza. Las pendientes se dibujan como su caja,
//! sin botones en la parte que baja.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use pinocchio_math::Real;
use serde::{Deserialize, Serialize};

use super::output::BuildStep;
use super::system::BrickSystem;
use super::types::{BrickColor, BrickKind, BrickModel, BrickPiece, BrickShape, CellPos};

/// Textos del cuadernillo (para poder traducirlos)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookletText {
    /// Título de la portada
    pub title: String,
    /// «Paso»
    pub step: String,
    /// «Piezas»
    pub parts: String,
    /// «piezas»
    pub pieces: String,
    /// «a medida» (pieza de la cáscara)
    pub custom: String,
}

impl Default for BookletText {
    fn default() -> Self {
        Self { title: "Modelo de ladrillos".into(), step: "Paso".into(), parts: "Piezas".into(), pieces: "piezas".into(), custom: "a medida".into() }
    }
}

/// Ajustes del cuadernillo
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BookletConfig {
    pub text: BookletText,
    /// Página en mm, ancho × alto (A4 apaisada)
    pub page: [Real; 2],
    /// Color de las piezas sin color elegido
    pub plain: BrickColor,
}

impl Default for BookletConfig {
    fn default() -> Self {
        Self { text: BookletText::default(), page: [297.0, 210.0], plain: [150, 170, 200] }
    }
}

/// Una celda a dibujar
#[derive(Clone, Copy)]
struct Cell {
    owner: u32,
    rgb: BrickColor,
    /// Lleva botón si su techo queda a la vista
    stud: bool,
    /// Ya estaba puesta: va apagada
    faded: bool,
}

const COS: Real = 0.866_025_4;

/// Punto del modelo (mm) al dibujo: X a la derecha-abajo, Z a la izquierda-abajo, Y arriba
fn iso(p: [Real; 3]) -> [Real; 2] {
    [(p[0] - p[2]) * COS, (p[0] + p[2]) * 0.5 - p[1]]
}

fn hex(c: [Real; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0].clamp(0.0, 255.0) as u8, c[1].clamp(0.0, 255.0) as u8, c[2].clamp(0.0, 255.0) as u8)
}

fn shade(c: BrickColor, k: Real, faded: bool) -> [Real; 3] {
    std::array::from_fn(|i| {
        let v = c[i] as Real * k;
        if faded { v + (255.0 - v) * 0.62 } else { v }
    })
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Caja del dibujo `[u0, v0, u1, v1]` de un grupo de celdas (con el alto de los botones)
fn bounds(cells: &HashMap<CellPos, Cell>, sys: &BrickSystem) -> [Real; 4] {
    let cs = sys.cell_size();
    let mut b = [Real::MAX, Real::MAX, Real::MIN, Real::MIN];
    for c in cells.keys() {
        for k in 0..8 {
            let p = [(c[0] + (k & 1)) as Real * cs[0], (c[1] + ((k >> 1) & 1)) as Real * cs[1] + if k & 2 != 0 { sys.stud_height } else { 0.0 }, (c[2] + ((k >> 2) & 1)) as Real * cs[2]];
            let [u, v] = iso(p);
            b = [b[0].min(u), b[1].min(v), b[2].max(u), b[3].max(v)];
        }
    }
    b
}

/// Dibuja las celdas en coordenadas del modelo ya proyectadas; `line` es el grosor de línea en esas unidades
fn draw(cells: &HashMap<CellPos, Cell>, sys: &BrickSystem, line: Real, out: &mut String) {
    let cs = sys.cell_size();
    let has = |c: CellPos| cells.contains_key(&c);
    let mut order: Vec<&CellPos> = cells.keys().collect();
    // de atrás hacia adelante; a igual fondo, primero lo de más arriba (para no tapar botones)
    order.sort_unstable_by_key(|c| (c[0] + c[1] + c[2], -c[1], c[0]));
    let corner = |c: &CellPos, d: [i32; 3]| iso([(c[0] + d[0]) as Real * cs[0], (c[1] + d[1]) as Real * cs[1], (c[2] + d[2]) as Real * cs[2]]);
    for c in order {
        let cell = cells[c];
        let dark = hex(shade(cell.rgb, 0.42, cell.faded));
        // (dirección de la cara, sus 4 esquinas en orden, brillo)
        let faces: [([i32; 3], [[i32; 3]; 4], Real); 3] = [
            ([0, 1, 0], [[0, 1, 0], [1, 1, 0], [1, 1, 1], [0, 1, 1]], 1.0),
            ([1, 0, 0], [[1, 0, 0], [1, 1, 0], [1, 1, 1], [1, 0, 1]], 0.8),
            ([0, 0, 1], [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]], 0.62),
        ];
        for (n, quad, k) in faces {
            let shown = |q: CellPos| !has([q[0] + n[0], q[1] + n[1], q[2] + n[2]]);
            if !shown(*c) {
                continue;
            }
            let pts = quad.map(|d| corner(c, d));
            let fill = hex(shade(cell.rgb, k, cell.faded));
            let _ = write!(
                out,
                "<path d=\"M{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}Z\" fill=\"{fill}\" stroke=\"{fill}\" stroke-width=\"{:.3}\"/>",
                pts[0][0],
                pts[0][1],
                pts[1][0],
                pts[1][1],
                pts[2][0],
                pts[2][1],
                pts[3][0],
                pts[3][1],
                line * 0.3
            );
            // línea en cada borde donde cambia la pieza o termina la cara
            let mut d = String::new();
            for e in 0..4 {
                let (a, b) = (quad[e], quad[(e + 1) % 4]);
                // el vecino del otro lado de este borde, dentro del plano de la cara
                let mut step = [0; 3];
                for i in 0..3 {
                    if n[i] == 0 && a[i] == b[i] {
                        step[i] = if a[i] == 1 { 1 } else { -1 };
                    }
                }
                let q = [c[0] + step[0], c[1] + step[1], c[2] + step[2]];
                let same = cells.get(&q).is_some_and(|o| o.owner == cell.owner) && shown(q);
                if !same {
                    let (p, r) = (corner(c, a), corner(c, b));
                    let _ = write!(d, "M{:.2} {:.2}L{:.2} {:.2}", p[0], p[1], r[0], r[1]);
                }
            }
            if !d.is_empty() {
                let _ = write!(out, "<path d=\"{d}\" fill=\"none\" stroke=\"{dark}\" stroke-width=\"{line:.3}\" stroke-linecap=\"round\"/>");
            }
        }
        // botón
        if cell.stud && !has([c[0], c[1] + 1, c[2]]) {
            let r = sys.stud_diameter * 0.5;
            let (rx, ry) = (r * 1.2247, r * 0.7071);
            let [u, v] = iso([(c[0] as Real + 0.5) * cs[0], (c[1] + 1) as Real * cs[1], (c[2] as Real + 0.5) * cs[2]]);
            let h = sys.stud_height;
            let side = hex(shade(cell.rgb, 0.72, cell.faded));
            let top = hex(shade(cell.rgb, 1.0, cell.faded));
            let _ = write!(
                out,
                "<path d=\"M{:.2} {:.2}v{:.2}a{rx:.2} {ry:.2} 0 0 0 {:.2} 0v{:.2}z\" fill=\"{side}\" stroke=\"{dark}\" stroke-width=\"{:.3}\"/><ellipse cx=\"{u:.2}\" cy=\"{:.2}\" rx=\"{rx:.2}\" ry=\"{ry:.2}\" fill=\"{top}\" stroke=\"{dark}\" stroke-width=\"{:.3}\"/>",
                u - rx,
                v - h,
                h,
                2.0 * rx,
                -h,
                line * 0.7,
                v - h,
                line * 0.7
            );
        }
    }
}

/// Dibuja las celdas ajustadas dentro de la caja `[x, y, w, h]` de la página; `frame` es la caja
/// del dibujo a encuadrar (la de las celdas si no se da) y `max_scale` el tope de aumento
fn fitted(cells: &HashMap<CellPos, Cell>, sys: &BrickSystem, area: [Real; 4], frame: Option<[Real; 4]>, max_scale: Real, out: &mut String) {
    if cells.is_empty() {
        return;
    }
    let b = frame.unwrap_or_else(|| bounds(cells, sys));
    let (bw, bh) = ((b[2] - b[0]).max(1e-6), (b[3] - b[1]).max(1e-6));
    let s = (area[2] / bw).min(area[3] / bh).min(max_scale);
    let tx = area[0] + (area[2] - bw * s) * 0.5 - b[0] * s;
    let ty = area[1] + (area[3] - bh * s) * 0.5 - b[1] * s;
    let _ = write!(out, "<g transform=\"translate({tx:.3} {ty:.3}) scale({s:.5})\">");
    draw(cells, sys, 0.22 / s, out);
    out.push_str("</g>");
}

/// Qué celdas del techo de una pieza llevan botón
fn has_stud(p: &BrickPiece, c: CellPos) -> bool {
    let [fx, fz] = p.footprint();
    match p.shape.kind {
        BrickKind::Tile => false,
        // solo la fila alta, la de donde baja la pendiente
        BrickKind::Slope => match p.turns % 4 {
            0 => c[0] == p.cell[0],
            2 => c[0] == p.cell[0] + fx as i32 - 1,
            3 => c[2] == p.cell[2],
            _ => c[2] == p.cell[2] + fz as i32 - 1,
        },
        _ => true,
    }
}

/// Las celdas de una pieza suelta, para dibujarla en las listas
fn shape_cells(shape: &BrickShape, rgb: BrickColor) -> HashMap<CellPos, Cell> {
    let p = BrickPiece { id: 1, shape: *shape, cell: [0, 0, 0], turns: 0, color: None, locked: false };
    p.cells().map(|c| (c, Cell { owner: 1, rgb, stud: has_stud(&p, c), faded: false })).collect()
}

fn text(out: &mut String, x: Real, y: Real, size: Real, weight: &str, anchor: &str, fill: &str, s: &str) {
    let _ = write!(out, "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"Helvetica, Arial, sans-serif\" font-size=\"{size:.2}\" font-weight=\"{weight}\" text-anchor=\"{anchor}\" fill=\"{fill}\">{}</text>", esc(s));
}

fn page_open(cfg: &BookletConfig) -> String {
    let [w, h] = cfg.page;
    format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>")
}

/// Una entrada de lista: forma (o pieza a medida), color y cuántas
struct Entry {
    shape: Option<BrickShape>,
    rgb: BrickColor,
    count: usize,
    label: String,
}

/// Las piezas `ids` agrupadas por forma y color, las más numerosas primero
fn entries(model: &BrickModel, ids: &HashSet<u32>, cfg: &BookletConfig) -> Vec<Entry> {
    let mut groups: BTreeMap<(BrickShape, BrickColor), usize> = BTreeMap::new();
    for p in model.interior.iter().filter(|p| ids.contains(&p.id)) {
        let s = p.shape;
        let shape = if s.kind == BrickKind::Slope { s } else { BrickShape { studs: [s.studs[0].min(s.studs[1]), s.studs[0].max(s.studs[1])], ..s } };
        *groups.entry((shape, p.color.unwrap_or(cfg.plain))).or_default() += 1;
    }
    let mut out: Vec<Entry> = groups
        .into_iter()
        .map(|((shape, rgb), count)| Entry { shape: Some(shape), rgb, count, label: if shape.plates == 2 || shape.plates > 3 { format!("{} ({} placas)", shape.label(), shape.plates) } else { shape.label() } })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count));
    for p in model.shell.iter().filter(|p| ids.contains(&p.id)) {
        out.push(Entry { shape: None, rgb: p.color.unwrap_or(cfg.plain), count: 1, label: format!("{} {}", cfg.text.custom, p.id) });
    }
    out
}

/// Dibuja entradas en una grilla dentro de `area`; devuelve cuántas cupieron
fn entry_grid(list: &[Entry], sys: &BrickSystem, area: [Real; 4], cols: usize, row_h: Real, out: &mut String) -> usize {
    let col_w = area[2] / cols as Real;
    let rows = (area[3] / row_h).floor().max(1.0) as usize;
    let n = list.len().min(cols * rows);
    for (i, e) in list[..n].iter().enumerate() {
        let (x, y) = (area[0] + (i % cols) as Real * col_w, area[1] + (i / cols) as Real * row_h);
        match &e.shape {
            Some(shape) => fitted(&shape_cells(shape, e.rgb), sys, [x + 1.0, y + 1.0, col_w - 2.0, row_h - 9.0], None, 0.75, out),
            None => {
                let _ = write!(out, "<rect x=\"{:.2}\" y=\"{:.2}\" width=\"10\" height=\"7\" rx=\"1.5\" fill=\"{}\" stroke=\"#444\" stroke-width=\"0.2\"/>", x + col_w * 0.5 - 5.0, y + (row_h - 9.0) * 0.5 - 2.5, hex(shade(e.rgb, 1.0, false)));
            }
        }
        text(out, x + col_w * 0.5, y + row_h - 4.6, 4.2, "bold", "middle", "#111111", &format!("×{}", e.count));
        text(out, x + col_w * 0.5, y + row_h - 1.2, 2.6, "normal", "middle", "#555555", &e.label);
    }
    n
}

/// Las páginas del cuadernillo, como SVG en mm: portada, piezas y un paso por página
pub fn booklet_pages(model: &BrickModel, steps: &[BuildStep], cfg: &BookletConfig) -> Vec<String> {
    let sys = &model.grid.system;
    let [w, h] = cfg.page;
    // todas las celdas con su pieza
    let mut all: HashMap<CellPos, Cell> = HashMap::new();
    for p in &model.interior {
        for c in p.cells() {
            all.insert(c, Cell { owner: p.id, rgb: p.color.unwrap_or(cfg.plain), stud: has_stud(p, c), faded: false });
        }
    }
    for p in &model.shell {
        for &c in &p.cells {
            all.entry(c).or_insert(Cell { owner: p.id, rgb: p.color.unwrap_or(cfg.plain), stud: false, faded: false });
        }
    }
    let total = model.interior.len() + model.shell.len();
    let frame = (!all.is_empty()).then(|| bounds(&all, sys));
    let mut pages = Vec::new();

    // ── Portada
    let mut s = page_open(cfg);
    text(&mut s, w * 0.5, 22.0, 11.0, "bold", "middle", "#111111", &cfg.text.title);
    fitted(&all, sys, [20.0, 30.0, w - 40.0, h - 58.0], frame, 3.0, &mut s);
    if let Some((lo, hi)) = all.keys().fold(None, |acc: Option<(CellPos, CellPos)>, c| Some(acc.map_or((*c, *c), |(l, u)| (std::array::from_fn(|i| l[i].min(c[i])), std::array::from_fn(|i| u[i].max(c[i])))))) {
        let cs = sys.cell_size();
        let mm: [Real; 3] = std::array::from_fn(|i| (hi[i] - lo[i] + 1) as Real * cs[i]);
        text(&mut s, w * 0.5, h - 14.0, 5.0, "normal", "middle", "#333333", &format!("{total} {} · {:.0} × {:.0} × {:.0} mm", cfg.text.pieces, mm[0], mm[2], mm[1]));
    }
    s.push_str("</svg>");
    pages.push(s);

    // ── Piezas
    let every: HashSet<u32> = model.interior.iter().map(|p| p.id).chain(model.shell.iter().map(|p| p.id)).collect();
    let list = entries(model, &every, cfg);
    let mut at = 0;
    while at < list.len() {
        let mut s = page_open(cfg);
        text(&mut s, 14.0, 16.0, 8.0, "bold", "start", "#111111", &cfg.text.parts);
        let n = entry_grid(&list[at..], sys, [12.0, 22.0, w - 24.0, h - 30.0], 6, 30.0, &mut s);
        s.push_str("</svg>");
        pages.push(s);
        at += n.max(1);
    }

    // ── Pasos
    let mut placed: HashSet<u32> = HashSet::new();
    let side = 62.0;
    for step in steps {
        let new: HashSet<u32> = step.pieces.iter().copied().collect();
        placed.extend(&new);
        let cells: HashMap<CellPos, Cell> = all.iter().filter(|(_, c)| placed.contains(&c.owner)).map(|(k, c)| (*k, Cell { faded: !new.contains(&c.owner), ..*c })).collect();
        let mut s = page_open(cfg);
        text(&mut s, 12.0, 18.0, 12.0, "bold", "start", "#111111", &format!("{} {}", cfg.text.step, step.number));
        text(&mut s, w - 12.0, 18.0, 4.2, "normal", "end", "#666666", &format!("{} / {}", step.number, steps.len()));
        // piezas del paso
        let _ = write!(s, "<rect x=\"10\" y=\"24\" width=\"{side}\" height=\"{:.2}\" rx=\"3\" fill=\"#f1f4f8\" stroke=\"#c5ccd6\" stroke-width=\"0.3\"/>", h - 46.0);
        let wanted = entries(model, &new, cfg);
        let shown = entry_grid(&wanted, sys, [11.0, 26.0, side - 2.0, h - 50.0], 2, 26.0, &mut s);
        if shown < wanted.len() {
            let rest: usize = wanted[shown..].iter().map(|e| e.count).sum();
            text(&mut s, 10.0 + side * 0.5, h - 24.5, 3.0, "normal", "middle", "#555555", &format!("+ {rest} {}", cfg.text.pieces));
        }
        fitted(&cells, sys, [side + 18.0, 26.0, w - side - 30.0, h - 52.0], frame, 3.0, &mut s);
        // avance
        let done = step.so_far as Real / total.max(1) as Real;
        let _ = write!(
            s,
            "<rect x=\"10\" y=\"{:.2}\" width=\"{:.2}\" height=\"2.4\" rx=\"1.2\" fill=\"#e3e7ee\"/><rect x=\"10\" y=\"{:.2}\" width=\"{:.2}\" height=\"2.4\" rx=\"1.2\" fill=\"#f08a24\"/>",
            h - 14.0,
            w - 20.0,
            h - 14.0,
            (w - 20.0) * done.clamp(0.0, 1.0)
        );
        text(&mut s, w - 10.0, h - 6.5, 3.2, "normal", "end", "#666666", &format!("{} / {total} {}", step.so_far, cfg.text.pieces));
        s.push_str("</svg>");
        pages.push(s);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::super::output::{StepConfig, build_steps};
    use super::super::types::BrickGrid;
    use super::*;

    fn model() -> BrickModel {
        let grid = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [4, 6, 2]);
        let piece = |id, shape, cell, color| BrickPiece { id, shape, cell, turns: 0, color, locked: false };
        let interior = vec![
            piece(1, BrickShape::block(2, 2, 3), [0, 0, 0], Some([200, 30, 30])),
            piece(2, BrickShape::block(2, 2, 3), [2, 0, 0], Some([200, 30, 30])),
            piece(3, BrickShape::block(4, 2, 1), [0, 3, 0], None),
            piece(4, BrickShape { kind: BrickKind::Slope, studs: [2, 2], plates: 3 }, [0, 4, 0], Some([30, 30, 200])),
        ];
        BrickModel { grid, interior, shell: Vec::new() }
    }

    #[test]
    fn booklet_has_cover_parts_and_steps() {
        let m = model();
        let steps = build_steps(&m, &[1, 2, 3, 4], &StepConfig { max_pieces: 2 });
        let pages = booklet_pages(&m, &steps, &BookletConfig { text: BookletText { title: "Torre <1> & más".into(), ..Default::default() }, ..Default::default() });
        assert_eq!(pages.len(), 2 + steps.len());
        assert!(pages.iter().all(|p| p.starts_with("<svg") && p.ends_with("</svg>")));
        assert!(pages[0].contains("Torre &lt;1&gt; &amp; más") && pages[0].contains("4 piezas · 32 × 16 × 22 mm"), "{}", &pages[0][..400]);
        // la lista junta las dos iguales
        assert!(pages[1].contains("×2") && pages[1].contains("ladrillo 2×2") && pages[1].contains("pendiente 2×2"));
        assert!(pages[2].contains("Paso 1") && pages.last().unwrap().contains("4 / 4 piezas"));
        // el primer paso no tiene nada apagado; el último sí
        let faded = hex(shade([200, 30, 30], 0.8, true));
        assert!(!pages[2].contains(&faded) && pages.last().unwrap().contains(&faded));
    }

    #[test]
    fn hidden_faces_are_not_drawn() {
        let sys = BrickSystem::standard();
        let mut cells = shape_cells(&BrickShape::block(2, 1, 1), [100, 100, 100]);
        let mut one = String::new();
        draw(&cells, &sys, 0.2, &mut one);
        // 2 techos, 1 cara +X, 2 caras +Z y 2 botones
        assert_eq!(one.matches("Z\" fill").count(), 5);
        assert_eq!(one.matches("<ellipse").count(), 2);
        // con algo encima se tapan el techo y el botón
        cells.insert([0, 1, 0], Cell { owner: 9, rgb: [0, 0, 0], stud: false, faded: false });
        let mut two = String::new();
        draw(&cells, &sys, 0.2, &mut two);
        assert_eq!(two.matches("<ellipse").count(), 1);
        // la pendiente solo lleva botones en la fila alta
        let slope = shape_cells(&BrickShape { kind: BrickKind::Slope, studs: [2, 1], plates: 3 }, [1, 2, 3]);
        assert_eq!(slope.values().filter(|c| c.stud).count(), 3);
    }
}
