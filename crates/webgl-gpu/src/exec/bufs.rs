//! Los buferes de GL en la tarjeta: la copia de sus bytes, los de Direct3D que salen de ella y los
//! atributos convertidos a reales o a enteros de 32 bits cuando Direct3D no los lee tal cual. Entre
//! dibujos solo se sube o se convierte lo que ha cambiado.

use super::component;
use super::v2::widen_ints;
use sillar_sys_gpu::gl::{self as d3d, BufferKind, Device, MAX_BUFFER};
use std::io;
use std::ops::Range;

/// Buffer pequeno que se vuelve a llenar en cada dibujo: solo se escribe si lo que lleva cambia.
pub(super) struct Kept {
    pub buf: d3d::Buffer,
    bytes: Vec<u8>,
}

impl Kept {
    pub fn new(dev: &Device, size: u32, kind: BufferKind) -> io::Result<Kept> {
        let buf = dev.buffer(size, kind)?;
        let bytes = vec![0; buf.size() as usize];
        Ok(Kept { buf, bytes })
    }

    /// `data` y ceros hasta el final.
    pub fn set(&mut self, dev: &Device, data: &[u8]) -> io::Result<()> {
        let Some((head, tail)) = self.bytes.split_at_mut_checked(data.len()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        if head == data && tail.iter().all(|b| *b == 0) {
            return Ok(());
        }
        head.copy_from_slice(data);
        tail.fill(0);
        dev.write_buffer(&self.buf, 0, &self.bytes)
    }
}

/// Un buffer de Direct3D con los bytes de la copia, y lo que le falta por subir.
#[derive(Default)]
struct Upload {
    buf: Option<d3d::Buffer>,
    dirty: Option<Range<usize>>,
}

impl Upload {
    fn update(&mut self, dev: &Device, data: &[u8], kind: BufferKind) -> io::Result<()> {
        // La copia crece si se captura en un buffer que se creo sin datos.
        let buf = self.buf.as_ref().filter(|b| b.size() as usize >= data.len());
        match (buf, self.dirty.take()) {
            (None, _) => self.buf = Some(dev.buffer_with(data, kind)?),
            (Some(b), Some(r)) => dev.write_buffer(b, r.start as u32, &data[r])?,
            (Some(_), None) => {}
        }
        Ok(())
    }
}

/// Como se lee un atributo que hay que convertir. Dos que solo difieren en elementos enteros de
/// desplazamiento comparten conversion.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Layout {
    pub ty: u32,
    pub size: u32,
    /// A enteros de 32 bits; si no, a reales.
    pub integer: bool,
    pub normalized: bool,
    pub stride: u32,
    /// Desplazamiento dentro del primer elemento.
    phase: u32,
}

impl Layout {
    /// La disposicion y el elemento en el que empieza `offset`. `stride` no es cero.
    pub fn new(ty: u32, size: u32, integer: bool, normalized: bool, stride: u32, offset: u32) -> (Layout, u32) {
        let stride = stride.max(1);
        (Layout { ty, size, integer, normalized, stride, phase: offset % stride }, offset / stride)
    }

    /// Bytes de cada elemento convertido.
    pub fn out_stride(&self) -> u32 {
        self.size * 4
    }

    /// Bytes que ocupa un elemento en el original.
    fn span(&self) -> usize {
        self.size as usize * sillar_webgl::gl::type_bytes(self.ty) as usize
    }

    /// Los bytes del original que leen los elementos `r`.
    fn reads(&self, r: &Range<u32>) -> Range<usize> {
        let at = |i: u32| self.phase as usize + i as usize * self.stride as usize;
        at(r.start)..at(r.end.max(1) - 1) + self.span()
    }

    /// Elementos enteros que caben en `len` bytes.
    fn total(&self, len: usize) -> u32 {
        let first = self.phase as usize + self.span();
        if first > len { 0 } else { ((len - first) / self.stride as usize + 1).min(u32::MAX as usize) as u32 }
    }

