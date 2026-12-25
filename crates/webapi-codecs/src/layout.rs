//! Formatos de pixeles y disposicion de sus planos en un bufer, como la define WebCodecs
//! ("computed plane layout"). Todo con aritmetica comprobada: rectangulos, desplazamientos y pasos
//! los pone la pagina.

/// Un plano: cada cuantos pixeles hay un elemento y cuantos bytes ocupa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub sub_x: u32,
    pub sub_y: u32,
    pub bytes: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Y, U y V separados (mas alfa si hay un cuarto plano).
    Planar,
    /// Y y un plano de U y V alternados.
    Nv12,
    /// Cuatro bytes por pixel; `bgr`, con el azul primero; `alpha`, si el cuarto vale.
    Rgb { bgr: bool, alpha: bool },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Format {
    pub name: &'static str,
    pub kind: Kind,
    pub bits: u8,
    pub planes: &'static [Plane],
}

const fn p(sub_x: u32, sub_y: u32, bytes: u32) -> Plane {
    Plane { sub_x, sub_y, bytes }
}

macro_rules! planar {
    ($name:literal, $bits:literal, $b:literal, $sx:literal, $sy:literal) => {
        Format { name: $name, kind: Kind::Planar, bits: $bits, planes: &[p(1, 1, $b), p($sx, $sy, $b), p($sx, $sy, $b)] }
    };
    ($name:literal, $bits:literal, $b:literal, $sx:literal, $sy:literal, a) => {
        Format { name: $name, kind: Kind::Planar, bits: $bits, planes: &[p(1, 1, $b), p($sx, $sy, $b), p($sx, $sy, $b), p(1, 1, $b)] }
    };
}

macro_rules! rgb {
    ($name:literal, $bgr:literal, $alpha:literal) => {
        Format { name: $name, kind: Kind::Rgb { bgr: $bgr, alpha: $alpha }, bits: 8, planes: &[p(1, 1, 4)] }
    };
}

/// Los `VideoPixelFormat`.
pub static FORMATS: [Format; 23] = [
    planar!("I420", 8, 1, 2, 2),
    planar!("I420P10", 10, 2, 2, 2),
    planar!("I420P12", 12, 2, 2, 2),
    planar!("I420A", 8, 1, 2, 2, a),
    planar!("I420AP10", 10, 2, 2, 2, a),
    planar!("I420AP12", 12, 2, 2, 2, a),
    planar!("I422", 8, 1, 2, 1),
    planar!("I422P10", 10, 2, 2, 1),
    planar!("I422P12", 12, 2, 2, 1),
    planar!("I422A", 8, 1, 2, 1, a),
    planar!("I422AP10", 10, 2, 2, 1, a),
    planar!("I422AP12", 12, 2, 2, 1, a),
    planar!("I444", 8, 1, 1, 1),
    planar!("I444P10", 10, 2, 1, 1),
    planar!("I444P12", 12, 2, 1, 1),
    planar!("I444A", 8, 1, 1, 1, a),
    planar!("I444AP10", 10, 2, 1, 1, a),
    planar!("I444AP12", 12, 2, 1, 1, a),
    Format { name: "NV12", kind: Kind::Nv12, bits: 8, planes: &[p(1, 1, 1), p(2, 2, 2)] },
    rgb!("RGBA", false, true),
    rgb!("RGBX", false, false),
    rgb!("BGRA", true, true),
    rgb!("BGRX", true, false),
];

