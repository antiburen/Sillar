//! La copia propia de una ventana presentada por GPU: lo que se pinta de ella y lo que falta subir a
//! la memoria compartida, que tiene lo ultimo subido. Soltada en reposo vuelve a cero, sin tocar, y
//! antes de cada pintado se leen de la memoria compartida justo los rectangulos de ese pintado.

use sillar_sys::ipc::SharedMemory;
use sillar_sys::window::Rect;
use std::io;
use std::ops::Range;

/// Rectangulos pintados y sin subir a partir de los cuales ya se sube la ventana entera.
const MAX_PENDING: usize = 64;

#[derive(Default)]
pub(crate) struct Mirror {
    /// La copia, en BGRA y filas seguidas. Solo vale lo pintado mientras este soltada.
    pub(crate) buf: Vec<u8>,
    width: u32,
    height: u32,
    /// Se solto: la memoria compartida tiene cosas que la copia no.
    released: bool,
    /// Pintado en la copia y aun sin subir.
    pending: Vec<Rect>,
}

fn contains(outer: &Rect, r: &Rect) -> bool {
    outer.x <= r.x && outer.y <= r.y && outer.x + outer.width >= r.x + r.width && outer.y + outer.height >= r.y + r.height
}

/// Los tramos de bytes de `r`, que cabe en una ventana de `width` de ancho; todo el ancho, de una vez.
fn rows(width: u32, r: Rect) -> impl Iterator<Item = Range<usize>> {
    let stride = width as usize * 4;
    let (count, height) = if r.width as u32 == width { (1, r.height as usize) } else { (r.height, 1) };
    (0..count).map(move |i| {
        let at = (r.y + i) as usize * stride + r.x as usize * 4;
        at..at + r.width as usize * 4 * height
    })
}