    fn convert(&self, data: &[u8], r: &Range<u32>) -> Vec<u8> {
        let at = self.phase as usize + r.start as usize * self.stride as usize;
        let n = r.len();
        if self.integer {
            return widen_ints(data, at, self.stride as usize, self.ty, self.size as usize, n);
        }
        let tb = sillar_webgl::gl::type_bytes(self.ty) as usize;
        let mut out = Vec::with_capacity(n * self.out_stride() as usize);
        for i in 0..n {
            for c in 0..self.size as usize {
                out.extend_from_slice(&component(data, at + i * self.stride as usize + c * tb, self.ty, self.normalized).to_le_bytes());
            }
        }
        out
    }
}

struct Converted {
    layout: Layout,
    /// Los elementos que lleva.
    range: Range<u32>,
    buf: d3d::Buffer,
    /// Ultimo dibujo que lo pidio.
    used: u64,
}

#[derive(Default)]
pub(super) struct GpuBuf {
    pub data: Vec<u8>,
    vertex: Upload,
    index: Upload,
    converted: Vec<Converted>,
}

impl GpuBuf {
    /// Contenido y tamano nuevos.
    pub fn replace(&mut self, data: Vec<u8>) {
        *self = GpuBuf { data, ..GpuBuf::default() };
    }

    /// Escribe `bytes` desde `at`; si no caben, nada.
    pub fn write(&mut self, at: usize, bytes: &[u8]) {
        let Some(dst) = at.checked_add(bytes.len()).and_then(|end| self.data.get_mut(at..end)) else { return };
        dst.copy_from_slice(bytes);
        let r = at..at + bytes.len();
        if r.is_empty() {
            return;
        }
        for u in [&mut self.vertex, &mut self.index] {
            u.dirty = Some(u.dirty.take().map_or(r.clone(), |d| d.start.min(r.start)..d.end.max(r.end)));
        }
        self.converted.retain(|c| {
            let reads = c.layout.reads(&c.range);
            reads.end <= r.start || r.end <= reads.start
        });
    }

    /// Sube lo que falte del buffer de vertices o de indices.
    pub fn update(&mut self, dev: &Device, index: bool) -> io::Result<()> {
        if self.data.is_empty() {
            return Ok(());
        }
        if index { self.index.update(dev, &self.data, BufferKind::Index) } else { self.vertex.update(dev, &self.data, BufferKind::Vertex) }
    }

    pub fn vertex(&self) -> Option<&d3d::Buffer> {
        self.vertex.buf.as_ref()
    }

    pub fn index(&self) -> Option<&d3d::Buffer> {
        self.index.buf.as_ref()
    }

    /// Deja convertidos los elementos `first..first + n` de `l` para el dibujo `draw`. Convierte de mas
    /// cada vez que crece (hasta el doble): los dibujos seguidos suelen pedir trozos seguidos.
    pub fn convert(&mut self, dev: &Device, l: Layout, first: u32, n: u32, draw: u64) -> io::Result<()> {
        let too_big = || io::Error::from(io::ErrorKind::InvalidInput);
        let need = first..first.checked_add(n).ok_or_else(too_big)?;
        let had = self.converted.iter().position(|c| c.layout == l);
        if let Some(i) = had {
            let c = &mut self.converted[i];
            if c.range.start <= need.start && need.end <= c.range.end {
                c.used = draw;
                return Ok(());
            }
        }
        let had = had.map(|i| self.converted.swap_remove(i));
        // Uno que ya usa este mismo dibujo con otros elementos sigue valiendo: el nuevo los lleva todos.
        let known = had.as_ref().map_or(need.clone(), |c| c.range.start.min(need.start)..c.range.end.max(need.end));
        let twice = known.start.saturating_add((known.end - known.start).saturating_mul(2));
        let grown = known.start..known.end.max(twice.min(l.total(self.data.len())));
        let fits = |r: &Range<u32>| r.len() as u64 * l.out_stride() as u64 <= MAX_BUFFER as u64;
        let range = [grown, known, need].into_iter().find(fits).ok_or_else(too_big)?;
        let buf = dev.buffer_with(&l.convert(&self.data, &range), BufferKind::Vertex)?;
        self.converted.push(Converted { layout: l, range, buf, used: draw });
        // Como mucho ocupan cuatro veces el original, salvo lo que use este dibujo.
        let size = |c: &Converted| c.buf.size() as usize;
        let limit = self.data.len().saturating_mul(4).max(64 << 10);
        let mut total: usize = self.converted.iter().map(size).sum();
        self.converted.retain(|c| {
            let keep = total <= limit || c.used == draw;
            if !keep {
                total -= size(c);
            }
            keep
        });
        Ok(())
    }

