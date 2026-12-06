//! Colores: de qué color va cada pieza del modelo armado
//!
//! La malla no guarda colores: llegan aparte en una [`SurfaceColors`] (la app la
//! arma desde el color por vértice o desde la textura ya horneada). Camino:
//!
//! 1. [`cell_colors`]: el color de la paleta que domina en cada celda de borde.
//! 2. [`color_shell`]: el color dominante de cada pieza de la cáscara y qué tan
//!    pura sale (1.0 = de un solo color).
//! 3. [`apply_colors`]: escribe los colores en el modelo.
//!
//! El interior no se ve: va de un solo color cualquiera.

use std::collections::{HashMap, VecDeque};

use pinocchio_math::Real;
use serde::{Deserialize, Serialize};

use super::shell::ShellPlan;
use super::types::{BrickColor, BrickGrid, BrickModel, CellPos, CellState};
use crate::error::{Print3dError, Result};

/// Fracción del volumen de una celda que ocupa en promedio un ladrillo del interior
/// (paredes, techo, tubos y botones; por dentro son huecos). Solo para estimar material.
pub const INTERIOR_FILL: Real = 0.35;

/// Tope de subdivisiones por lado de triángulo al muestrear
const MAX_SUBDIV: usize = 48;

// ═══════════════════════════════════════════════════════════════════════════
// FUENTE DE COLOR
// ═══════════════════════════════════════════════════════════════════════════

/// Cómo vienen los colores de la superficie
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceColorData {
    /// Un color por vértice (se mezcla dentro de cada triángulo)
    PerVertex(Vec<[u8; 3]>),
    /// Un color por triángulo
    PerTriangle(Vec<[u8; 3]>),
    /// Todo de un color
    Uniform([u8; 3]),
}

/// La superficie del modelo con su color
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SurfaceColors {
    positions: Vec<[Real; 3]>,
    triangles: Vec<[u32; 3]>,
    colors: SurfaceColorData,
}

impl SurfaceColors {
    /// Arma la fuente de color; falla si los tamaños no calzan o un índice se sale
    pub fn new(positions: Vec<[Real; 3]>, triangles: Vec<[u32; 3]>, colors: SurfaceColorData) -> Result<Self> {
        let bad = |m: &str| Err(Print3dError::InvalidConfig(format!("colores de superficie: {m}")));
        if triangles.iter().any(|t| t.iter().any(|&i| i as usize >= positions.len())) {
            return bad("índice de vértice fuera de rango");
        }
        match &colors {
            SurfaceColorData::PerVertex(c) if c.len() != positions.len() => return bad("hace falta un color por vértice"),
            SurfaceColorData::PerTriangle(c) if c.len() != triangles.len() => return bad("hace falta un color por triángulo"),
            _ => {}
        }
        Ok(Self { positions, triangles, colors })
    }

    /// Vértices
    pub fn positions(&self) -> &[[Real; 3]] {
        &self.positions
    }

    /// Triángulos
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Colores
    pub fn colors(&self) -> &SurfaceColorData {
        &self.colors
    }

