//! La superficie en la que la pagina entrega sus fotogramas, y la copia propia en la que se pintan.
//! Quieta un rato, la copia se suelta: el primer bufer de la superficie se queda con la pagina
//! entera, y antes de cada pintado se leen de el los rectangulos que ese pintado vaya a entregar.

use rsm_protocol::{Rect, SurfaceLayout};
use rsm_sys::ipc::SharedMemory;
use std::ops::Range;

pub(crate) struct Surface {
    pub(crate) id: u32,
    shm: SharedMemory,
    pub(crate) layout: SurfaceLayout,
    pub(crate) busy: [bool; 2],
    /// El primer bufer tiene la pagina entera, y la copia solo lo leido o pintado desde que se solto.
    released: bool,
}

/// Los tramos de bytes de `r`; las zonas de todo el ancho van de una vez.
fn rows(layout: SurfaceLayout, r: Rect) -> impl Iterator<Item = Range<usize>> {
    let stride = layout.stride();
    let (count, height) = if r.width as u32 == layout.width { (1, r.height as usize) } else { (r.height, 1) };
    (0..count).map(move |i| {
        let at = (r.y + i) as usize * stride + r.x as usize * 4;
        at..at + r.width as usize * 4 * height
    })
}

impl Surface {
    pub(crate) fn new(id: u32, shm: SharedMemory, layout: SurfaceLayout) -> Surface {
        Surface { id, shm, layout, busy: [false; 2], released: false }
    }

    /// `false` si la copia tiene que pintarse entera: no esta y la superficie tampoco la guarda.
    pub(crate) fn resize(&self, pixels: &mut Vec<u8>) -> bool {
        if pixels.len() == self.layout.buffer_len() {
            return true;
        }
        // A cero y sin tocar: las paginas que no se pinten no ocupan memoria.
        *pixels = vec![0; self.layout.buffer_len()];
        self.released
    }

    /// Antes de pintar lo que se entregara en `buffer` (`copy`): lee lo que la copia no tiene. Lo
    /// de `covered` se pinta entero y no hace falta.
    pub(crate) fn restore(&mut self, pixels: &mut [u8], buffer: usize, copy: &[Rect], covered: &[Rect]) -> bool {
        if !self.released {
            return true;
        }
        let Some(base) = self.layout.buffer_offset(0) else { return false };
        if buffer != 0 {
            // El primero dejara de estar al dia: la copia vuelve entera.
            self.released = false;
            return self.shm.read(base, pixels).is_ok();
        }
        let contains = |o: &Rect, r: &Rect| o.x <= r.x && o.y <= r.y && o.x + o.width >= r.x + r.width && o.y + o.height >= r.y + r.height;
        let wanted = copy.iter().filter(|r| !covered.iter().any(|c| contains(c, r)));
        wanted.flat_map(|r| rows(self.layout, *r)).all(|at| self.shm.read(base + at.start, &mut pixels[at]).is_ok())
    }

    /// Lleva `copy` de la copia a `buffer`.
    pub(crate) fn write(&self, pixels: &[u8], buffer: usize, copy: &[Rect]) -> bool {
        let Some(base) = self.layout.buffer_offset(buffer as u8) else { return false };
        copy.iter().flat_map(|r| rows(self.layout, *r)).all(|at| self.shm.write(base + at.start, &pixels[at]).is_ok())
    }

    /// Suelta la copia, con el primer bufer libre: en el queda la pagina entera.
    pub(crate) fn release(&mut self, pixels: &mut Vec<u8>) {
        if !self.released {
            let Some(base) = self.layout.buffer_offset(0) else { return };
            if pixels.len() != self.layout.buffer_len() || self.shm.write(base, pixels).is_err() {
                return;
            }
            self.released = true;
        }
        *pixels = Vec::new();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsm_gfx::IRect;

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
            // De todo el ancho de vez en cuando.
            let (x, w) = if self.below(8) == 0 { (0, W as i32) } else { (x, w.min(W as i32 - x)) };
            Rect::new(x, y, w, h.min(H as i32 - y))
        }
    }

    fn fill(px: &mut [u8], layout: SurfaceLayout, rects: &[Rect], step: u32) {
        for at in rects.iter().flat_map(|r| rows(layout, *r)) {
            for (i, b) in px[at].iter_mut().enumerate() {
                *b = (step as usize * 31 + i) as u8;
            }
        }
    }

    /// Como pinta el compositor: a veces desplaza reutilizando pixeles, pinta lo danado y entrega en
    /// el primer bufer libre; el navegador junta lo que recibe.
    #[test]
    fn a_released_page_copy_delivers_the_same_as_one_that_is_never_released() {
        let layout = SurfaceLayout::new(W, H).unwrap();
        let (len, stride) = (layout.buffer_len(), layout.stride());
        let shm = SharedMemory::create(layout.total_len()).unwrap();
        let mut s = Surface::new(1, shm, layout);
        let full = Rect::new(0, 0, W as i32, H as i32);
        let (mut pixels, mut whole, mut shown) = (Vec::new(), vec![0; len], vec![0; len]);
        let mut random = Random(0x1234_5678_9ABC_DEF1);
        let (mut releases, mut scrolled, mut second) = (0, 0, 0);
        for step in 0..20_000 {
            for busy in &mut s.busy {
                *busy &= random.below(3) == 0;
            }
            if !s.busy[0] && random.below(5) == 0 {
                s.release(&mut pixels);
                releases += u32::from(pixels.is_empty());
            }
            let Some(buffer) = s.busy.iter().position(|b| !b) else { continue };
            let forget = !s.resize(&mut pixels);
            let mut damage: Vec<Rect> = (0..1 + random.below(2)).map(|_| random.rect()).collect();
            let mut copy = Vec::new();
            let scroll = (random.below(4) == 0).then(|| {
                let a = random.rect();
                let (dx, dy) = (random.below(7) as i32 - 3, random.below(7) as i32 - 3);
                (dx, dy, IRect::new(a.x, a.y, a.width, a.height))
            });
            if let Some((dx, dy, area)) = scroll {
                let exposed = rsm_gfx::scroll(&mut whole, W, H, stride, area, dx, dy);
                damage.extend(exposed.iter().map(|r| Rect::new(r.x, r.y, r.w, r.h)));
                copy.push(Rect::new(area.x, area.y, area.w, area.h));
                scrolled += 1;
            }
            if forget || step == 0 {
                damage = vec![full];
            }
            copy.extend(&damage);
            // Como al juntar muchas zonas en una, que abarca mas que lo pintado.
            if random.below(6) == 0 {
                copy.push(random.rect());
            }
            assert!(s.restore(&mut pixels, buffer, &copy, if scroll.is_none() { &damage } else { &[] }), "paso {step}");
            if let Some((dx, dy, area)) = scroll {
                rsm_gfx::scroll(&mut pixels, W, H, stride, area, dx, dy);
            }
            fill(&mut pixels, layout, &damage, step);
            fill(&mut whole, layout, &damage, step);
            assert!(s.write(&pixels, buffer, &copy), "paso {step}");
            s.busy[buffer] = true;
            second += u32::from(buffer == 1);
            let base = layout.buffer_offset(buffer as u8).unwrap();
            for at in copy.iter().flat_map(|r| rows(layout, *r)) {
                s.shm.read(base + at.start, &mut shown[at]).unwrap();
            }
            let different = shown.iter().zip(&whole).filter(|(a, b)| a != b).count();
            assert_eq!(different, 0, "paso {step}");
        }
        assert!(releases > 500 && scrolled > 1000 && second > 1000, "{releases} {scrolled} {second}");
    }
}