impl Mirror {
    fn len(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }

    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width as i32, self.height as i32)
    }

    fn clip<'a>(&self, rects: &'a [Rect]) -> impl Iterator<Item = Rect> + 'a {
        let bounds = self.bounds();
        rects.iter().filter_map(move |r| r.intersect(&bounds))
    }

    /// Copia nueva, para una memoria compartida nueva.
    pub(crate) fn reset(&mut self, width: u32, height: u32) {
        *self = Mirror { width, height, ..Mirror::default() };
        self.buf = vec![0; self.len()];
    }

    /// Suelta la copia, sin nada pendiente: lo subido sigue en la memoria compartida.
    pub(crate) fn release(&mut self) {
        (self.buf, self.released) = (Vec::new(), true);
    }

    /// Suelta la copia y lo pendiente: lo siguiente se pinta entero.
    pub(crate) fn forget(&mut self) {
        (self.buf, self.released, self.pending) = (Vec::new(), false, Vec::new());
    }

    pub(crate) fn bytes(&self) -> usize {
        self.buf.capacity()
    }

    /// Antes de pintar `changed`: lo que el pintado pueda mezclar con lo que habia se lee de `shm`.
    /// Lo que quede dentro de `covered` se pisa entero y no hace falta leerlo. No se lleva la cuenta
    /// de que trozos se leyeron: hasta un pintado de toda la ventana, cada vez se leen los suyos.
    pub(crate) fn prepare(&mut self, shm: &SharedMemory, changed: &[Rect], covered: &[Rect]) -> io::Result<()> {
        if self.buf.len() != self.len() {
            // A cero y sin tocar: las paginas que no se pinten no ocupan memoria.
            self.buf = vec![0; self.len()];
        }
        if !self.released {
            return Ok(());
        }
        let width = self.width;
        for r in self.clip(changed).filter(|r| !covered.iter().any(|c| contains(c, r))) {
            for at in rows(width, r) {
                shm.read(at.start, &mut self.buf[at])?;
            }
        }
        let bounds = self.bounds();
        self.released = !changed.iter().any(|r| contains(r, &bounds));
        Ok(())
    }

    /// Lo recien pintado no se puede subir todavia. `false` si ya es demasiado: hay que subirlo
    /// todo. Antes hay que haber preparado la ventana entera: lo pendiente no se vuelve a leer.
    pub(crate) fn defer(&mut self, changed: &[Rect]) -> bool {
        let new: Vec<Rect> = self.clip(changed).collect();
        self.pending.extend(new);
        let fits = self.pending.len() <= MAX_PENDING;
        if !fits {
            self.pending.clear();
        }
        fits
    }

    /// Sube lo pintado y lo que habia pendiente (`all`: la ventana entera, pintada entera) y
    /// devuelve que subio.
    pub(crate) fn upload(&mut self, shm: &SharedMemory, changed: &[Rect], all: bool) -> io::Result<Vec<Rect>> {
        let rects: Vec<Rect> = if all { vec![self.bounds()] } else { self.clip(changed).chain(self.pending.iter().copied()).collect() };
        self.pending.clear();
        for &r in &rects {
            for at in rows(self.width, r) {
                shm.write(at.start, &self.buf[at])?;
            }
        }
        Ok(rects)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: u32 = 61;
    const H: u32 = 43;

    /// Azar con semilla fija (xorshift).
    struct Random(u64);

    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }

        fn rect(&mut self) -> Rect {
            let (x, y) = (self.below(u64::from(W)) as i32, self.below(u64::from(H)) as i32);
            let (w, h) = (1 + self.below(20) as i32, 1 + self.below(15) as i32);
            // De todo el ancho de vez en cuando; y puede salirse de la ventana.
            if self.below(8) == 0 { Rect::new(0, y, W as i32, h) } else { Rect::new(x, y, w, h) }
        }
    }

    /// Como la interfaz: primero se copia la pagina sobre `solid`, que lo pisa todo, y despues se
    /// mezcla sobre `blend` con lo que hubiera.
    fn paint(px: &mut [u8], solid: &[Rect], blend: &[Rect], step: u32) {
        let bounds = Rect::new(0, 0, W as i32, H as i32);
        for (rects, mixes) in [(solid, false), (blend, true)] {
            for r in rects.iter().filter_map(|r| r.intersect(&bounds)) {
                for at in rows(W, r) {
                    for (i, b) in px[at].iter_mut().enumerate() {
                        *b = if mixes { b.wrapping_mul(3).wrapping_add(step as u8) } else { (step as usize * 31 + i) as u8 };
                    }
                }
            }
        }
    }

    #[test]
    fn a_released_copy_uploads_the_same_as_a_full_repaint() {
        let len = (W * H * 4) as usize;
        let bounds = Rect::new(0, 0, W as i32, H as i32);
        let shm = SharedMemory::create(len).unwrap();
        let mut copy = Mirror::default();
        copy.reset(W, H);
        // Lo que daria pintarlo siempre todo sobre una copia que no se suelta.
        let mut whole = vec![0; len];
        let mut random = Random(0x1234_5678_9ABC_DEF1);
        let (mut complete, mut busy) = (false, false);
        let (mut releases, mut deferred, mut overflows) = (0, 0, 0);
        for step in 0..20_000 {
            if random.below(if busy { 40 } else { 25 }) == 0 {
                busy = !busy && step > 0;
            }
            if !busy && complete && copy.pending.is_empty() && random.below(5) == 0 {
                copy.release();
                releases += 1;
            }
            let solid: Vec<Rect> = (0..random.below(2)).map(|_| random.rect()).collect();
            let blend: Vec<Rect> = (0..random.below(3)).map(|_| random.rect()).collect();
            let changed: Vec<Rect> = solid.iter().chain(&blend).copied().collect();
            paint(&mut whole, &solid, &blend, step);
            // Sin estar completa, se pinta la ventana entera, como hace la interfaz.
            let changed = if complete { changed } else { vec![bounds] };
            let draw = |copy: &mut Mirror| if complete { paint(&mut copy.buf, &solid, &blend, step) } else { copy.buf.copy_from_slice(&whole) };
            if busy {
                copy.prepare(&shm, &[bounds], &[]).unwrap();
                draw(&mut copy);
                if !copy.defer(&changed) {
                    complete = false;
                    overflows += 1;
                }
                deferred += 1;
                continue;
            }
            copy.prepare(&shm, &changed, &solid).unwrap();
            draw(&mut copy);
            copy.upload(&shm, &changed, !complete).unwrap();
            complete = true;
            let mut shown = vec![0; len];
            shm.read(0, &mut shown).unwrap();
            let different = shown.iter().zip(&whole).filter(|(a, b)| a != b).count();
            assert_eq!(different, 0, "paso {step}");
        }
        assert!(releases > 500 && deferred > 1000 && overflows > 0, "{releases} {deferred} {overflows}");
    }
}