    /// El buffer con los elementos de `l` desde `first`, y donde empiezan.
    pub fn converted(&self, l: &Layout, first: u32) -> Option<(&d3d::Buffer, u32)> {
        let c = self.converted.iter().find(|c| c.layout == *l)?;
        Some((&c.buf, first.checked_sub(c.range.start)? * l.out_stride()))
    }
}

// Con el dispositivo de software de Direct3D.
#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use sillar_sys_gpu::gl::Driver;
    use sillar_webgl::gl::consts::{SHORT, UNSIGNED_BYTE};

    #[test]
    fn a_kept_buffer_writes_only_what_changes_and_pads_with_zeros() {
        let dev = Device::new(Driver::Warp).expect("WARP");
        let mut k = Kept::new(&dev, 32, BufferKind::Constant).unwrap();
        k.set(&dev, &[7; 32]).unwrap();
        k.set(&dev, &[7; 16]).unwrap();
        assert_eq!(k.bytes[..16], [7; 16]);
        assert_eq!(k.bytes[16..], [0; 16], "no quedan restos del anterior");
        assert!(k.set(&dev, &[0; 33]).is_err());
    }

    #[test]
    fn only_what_changes_is_converted_again() {
        let dev = Device::new(Driver::Warp).expect("WARP");
        let mut b = GpuBuf::default();
        b.replace((0..120u8).collect());
        // Tres bytes cada seis.
        let (l, first) = Layout::new(UNSIGNED_BYTE, 3, false, false, 6, 13);
        assert_eq!((l.phase, first, l.total(120)), (1, 2, 20));
        b.convert(&dev, l, first, 4, 1).unwrap();
        assert_eq!(b.converted[0].range, 2..10, "el doble de lo pedido");
        let floats =
            |r: Range<u32>| -> Vec<f32> { l.convert(&(0..120u8).collect::<Vec<_>>(), &r).as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect() };
        assert_eq!(floats(2..4), [13., 14., 15., 19., 20., 21.]);
        // Un trozo anterior: el rango los cubre a los dos y sigue siendo una conversion.
        b.convert(&dev, l, 0, 2, 2).unwrap();
        assert_eq!((b.converted.len(), b.converted[0].range.clone()), (1, 0..20));
        assert_eq!(b.converted(&l, 5).unwrap().1, 60);
        // Lo escrito fuera de lo que lee no la toca; lo de dentro, si.
        b.convert(&dev, Layout::new(SHORT, 1, true, false, 60, 0).0, 0, 1, 3).unwrap();
        assert_eq!(b.converted.len(), 2);
        b.write(119, &[1]);
        assert_eq!(b.converted.len(), 2, "el byte 119 es de relleno");
        b.write(117, &[1]);
        assert_eq!(b.converted.len(), 1);
        assert_eq!(b.vertex.dirty, Some(117..120));
        b.write(118, &[1, 2, 3]);
        assert_eq!(b.data[118..], [118, 1], "no cabe: no se escribe nada");
    }

    #[test]
    fn conversions_do_not_pile_up() {
        let dev = Device::new(Driver::Warp).expect("WARP");
        let mut b = GpuBuf::default();
        b.replace(vec![1; 64 << 10]);
        for k in 0..64 {
            // Una disposicion distinta en cada dibujo: 16 bytes por byte leido.
            let (l, first) = Layout::new(UNSIGNED_BYTE, 3, false, false, 4 + k, 0);
            b.convert(&dev, l, first, 900, k as u64).unwrap();
            assert!(b.converted(&l, first).is_some(), "la de este dibujo esta siempre");
        }
        let total: u32 = b.converted.iter().map(|c| c.buf.size()).sum();
        assert!(total <= 256 << 10, "{total}");
    }
}