impl Format {
    pub fn by_name(name: &str) -> Option<&'static Format> {
        FORMATS.iter().find(|f| f.name == name)
    }
    pub fn is_rgb(&self) -> bool {
        matches!(self.kind, Kind::Rgb { .. })
    }
    pub fn has_alpha(&self) -> bool {
        match self.kind {
            Kind::Rgb { alpha, .. } => alpha,
            _ => self.planes.len() == 4,
        }
    }
    /// El mismo sin alfa (`alpha: "discard"`).
    pub fn opaque(&'static self) -> &'static Format {
        let name = match self.kind {
            Kind::Rgb { bgr: false, alpha: true } => "RGBX",
            Kind::Rgb { bgr: true, alpha: true } => "BGRX",
            Kind::Planar if self.planes.len() == 4 => {
                // "I420AP10" -> "I420P10".
                return FORMATS.iter().find(|f| f.planes == &self.planes[..3] && f.bits == self.bits).unwrap_or(self);
            }
            _ => return self,
        };
        Format::by_name(name).unwrap_or(self)
    }
    /// Multiplos a los que se alinea el tamano codificado.
    pub fn alignment(&self) -> (u32, u32) {
        (self.planes.iter().map(|p| p.sub_x).max().unwrap_or(1), self.planes.iter().map(|p| p.sub_y).max().unwrap_or(1))
    }
    /// Bytes de un fotograma sin huecos de `w`x`h`; `None` si no caben en `usize`.
    pub fn packed_size(&self, w: u32, h: u32) -> Option<usize> {
        self.planes.iter().try_fold(0usize, |n, p| {
            let row = (w.div_ceil(p.sub_x) as usize).checked_mul(p.bytes as usize)?;
            n.checked_add(row.checked_mul(h.div_ceil(p.sub_y) as usize)?)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    /// Comprueba que `x` e `y` caen en una muestra de cada plano.
    pub fn aligned(&self, f: &Format) -> Result<(), String> {
        for (i, p) in f.planes.iter().enumerate() {
            if !self.x.is_multiple_of(p.sub_x) {
                return Err(format!("x is not sample-aligned in plane {i}."));
            }
            if !self.y.is_multiple_of(p.sub_y) {
                return Err(format!("y is not sample-aligned in plane {i}."));
            }
        }
        Ok(())
    }
}

/// Donde esta un plano en el bufer de la pagina.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaneLayout {
    pub offset: u32,
    pub stride: u32,
}

/// Lo que se copia de un plano.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaneCopy {
    /// Primera fila y primer byte del rectangulo en el plano del fotograma.
    pub top: u32,
    pub left: u32,
    pub rows: u32,
    pub row_bytes: u32,
    pub at: PlaneLayout,
}

#[derive(Debug)]
pub struct Layout {
    /// Bytes que necesita el bufer.
    pub size: usize,
    pub planes: Vec<PlaneCopy>,
}

/// La disposicion de `rect` de un fotograma en `format`, sin huecos o como diga `given`.
pub fn compute(format: &Format, rect: Rect, given: Option<&[PlaneLayout]>) -> Result<Layout, String> {
    if let Some(g) = given
        && g.len() != format.planes.len()
    {
        return Err(format!("Invalid layout. Expected {} planes, found {}.", format.planes.len(), g.len()));
    }
    let mut planes: Vec<PlaneCopy> = Vec::with_capacity(format.planes.len());
    let mut ends: Vec<u32> = Vec::with_capacity(format.planes.len());
    let mut size = 0u32;
    for (i, p) in format.planes.iter().enumerate() {
        let too_big = || format!("Invalid layout. Plane {i} exceeds implementation limit.");
        let top = rect.y / p.sub_y;
        let rows = rect.h.div_ceil(p.sub_y);
        let left = (rect.x / p.sub_x).checked_mul(p.bytes).ok_or_else(too_big)?;
        let row_bytes = rect.w.div_ceil(p.sub_x).checked_mul(p.bytes).ok_or_else(too_big)?;
        let at = match given {
            Some(g) => g[i],
            None => PlaneLayout { offset: size, stride: row_bytes },
        };
        if at.stride < row_bytes {
            return Err(format!("Invalid layout. Expected plane {i} to have stride at least {row_bytes}, found {}.", at.stride));
        }
        let end = at.stride.checked_mul(rows).and_then(|n| n.checked_add(at.offset)).ok_or_else(too_big)?;
        for (j, q) in planes.iter().enumerate() {
            if end > q.at.offset && ends[j] > at.offset {
                return Err(format!("Invalid layout. Plane {i} overlaps with plane {j}."));
            }
        }
        size = size.max(end);
        ends.push(end);
        planes.push(PlaneCopy { top, left, rows, row_bytes, at });
    }
    Ok(Layout { size: size as usize, planes })
}

/// Copia las filas de `src` (planos sin huecos de un fotograma `w`x`h`) a `dst` segun `l`, o al
/// reves con `to_packed`. `dst` y `src` ya tienen el tamano que hace falta; si no, no copia la fila.
pub fn copy_planes(format: &Format, w: u32, h: u32, l: &Layout, src: &[u8], dst: &mut [u8], to_packed: bool) {
    let mut base = 0usize;
    for (p, c) in format.planes.iter().zip(&l.planes) {
        let stride = w.div_ceil(p.sub_x) as usize * p.bytes as usize;
        for row in 0..c.rows as usize {
            let packed = base + (c.top as usize + row) * stride + c.left as usize;
            let outer = c.at.offset as usize + row * c.at.stride as usize;
            let (from, to) = if to_packed { (outer, packed) } else { (packed, outer) };
            let n = c.row_bytes as usize;
            if let (Some(s), Some(d)) = (src.get(from..from + n), dst.get_mut(to..to + n)) {
                d.copy_from_slice(s);
            }
        }
        base += stride * h.div_ceil(p.sub_y) as usize;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(name: &str) -> &'static Format {
        Format::by_name(name).expect(name)
    }
    const fn at(offset: u32, stride: u32) -> PlaneLayout {
        PlaneLayout { offset, stride }
    }
    fn offsets(l: &Layout) -> Vec<(u32, u32)> {
        l.planes.iter().map(|p| (p.at.offset, p.at.stride)).collect()
    }

    #[test]
    fn packed_layouts_and_sizes() {
        let l = compute(f("I420"), Rect { x: 0, y: 0, w: 5, h: 3 }, None).expect("vale");
        assert_eq!((l.size, offsets(&l)), (27, vec![(0, 5), (15, 3), (21, 3)]));
        assert_eq!(f("I420").packed_size(5, 3), Some(27));
        assert_eq!(f("NV12").packed_size(5, 3), Some(27));
        assert_eq!(f("I420A").packed_size(4, 2), Some(20));
        assert_eq!(f("I444P12").packed_size(2, 2), Some(24));
        assert_eq!(f("RGBA").packed_size(u32::MAX, u32::MAX), None);
        assert_eq!(f("I420AP10").opaque().name, "I420P10");
        assert_eq!(f("BGRA").opaque().name, "BGRX");
        assert_eq!(f("NV12").opaque().name, "NV12");
    }

    #[test]
    fn hostile_layouts_are_refused() {
        let r = Rect { x: 0, y: 0, w: 4, h: 2 };
        let rgba = f("RGBA");
        assert!(compute(rgba, r, Some(&[at(0, 8)])).is_err(), "paso corto");
        assert!(compute(rgba, r, Some(&[at(u32::MAX, 16)])).is_err(), "desplazamiento enorme");
        assert!(compute(rgba, r, Some(&[at(0, u32::MAX)])).is_err(), "paso enorme");
        assert!(compute(rgba, r, Some(&[])).is_err(), "faltan planos");
        let yuv = f("I420");
        assert!(compute(yuv, r, Some(&[at(0, 4), at(0, 2), at(20, 2)])).is_err(), "solapados");
        let l = compute(yuv, r, Some(&[at(20, 8), at(0, 4), at(10, 4)])).expect("en otro orden");
        assert_eq!(l.size, 36);
        assert!(Rect { x: 1, y: 0, w: 2, h: 2 }.aligned(yuv).is_err());
        assert!(Rect { x: 0, y: 1, w: 2, h: 2 }.aligned(yuv).is_err());
        assert!(Rect { x: 1, y: 1, w: 2, h: 2 }.aligned(rgba).is_ok());
    }

    #[test]
    fn rows_are_copied_where_the_layout_says() {
        let yuv = f("I420");
        // Y 4x4 (0..16), U 2x2 (16..20), V 2x2 (20..24).
        let src: Vec<u8> = (0..24).collect();
        let l = compute(yuv, Rect { x: 2, y: 2, w: 2, h: 2 }, None).expect("vale");
        let mut out = vec![0u8; l.size];
        copy_planes(yuv, 4, 4, &l, &src, &mut out, false);
        assert_eq!(out, [10, 11, 14, 15, 19, 23]);
        // De vuelta, a un fotograma empaquetado de 2x2.
        let l = compute(yuv, Rect { x: 0, y: 0, w: 2, h: 2 }, None).expect("vale");
        let mut back = vec![0u8; 6];
        copy_planes(yuv, 2, 2, &l, &out, &mut back, true);
        assert_eq!(back, out);
    }
}