    /// Recorre puntos de la superficie con su color y el área que representan.
    /// `step` es la separación aproximada entre puntos (mm); `only` filtra triángulos
    /// por su caja `(min, max)`.
    fn for_each_sample(&self, step: Real, only: impl Fn([Real; 3], [Real; 3]) -> bool, mut f: impl FnMut([Real; 3], [u8; 3], Real)) {
        let step = step.max(1e-6);
        for (ti, t) in self.triangles.iter().enumerate() {
            let p = [self.positions[t[0] as usize], self.positions[t[1] as usize], self.positions[t[2] as usize]];
            let mut lo = p[0];
            let mut hi = p[0];
            for q in &p[1..] {
                for a in 0..3 {
                    lo[a] = lo[a].min(q[a]);
                    hi[a] = hi[a].max(q[a]);
                }
            }
            if !only(lo, hi) {
                continue;
            }
            let e1 = sub(p[1], p[0]);
            let e2 = sub(p[2], p[0]);
            let n = cross(e1, e2);
            let area = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            if area <= 1e-14 {
                continue;
            }
            let longest = len(e1).max(len(e2)).max(len(sub(p[2], p[1])));
            let k = ((longest / step).ceil() as usize).clamp(1, MAX_SUBDIV);
            let (c0, c1, c2) = match &self.colors {
                SurfaceColorData::PerVertex(c) => (c[t[0] as usize], c[t[1] as usize], c[t[2] as usize]),
                SurfaceColorData::PerTriangle(c) => (c[ti], c[ti], c[ti]),
                SurfaceColorData::Uniform(c) => (*c, *c, *c),
            };
            let flat = c0 == c1 && c1 == c2;
            let w = area / (k * k) as Real;
            let kf = k as Real;
            let mut emit = |u: Real, v: Real| {
                let pt = [p[0][0] + u * e1[0] + v * e2[0], p[0][1] + u * e1[1] + v * e2[1], p[0][2] + u * e1[2] + v * e2[2]];
                let col = if flat { c0 } else { mix(c0, c1, c2, 1.0 - u - v, u, v) };
                f(pt, col, w);
            };
            for i in 0..k {
                for j in 0..(k - i) {
                    emit((i as Real + 1.0 / 3.0) / kf, (j as Real + 1.0 / 3.0) / kf);
                    if j + 1 < k - i {
                        emit((i as Real + 2.0 / 3.0) / kf, (j as Real + 2.0 / 3.0) / kf);
                    }
                }
            }
        }
    }

    /// Los colores de la superficie que cae dentro de la caja `lo..hi` (mm), con el
    /// área aproximada de cada uno (mm²). Los colores iguales se suman. Recorre todos
    /// los triángulos: para muchas celdas usa [`cell_colors`].
    pub fn sample_cell(&self, lo: [Real; 3], hi: [Real; 3]) -> Vec<([u8; 3], Real)> {
        let size = (0..3).map(|a| hi[a] - lo[a]).fold(Real::INFINITY, Real::min);
        let mut acc: HashMap<[u8; 3], Real> = HashMap::new();
        self.for_each_sample(
            size * 0.25,
            |tl, th| (0..3).all(|a| th[a] >= lo[a] && tl[a] <= hi[a]),
            |pt, col, w| {
                if (0..3).all(|a| pt[a] >= lo[a] && pt[a] <= hi[a]) {
                    *acc.entry(col).or_default() += w;
                }
            },
        );
        let mut v: Vec<_> = acc.into_iter().collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        v
    }
}

