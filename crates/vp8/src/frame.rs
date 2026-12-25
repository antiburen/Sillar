//! Los planos de un fotograma, con un borde alrededor para predecir desde fuera de la imagen.

/// Pixeles de borde a cada lado. Con el origen de un bloque acotado, ninguna prediccion lee fuera.
pub(crate) const BORDER: usize = 32;

pub(crate) struct Plane {
    pub(crate) buf: Vec<u8>,
    pub(crate) stride: usize,
    /// Tamano decodificado (multiplo del de macrobloque), sin borde.
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Plane {
    fn new(width: usize, height: usize) -> Plane {
        let stride = width + 2 * BORDER;
        // Con unos bytes de mas al final: las cargas de 16 en 16 de `mc_simd.rs` pueden pasar de la ultima fila.
        Plane { buf: vec![0; stride * (height + 2 * BORDER) + 16], stride, width, height }
    }

    /// Indice de un pixel de la imagen.
    #[inline]
    pub(crate) fn at(&self, x: usize, y: usize) -> usize {
        (y + BORDER) * self.stride + BORDER + x
    }

    /// Los pixeles desde el primero de la imagen; las filas van cada `stride`.
    pub(crate) fn pixels(&self) -> &[u8] {
        &self.buf[self.at(0, 0)..]
    }

    /// Los vecinos que ve la prediccion intra fuera de la imagen: 127 encima (con la esquina) y 129
    /// a la izquierda.
    pub(crate) fn intra_edges(&mut self) {
        let above = (BORDER - 1) * self.stride + BORDER - 1;
        let n = (self.width + 5).min(self.stride - (BORDER - 1));
        self.buf[above..above + n].fill(127);
        for y in 0..self.height {
            let i = self.at(0, y) - 1;
            self.buf[i] = 129;
        }
    }

    /// Repite los pixeles del filo por todo el borde.
    pub(crate) fn extend(&mut self) {
        let (w, h, s) = (self.width, self.height, self.stride);
        for y in 0..h {
            let row = self.at(0, y) - BORDER;
            let (left, right) = (self.buf[row + BORDER], self.buf[row + BORDER + w - 1]);
            self.buf[row..row + BORDER].fill(left);
            self.buf[row + BORDER + w..row + s].fill(right);
        }
        let first = BORDER * s;
        let last = (BORDER + h - 1) * s;
        for y in 0..BORDER {
            self.buf.copy_within(first..first + s, y * s);
            self.buf.copy_within(last..last + s, (BORDER + h + y) * s);
        }
    }
}

pub(crate) struct Frame {
    pub(crate) y: Plane,
    pub(crate) u: Plane,
    pub(crate) v: Plane,
}

impl Frame {
    pub(crate) fn new(mbw: usize, mbh: usize) -> Frame {
        Frame { y: Plane::new(mbw * 16, mbh * 16), u: Plane::new(mbw * 8, mbh * 8), v: Plane::new(mbw * 8, mbh * 8) }
    }

    pub(crate) fn extend(&mut self) {
        self.y.extend();
        self.u.extend();
        self.v.extend();
    }
}