fn sub(a: [Real; 3], b: [Real; 3]) -> [Real; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [Real; 3], b: [Real; 3]) -> [Real; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len(a: [Real; 3]) -> Real {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

fn mix(c0: [u8; 3], c1: [u8; 3], c2: [u8; 3], w0: Real, w1: Real, w2: Real) -> [u8; 3] {
    let m = |a: usize| (c0[a] as Real * w0 + c1[a] as Real * w1 + c2[a] as Real * w2).round().clamp(0.0, 255.0) as u8;
    [m(0), m(1), m(2)]
}

// ═══════════════════════════════════════════════════════════════════════════
// PALETA
// ═══════════════════════════════════════════════════════════════════════════

/// Un color de la paleta
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PaletteColor {
    /// Nombre
    pub name: String,
    /// Color RGB
    pub rgb: [u8; 3],
}

/// Los colores con los que se puede imprimir
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrickPalette {
    /// Colores, en orden; los índices de este orden se usan en todo el módulo
    pub colors: Vec<PaletteColor>,
}

impl BrickPalette {
    /// Colores comunes de filamento
    pub fn basic() -> Self {
        let c = |name: &str, rgb: [u8; 3]| PaletteColor { name: name.to_string(), rgb };
        Self {
            colors: vec![
                c("blanco", [245, 245, 245]),
                c("negro", [25, 25, 25]),
                c("gris", [128, 128, 128]),
                c("rojo", [200, 30, 30]),
                c("azul", [30, 70, 190]),
                c("amarillo", [240, 210, 40]),
                c("verde", [40, 150, 60]),
                c("naranja", [240, 120, 20]),
                c("café", [110, 70, 40]),
                c("rosa", [240, 150, 180]),
                c("celeste", [120, 200, 240]),
                c("beige", [220, 200, 160]),
            ],
        }
    }

    /// Color de la paleta más parecido (distancia en Lab); el primero si hay empate.
    /// Con la paleta vacía devuelve 0.
    pub fn nearest(&self, rgb: [u8; 3]) -> usize {
        nearest_in(&self.lab(), srgb_to_lab(rgb))
    }

    fn lab(&self) -> Vec<[Real; 3]> {
        self.colors.iter().map(|c| srgb_to_lab(c.rgb)).collect()
    }
}

fn nearest_in(labs: &[[Real; 3]], target: [Real; 3]) -> usize {
    let mut best = (0, Real::INFINITY);
    for (i, l) in labs.iter().enumerate() {
        let d = (0..3).map(|a| (l[a] - target[a]).powi(2)).sum::<Real>();
        if d < best.1 {
            best = (i, d);
        }
    }
    best.0
}

/// sRGB (0–255) a CIE Lab (D65)
fn srgb_to_lab(rgb: [u8; 3]) -> [Real; 3] {
    let lin = |v: u8| {
        let c = v as Real / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let (r, g, b) = (lin(rgb[0]), lin(rgb[1]), lin(rgb[2]));
    let x = (0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / 0.95047;
    let y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b;
    let z = (0.0193339 * r + 0.119192 * g + 0.9503041 * b) / 1.08883;
    let f = |t: Real| if t > 216.0 / 24389.0 { t.cbrt() } else { (24389.0 / 27.0 * t + 16.0) / 116.0 };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

// ═══════════════════════════════════════════════════════════════════════════
// PINTADO A MANO
// ═══════════════════════════════════════════════════════════════════════════

/// Lo que el usuario pintó a mano (índices de la paleta)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorOverrides {
    /// Piezas pintadas por número: mandan sobre todo
    #[serde(default)]
    pub pieces: HashMap<u32, usize>,
    /// Celdas pintadas: mandan sobre la superficie
    #[serde(default, with = "cell_pairs")]
    pub cells: HashMap<CellPos, usize>,
}

/// `CellPos` no sirve de clave en JSON: se guarda como lista de pares
mod cell_pairs {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(m: &HashMap<CellPos, usize>, s: S) -> std::result::Result<S::Ok, S::Error> {
        let mut v: Vec<(CellPos, usize)> = m.iter().map(|(k, v)| (*k, *v)).collect();
        v.sort();
        v.serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<HashMap<CellPos, usize>, D::Error> {
        Ok(Vec::<(CellPos, usize)>::deserialize(d)?.into_iter().collect())
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// COLOR POR CELDA
// ═══════════════════════════════════════════════════════════════════════════

/// Color de la paleta que domina (por área) en cada celda de borde. Las celdas sin
/// superficie toman el de la celda de borde vecina más cercana con color.
pub fn cell_colors(grid: &BrickGrid, surface: &SurfaceColors, palette: &BrickPalette) -> HashMap<CellPos, usize> {
    cell_colors_with(grid, surface, palette, &ColorOverrides::default())
}

/// Como [`cell_colors`], pero las celdas pintadas a mano mandan sobre la superficie
pub fn cell_colors_with(grid: &BrickGrid, surface: &SurfaceColors, palette: &BrickPalette, overrides: &ColorOverrides) -> HashMap<CellPos, usize> {
    let n = palette.colors.len();
    let mut out: HashMap<CellPos, usize> = HashMap::new();
    if n == 0 {
        return out;
    }
    let labs = palette.lab();
    let size = grid.system.cell_size();
    let step = size.iter().cloned().fold(Real::INFINITY, Real::min) * 0.5;
    let mut cache: HashMap<[u8; 3], usize> = HashMap::new();
    let mut weights: HashMap<CellPos, Vec<Real>> = HashMap::new();
    surface.for_each_sample(
        step,
        |_, _| true,
        |pt, col, w| {
            let c: CellPos = std::array::from_fn(|a| {
                let t = (pt[a] - grid.origin[a]) / size[a];
                // la superficie sobre la cara máxima de la rejilla es de la última celda
                let last = grid.size[a] as Real;
                if t >= last && t - last < 1e-6 { grid.size[a] as i32 - 1 } else { t.floor() as i32 }
            });
            if grid.get(c) != CellState::Border {
                return;
            }
            let idx = *cache.entry(col).or_insert_with(|| nearest_in(&labs, srgb_to_lab(col)));
            weights.entry(c).or_insert_with(|| vec![0.0; n])[idx] += w;
        },
    );
    for (c, w) in weights {
        let mut best = (0, -1.0);
        for (i, &v) in w.iter().enumerate() {
            if v > best.1 {
                best = (i, v);
            }
        }
        out.insert(c, best.0);
    }
    for (&c, &i) in &overrides.cells {
        if grid.get(c) == CellState::Border && i < n {
            out.insert(c, i);
        }
    }
    propagate(grid, &mut out);
    out
}

/// Las celdas de borde sin color toman el de la vecina más cercana con color
fn propagate(grid: &BrickGrid, out: &mut HashMap<CellPos, usize>) {
    let mut seeds: Vec<CellPos> = out.keys().copied().collect();
    seeds.sort();
    let mut queue: VecDeque<CellPos> = seeds.into();
    while let Some(c) = queue.pop_front() {
        let color = out[&c];
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let nb = [c[0] + dx, c[1] + dy, c[2] + dz];
                    if grid.get(nb) == CellState::Border && !out.contains_key(&nb) {
                        out.insert(nb, color);
                        queue.push_back(nb);
                    }
                }
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// COLOR POR PIEZA
// ═══════════════════════════════════════════════════════════════════════════

/// Color elegido para una pieza de la cáscara
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PieceColor {
    /// Número de la pieza
    pub id: u32,
    /// Índice en la paleta
    pub color: usize,
    /// Fracción de sus celdas que tiene ese color (1.0 = un solo color; baja = el
    /// corte no siguió el color)
    pub purity: Real,
}

/// El color dominante de las celdas de cada pieza de la cáscara
pub fn color_shell(plan: &ShellPlan, cells: &HashMap<CellPos, usize>, palette: &BrickPalette) -> Vec<PieceColor> {
    color_shell_with(plan, cells, palette, &ColorOverrides::default())
}

/// Como [`color_shell`], pero las piezas pintadas a mano mandan sobre todo (pureza 1.0)
pub fn color_shell_with(plan: &ShellPlan, cells: &HashMap<CellPos, usize>, palette: &BrickPalette, overrides: &ColorOverrides) -> Vec<PieceColor> {
    plan.pieces
        .iter()
        .map(|p| {
            if let Some(&c) = overrides.pieces.get(&p.id).filter(|&&c| c < palette.colors.len()) {
                return PieceColor { id: p.id, color: c, purity: 1.0 };
            }
            let mut count: HashMap<usize, usize> = HashMap::new();
            for c in &p.cells {
                if let Some(&i) = cells.get(c) {
                    *count.entry(i).or_default() += 1;
                }
            }
            let best = count.iter().map(|(&i, &k)| (i, k)).max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0))).unwrap_or((0, 0));
            let purity = if p.cells.is_empty() { 0.0 } else { best.1 as Real / p.cells.len() as Real };
            PieceColor { id: p.id, color: best.0, purity }
        })
        .collect()
}

/// Escribe los colores en el modelo: cada pieza de la cáscara el suyo y todo el interior
/// de `interior`. No pisa las piezas fijadas que ya traen color.
pub fn apply_colors(model: &mut BrickModel, colors: &[PieceColor], palette: &BrickPalette, interior: [u8; 3]) {
    apply_colors_with(model, colors, palette, interior, &ColorOverrides::default());
}

/// Como [`apply_colors`], pero las piezas pintadas a mano se escriben siempre,
/// aunque estén fijadas
pub fn apply_colors_with(model: &mut BrickModel, colors: &[PieceColor], palette: &BrickPalette, interior: [u8; 3], overrides: &ColorOverrides) {
    let by_id: HashMap<u32, usize> = colors.iter().map(|c| (c.id, c.color)).collect();
    let rgb = |i: usize| palette.colors.get(i).map(|c| c.rgb);
    for p in &mut model.shell {
        if let Some(&i) = overrides.pieces.get(&p.id) {
            if let Some(c) = rgb(i) {
                p.color = Some(c);
                continue;
            }
        }
        if p.locked && p.color.is_some() {
            continue;
        }
        if let Some(c) = by_id.get(&p.id).and_then(|&i| rgb(i)) {
            p.color = Some(c);
        }
    }
    for p in &mut model.interior {
        if let Some(c) = overrides.pieces.get(&p.id).and_then(|&i| rgb(i)) {
            p.color = Some(c);
        } else if !(p.locked && p.color.is_some()) {
            p.color = Some(interior);
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// RESUMEN
// ═══════════════════════════════════════════════════════════════════════════

/// Cuánto material lleva un color
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ColorUsage {
    /// Índice en la paleta; `None` si el color no es de la paleta (o la pieza no tiene)
    pub color: Option<usize>,
    /// Nombre
    pub name: String,
    /// Color RGB
    pub rgb: [u8; 3],
    /// Piezas de este color
    pub pieces: usize,
    /// Volumen de material (mm³). El del interior se estima: celdas × volumen de celda
    /// × [`INTERIOR_FILL`]
    pub volume_mm3: Real,
}

/// Piezas y volumen por color, en el orden de la paleta y al final los que no son de ella
pub fn color_usage(model: &BrickModel, palette: &BrickPalette) -> Vec<ColorUsage> {
    let s = model.grid.system.cell_size();
    let cell_volume = s[0] * s[1] * s[2];
    let mut acc: HashMap<Option<BrickColor>, (usize, Real)> = HashMap::new();
    for p in &model.interior {
        let e = acc.entry(p.color).or_default();
        e.0 += 1;
        e.1 += p.cells().count() as Real * cell_volume * INTERIOR_FILL;
    }
    for p in &model.shell {
        let e = acc.entry(p.color).or_default();
        e.0 += 1;
        e.1 += p.mesh.volume().abs();
    }
    let mut out = Vec::new();
    for (i, pc) in palette.colors.iter().enumerate() {
        if let Some((pieces, volume_mm3)) = acc.remove(&Some(pc.rgb)) {
            out.push(ColorUsage { color: Some(i), name: pc.name.clone(), rgb: pc.rgb, pieces, volume_mm3 });
        }
    }
    let mut other: Vec<_> = acc.into_iter().collect();
    other.sort_by(|a, b| a.0.cmp(&b.0));
    for (key, (pieces, volume_mm3)) in other {
        match key {
            Some(rgb) => out.push(ColorUsage { color: None, name: "otro".into(), rgb, pieces, volume_mm3 }),
            None => out.push(ColorUsage { color: None, name: "sin color".into(), rgb: [128, 128, 128], pieces, volume_mm3 }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bricks::shell::ShellDraft;
    use crate::bricks::system::BrickSystem;
    use crate::bricks::types::{BrickPiece, BrickShape, ShellPiece};
    use pinocchio_mesh::Mesh;

    const RED: [u8; 3] = [200, 30, 30];
    const BLUE: [u8; 3] = [30, 70, 190];

    fn name(p: &BrickPalette, rgb: [u8; 3]) -> &str {
        &p.colors[p.nearest(rgb)].name
    }

    #[test]
    fn nearest_names() {
        let p = BrickPalette::basic();
        assert_eq!(name(&p, [255, 0, 0]), "rojo");
        assert_eq!(name(&p, [128, 128, 128]), "gris");
        assert_eq!(name(&p, [0, 0, 0]), "negro");
        assert_eq!(name(&p, [255, 255, 255]), "blanco");
        assert_eq!(name(&p, [0, 0, 255]), "azul");
        assert_eq!(name(&p, [255, 255, 0]), "amarillo");
        assert_eq!(name(&p, [0, 200, 0]), "verde");
    }

    #[test]
    fn nearest_is_stable_on_ties() {
        let p = BrickPalette { colors: vec![PaletteColor { name: "a".into(), rgb: [10, 10, 10] }, PaletteColor { name: "b".into(), rgb: [10, 10, 10] }] };
        assert_eq!(p.nearest([10, 10, 10]), 0);
        assert_eq!(p.nearest([200, 0, 0]), 0);
        assert_eq!(BrickPalette { colors: vec![] }.nearest([1, 2, 3]), 0);
    }

    #[test]
    fn surface_validates_sizes() {
        let pos = vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        assert!(SurfaceColors::new(pos.clone(), vec![[0, 1, 2]], SurfaceColorData::PerVertex(vec![RED; 2])).is_err());
        assert!(SurfaceColors::new(pos.clone(), vec![[0, 1, 2]], SurfaceColorData::PerTriangle(vec![])).is_err());
        assert!(SurfaceColors::new(pos.clone(), vec![[0, 1, 5]], SurfaceColorData::Uniform(RED)).is_err());
        let s = SurfaceColors::new(pos, vec![[0, 1, 2]], SurfaceColorData::Uniform(RED)).unwrap();
        let r = s.sample_cell([-1.0; 3], [2.0; 3]);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, RED);
        assert!((r[0].1 - 0.5).abs() < 1e-9);
    }

    /// Caja `[0,w]×[0,h]×[0,d]` con cada cara en una rejilla fina de cuadritos; el color
    /// de cada triángulo sale de la X de su centro: azul antes de `split`, rojo después.
    fn two_color_box(w: Real, h: Real, d: Real, split: Real) -> SurfaceColors {
        let mut pos: Vec<[Real; 3]> = Vec::new();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut face = |o: [Real; 3], u: [Real; 3], v: [Real; 3], nu: usize, nv: usize| {
            let base = pos.len() as u32;
            for j in 0..=nv {
                for i in 0..=nu {
                    let (a, b) = (i as Real / nu as Real, j as Real / nv as Real);
                    pos.push([o[0] + u[0] * a + v[0] * b, o[1] + u[1] * a + v[1] * b, o[2] + u[2] * a + v[2] * b]);
                }
            }
            let id = |i: usize, j: usize| base + (j * (nu + 1) + i) as u32;
            for j in 0..nv {
                for i in 0..nu {
                    tris.push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
                    tris.push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
                }
            }
        };
        let (nx, ny, nz) = (w as usize, (h / 1.6) as usize, d as usize);
        face([0.0, 0.0, 0.0], [w, 0.0, 0.0], [0.0, 0.0, d], nx, nz);
        face([0.0, h, 0.0], [w, 0.0, 0.0], [0.0, 0.0, d], nx, nz);
        face([0.0, 0.0, 0.0], [w, 0.0, 0.0], [0.0, h, 0.0], nx, ny);
        face([0.0, 0.0, d], [w, 0.0, 0.0], [0.0, h, 0.0], nx, ny);
        face([0.0, 0.0, 0.0], [0.0, 0.0, d], [0.0, h, 0.0], nz, ny);
        face([w, 0.0, 0.0], [0.0, 0.0, d], [0.0, h, 0.0], nz, ny);
        let colors = tris.iter().map(|t| if (0..3).map(|k| pos[t[k] as usize][0]).sum::<Real>() / 3.0 < split { BLUE } else { RED }).collect();
        SurfaceColors::new(pos, tris, SurfaceColorData::PerTriangle(colors)).unwrap()
    }

    /// Rejilla 6×15×6 (48 × 48 × 48 mm): cáscara de borde y dentro
    fn box_grid() -> BrickGrid {
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [6, 15, 6]);
        for i in 0..g.cells.len() {
            let c = g.pos(i);
            let edge = c[0] == 0 || c[0] == 5 || c[1] == 0 || c[1] == 14 || c[2] == 0 || c[2] == 5;
            g.cells[i] = if edge { CellState::Border } else { CellState::Inside };
        }
        g
    }

    #[test]
    fn half_red_half_blue_cube() {
        let grid = box_grid();
        let surf = two_color_box(48.0, 48.0, 48.0, 26.0);
        let pal = BrickPalette::basic();
        let (red, blue) = (pal.nearest(RED), pal.nearest(BLUE));
        assert_ne!(red, blue);
        let cc = cell_colors(&grid, &surf, &pal);
        assert_eq!(cc.len(), grid.count(CellState::Border));
        for c in grid.cells_in(CellState::Border) {
            let want = if c[0] <= 2 { blue } else { red }; // la celda 3 (24–32) es 75 % roja
            assert_eq!(cc[&c], want, "celda {c:?}");
        }
        // a mano manda sobre la superficie
        let mut ov = ColorOverrides::default();
        ov.cells.insert([0, 0, 0], red);
        assert_eq!(cell_colors_with(&grid, &surf, &pal, &ov)[&[0, 0, 0]], red);
    }

    #[test]
    fn cells_without_surface_inherit() {
        let mut g = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [5, 1, 1]);
        for x in 0..5 {
            g.set([x, 0, 0], CellState::Border);
        }
        // triángulo solo en la celda 0 (x 0–8) y otro en la 4 (x 32–40)
        let pos = vec![[1.0, 1.0, 1.0], [3.0, 1.0, 1.0], [1.0, 2.0, 1.0], [33.0, 1.0, 1.0], [35.0, 1.0, 1.0], [33.0, 2.0, 1.0]];
        let surf = SurfaceColors::new(pos, vec![[0, 1, 2], [3, 4, 5]], SurfaceColorData::PerTriangle(vec![RED, BLUE])).unwrap();
        let pal = BrickPalette::basic();
        let cc = cell_colors(&g, &surf, &pal);
        assert_eq!(cc.len(), 5);
        assert_eq!(cc[&[1, 0, 0]], pal.nearest(RED));
        assert_eq!(cc[&[3, 0, 0]], pal.nearest(BLUE));
    }

    fn plan_of(pieces: &[(u32, Vec<CellPos>)]) -> ShellPlan {
        ShellPlan { pieces: pieces.iter().map(|(id, cells)| ShellDraft { id: *id, cells: cells.clone(), slivers: vec![], locked: false }).collect(), ..Default::default() }
    }

    #[test]
    fn shell_purity() {
        let pal = BrickPalette::basic();
        let (r, b) = (pal.nearest(RED), pal.nearest(BLUE));
        let cells: HashMap<CellPos, usize> = [([0, 0, 0], r), ([1, 0, 0], r), ([2, 0, 0], b), ([3, 0, 0], b), ([4, 0, 0], b)].into_iter().collect();
        let plan = plan_of(&[(1, vec![[0, 0, 0], [1, 0, 0]]), (2, vec![[1, 0, 0], [2, 0, 0], [3, 0, 0], [4, 0, 0]]), (3, vec![[0, 0, 0], [2, 0, 0]])]);
        let pc = color_shell(&plan, &cells, &pal);
        assert_eq!((pc[0].color, pc[0].purity), (r, 1.0));
        assert_eq!((pc[1].color, pc[1].purity), (b, 0.75));
        assert_eq!(pc[2].purity, 0.5);
        assert_eq!(pc[2].color, r.min(b)); // empate: el primero de la paleta
        let mut ov = ColorOverrides::default();
        ov.pieces.insert(2, r);
        let pc = color_shell_with(&plan, &cells, &pal, &ov);
        assert_eq!((pc[1].color, pc[1].purity), (r, 1.0));
    }

    fn model() -> BrickModel {
        let grid = BrickGrid::new(BrickSystem::standard(), [0.0; 3], [4, 3, 4]);
        let brick = |id, color, locked| BrickPiece { id, shape: BrickShape::block(2, 2, 3), cell: [0, 0, 0], turns: 0, color, locked };
        let shell = |id, color, locked| ShellPiece { id, cells: vec![], mesh: Mesh::new(), color, locked };
        BrickModel { grid, interior: vec![brick(1, None, false), brick(2, Some([1, 2, 3]), true)], shell: vec![shell(10, None, false), shell(11, Some([9, 9, 9]), true), shell(12, None, false)] }
    }

    #[test]
    fn apply_respects_locked_and_painted() {
        let pal = BrickPalette::basic();
        let mut m = model();
        let pcs: Vec<PieceColor> = [10, 11, 12].iter().map(|&id| PieceColor { id, color: 3, purity: 1.0 }).collect();
        let mut ov = ColorOverrides::default();
        ov.pieces.insert(12, 4);
        apply_colors_with(&mut m, &pcs, &pal, [50, 50, 50], &ov);
        assert_eq!(m.shell[0].color, Some(pal.colors[3].rgb));
        assert_eq!(m.shell[1].color, Some([9, 9, 9]));
        assert_eq!(m.shell[2].color, Some(pal.colors[4].rgb));
        assert_eq!(m.interior[0].color, Some([50, 50, 50]));
        assert_eq!(m.interior[1].color, Some([1, 2, 3]));
        let mut m2 = model();
        apply_colors(&mut m2, &pcs, &pal, [50, 50, 50]);
        assert_eq!(m2.shell[2].color, Some(pal.colors[3].rgb));
    }

    #[test]
    fn overrides_json_roundtrip() {
        let mut ov = ColorOverrides::default();
        ov.pieces.insert(7, 2);
        ov.cells.insert([1, -2, 3], 5);
        ov.cells.insert([0, 0, 0], 1);
        let json = serde_json::to_string(&ov).unwrap();
        let back: ColorOverrides = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ov);
        let empty: ColorOverrides = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, ColorOverrides::default());
    }

    #[test]
    fn usage_adds_up() {
        let pal = BrickPalette::basic();
        let mut m = model();
        m.interior[0].color = Some(pal.colors[1].rgb);
        m.interior[1].color = Some(pal.colors[1].rgb);
        m.shell[0].color = Some(pal.colors[3].rgb);
        m.shell[1].color = Some([9, 9, 9]);
        m.shell[2].color = None;
        let u = color_usage(&m, &pal);
        let black = u.iter().find(|c| c.color == Some(1)).unwrap();
        assert_eq!(black.pieces, 2);
        let s = m.grid.system.cell_size();
        assert!((black.volume_mm3 - 2.0 * 12.0 * s[0] * s[1] * s[2] * INTERIOR_FILL).abs() < 1e-6);
        assert_eq!(u.iter().find(|c| c.color == Some(3)).unwrap().pieces, 1);
        assert_eq!(u.iter().filter(|c| c.color.is_none()).map(|c| c.pieces).sum::<usize>(), 2);
        assert_eq!(u.iter().map(|c| c.pieces).sum::<usize>(), 5);
    }
}
