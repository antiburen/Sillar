//! La reserva de secciones de memoria de los huecos. Una seccion dada a un renderer no se puede
//! recuperar (la mantiene viva mientras tenga su manija), asi que no se crean sin fin: se vuelven a
//! usar. Cada renderer tiene las suyas y solo las suyas, por clases de tamano (cuatro por cada
//! doble), con un tope a los bytes distintos entregados a cada uno y a todos. Una vuelve a estar
//! libre cuando el renderer la solto y el proceso de medios ya no escribe en ella, se borra antes
//! de darla otra vez (a otro origen o al mismo) y todas se sueltan cuando el renderer termina.

use sillar_protocol::{DocumentId, PageId};
use sillar_sys::ipc::SharedMemory;

/// La seccion mas pequena.
const MIN_SECTION: u64 = 1 << 20;
/// Bytes distintos entregados como mucho a un renderer, y a todos los que viven.
const RENDERER_BYTES: u64 = 768 << 20;
const ALL_BYTES: u64 = 2 << 30;

/// El tamano de la seccion que sirve para `bytes`: la menor clase que alcanza.
fn class(bytes: u64) -> u64 {
    let n = bytes.max(MIN_SECTION);
    n.next_multiple_of(1 << ((n - 1).ilog2() - 2))
}

/// Quien aun puede escribir en una seccion: el proceso de medios, y el decodificador y la memoria
/// con los que la nombra.
pub(super) struct Writer {
    pub process: usize,
    pub decoder: u32,
    pub memory: u32,
}

/// A quien se entrega una seccion: la pagina, su documento y su numero de decodificador. Solo un
/// `Release` que lo diga igual la suelta.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Owner {
    pub page: PageId,
    pub doc: DocumentId,
    pub decoder: u32,
}

struct Section {
    host: u32,
    owner: Owner,
    shm: SharedMemory,
    /// El numero de la ultima entrega: el que el renderer dice al soltarla.
    number: u32,
    /// El renderer aun no la solto.
    held: bool,
    writer: Option<Writer>,
}

impl Section {
    fn size(&self) -> u64 {
        self.shm.len() as u64
    }

    fn free(&self) -> bool {
        !self.held && self.writer.is_none()
    }
}

/// Lo que hay en la reserva (pruebas y diagnostico).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub sections: usize,
    pub bytes: u64,
    /// Las que se pueden volver a dar.
    pub free: usize,
    /// Las que el proceso de medios aun puede escribir.
    pub written: usize,
}

pub(super) struct Pool {
    sections: Vec<Section>,
    last: u32,
    per_renderer: u64,
    all: u64,
}

impl Default for Pool {
    fn default() -> Pool {
        Pool { sections: Vec::new(), last: 0, per_renderer: RENDERER_BYTES, all: ALL_BYTES }
    }
}

/// Deja la seccion a cero.
fn erase(shm: &SharedMemory) -> bool {
    static ZEROS: [u8; 64 << 10] = [0; 64 << 10];
    (0..shm.len()).step_by(ZEROS.len()).all(|at| shm.write(at, &ZEROS[..ZEROS.len().min(shm.len() - at)]).is_ok())
}

impl Pool {
    /// Una seccion de al menos `bytes` para el renderer `host`, en la que escribira `writer`, de un
    /// tamano que `fits` admita: su numero de entrega, su tamano y la memoria. `None`: no queda
    /// sitio.
    pub(super) fn take(&mut self, host: u32, owner: Owner, bytes: u64, writer: Writer, fits: impl Fn(u64) -> bool) -> Option<(u32, u64, &SharedMemory)> {
        let size = class(bytes);
        let free = |limit: u64| {
            let usable = |s: &&Section| s.host == host && s.free() && (bytes..=limit).contains(&s.size()) && fits(s.size());
            self.sections.iter().enumerate().filter(|(_, s)| usable(s)).min_by_key(|(_, s)| s.size()).map(|(i, _)| i)
        };
        // Una libre mucho mayor solo si no se puede crear otra: ocuparia de mas.
        let mut at = free(size.saturating_mul(2));
        if at.is_none() {
            let of = |h: Option<u32>| self.sections.iter().filter(|s| h.is_none_or(|h| s.host == h)).map(Section::size).sum::<u64>();
            if fits(size) && of(Some(host)) + size <= self.per_renderer && of(None) + size <= self.all {
                let shm = SharedMemory::create(usize::try_from(size).ok()?).ok()?;
                self.sections.push(Section { host, owner, shm, number: 0, held: false, writer: None });
                at = Some(self.sections.len() - 1);
            } else {
                at = free(u64::MAX);
            }
        }
        let s = &mut self.sections[at?];
        // Recien creada ya esta a cero.
        if s.number != 0 && !erase(&s.shm) {
            return None;
        }
        self.last = self.last.wrapping_add(1).max(1);
        (s.number, s.owner, s.held, s.writer) = (self.last, owner, true, Some(writer));
        Some((s.number, s.size(), &s.shm))
    }

    /// El renderer `host` solto la entrega `number` hecha a `owner`. Lo de otro renderer, pagina,
    /// documento o decodificador, o de una entrega anterior, no hace nada.
    pub(super) fn released(&mut self, host: u32, owner: Owner, number: u32) {
        if let Some(s) = self.sections.iter_mut().find(|s| s.host == host && s.owner == owner && s.number == number) {
            s.held = false;
        }
    }

    /// El proceso de medios del renderer `host` ya no escribe en la memoria `memory` de `decoder`.
    pub(super) fn unmapped(&mut self, host: u32, decoder: u32, memory: u32) {
        for s in self.sections.iter_mut().filter(|s| s.host == host) {
            if s.writer.as_ref().is_some_and(|w| (w.decoder, w.memory) == (decoder, memory)) {
                s.writer = None;
            }
        }
    }

    /// El proceso de medios `process` ya no existe.
    pub(super) fn process_gone(&mut self, process: usize) {
        for s in &mut self.sections {
            if s.writer.as_ref().is_some_and(|w| w.process == process) {
                s.writer = None;
            }
        }
    }

    /// El renderer `host` termino.
    pub(super) fn drop_host(&mut self, host: u32) {
        self.sections.retain(|s| s.host != host);
    }

    pub(super) fn usage(&self) -> Usage {
        Usage {
            sections: self.sections.len(),
            bytes: self.sections.iter().map(Section::size).sum(),
            free: self.sections.iter().filter(|s| s.free()).count(),
            written: self.sections.iter().filter(|s| s.writer.is_some()).count(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;
    const WHO: Owner = Owner { page: 1, doc: 1, decoder: 1 };

    fn writer(memory: u32) -> Writer {
        Writer { process: 7, decoder: 3, memory }
    }

    /// Lo que se toma para `memory`: numero de entrega y tamano.
    fn take(pool: &mut Pool, host: u32, bytes: u64, memory: u32) -> Option<(u32, u64)> {
        pool.take(host, WHO, bytes, writer(memory), |_| true).map(|(n, size, _)| (n, size))
    }

    /// (secciones, MiB, libres).
    fn state(pool: &Pool) -> (usize, u64, usize) {
        let u = pool.usage();
        (u.sections, u.bytes / MIB, u.free)
    }

    #[test]
    fn sizes_go_in_four_classes_per_doubling() {
        assert_eq!([class(1), class(MIB), class(MIB + 1), class(3 * MIB), class(3 * MIB + 1)], [MIB, MIB, MIB * 5 / 4, 3 * MIB, MIB * 7 / 2]);
        // Dos huecos de 4096x2304.
        assert_eq!(class(2 * 4096 * 2304 * 3 / 2), 28 * MIB);
        for n in (MIB..200 * MIB).step_by(999_983) {
            assert!(class(n) >= n && class(n) - n <= n / 4, "{n}: {}", class(n));
        }
    }

    #[test]
    fn a_section_is_given_again_only_when_both_let_it_go_and_comes_back_blank() {
        let mut pool = Pool::default();
        let (first, _, shm) = pool.take(1, WHO, 3 * MIB, writer(1), |_| true).unwrap();
        shm.write(3 * MIB as usize - 4, &[9; 4]).unwrap();
        // Solo el renderer: el proceso aun escribe.
        pool.released(1, WHO, first);
        assert_eq!(state(&pool), (1, 3, 0));
        let (second, _) = take(&mut pool, 1, 3 * MIB, 2).unwrap();
        assert_eq!(state(&pool), (2, 6, 0));
        // Solo el proceso: el renderer aun la tiene.
        pool.unmapped(1, 3, 2);
        assert_eq!(state(&pool), (2, 6, 0));
        pool.unmapped(1, 3, 1);
        assert_eq!(state(&pool), (2, 6, 1));
        let (_, size, shm) = pool.take(1, WHO, 2 * MIB, writer(3), |_| true).unwrap();
        let mut tail = [1; 4];
        shm.read(3 * MIB as usize - 4, &mut tail).unwrap();
        assert_eq!((size, tail), (3 * MIB, [0; 4]));
        // Sin proceso nadie escribe, pero quien la tiene el renderer sigue sin estar libre.
        pool.process_gone(7);
        assert_eq!((state(&pool), pool.usage().written), ((2, 6, 0), 0));
        pool.released(1, WHO, second);
        assert_eq!(state(&pool), (2, 6, 1));
    }

    #[test]
    fn what_is_said_of_something_else_or_of_an_older_delivery_does_nothing() {
        let mut pool = Pool::default();
        let (old, _) = take(&mut pool, 1, MIB, 1).unwrap();
        pool.unmapped(2, 3, 1);
        pool.unmapped(1, 4, 1);
        pool.unmapped(1, 3, 2);
        assert_eq!(pool.usage().written, 1);
        pool.unmapped(1, 3, 1);
        // Con el numero justo, pero de otro renderer, pagina, documento o decodificador.
        pool.released(2, WHO, old);
        pool.released(1, Owner { page: 2, ..WHO }, old);
        pool.released(1, Owner { doc: 2, ..WHO }, old);
        pool.released(1, Owner { decoder: 2, ..WHO }, old);
        assert_eq!(state(&pool), (1, 1, 0));
        pool.released(1, WHO, old);
        assert_eq!(state(&pool), (1, 1, 1));
        let (new, _) = take(&mut pool, 1, MIB, 2).unwrap();
        assert_ne!(new, old);
        pool.unmapped(1, 3, 2);
        // Soltar dos veces la anterior no suelta la nueva.
        pool.released(1, WHO, old);
        pool.released(1, WHO, old);
        assert_eq!(state(&pool), (1, 1, 0));
        // Y la de un renderer no se da a otro.
        pool.released(1, WHO, new);
        take(&mut pool, 2, MIB, 4).unwrap();
        assert_eq!(state(&pool), (2, 2, 1));
    }

    #[test]
    fn distinct_bytes_have_a_cap_per_renderer_and_for_all() {
        let mut pool = Pool { per_renderer: 4 * MIB, all: 6 * MIB, ..Pool::default() };
        for memory in 0..4 {
            assert!(take(&mut pool, 1, MIB, memory).is_some());
        }
        assert!(take(&mut pool, 1, MIB, 4).is_none());
        assert!(take(&mut pool, 2, 2 * MIB, 5).is_some());
        assert!(take(&mut pool, 3, MIB, 6).is_none());
        pool.drop_host(1);
        assert_eq!(state(&pool), (1, 2, 0));
        assert!(take(&mut pool, 3, 4 * MIB, 7).is_some());
    }

    #[test]
    fn a_much_bigger_free_one_is_used_only_when_no_other_can_be_made() {
        let mut pool = Pool { per_renderer: 10 * MIB, ..Pool::default() };
        let (big, _) = take(&mut pool, 1, 8 * MIB, 1).unwrap();
        pool.released(1, WHO, big);
        pool.unmapped(1, 3, 1);
        assert_eq!(take(&mut pool, 1, MIB, 2).map(|t| t.1), Some(MIB));
        assert_eq!(take(&mut pool, 1, 2 * MIB, 3).map(|t| t.1), Some(8 * MIB));
        assert_eq!(state(&pool), (2, 9, 0));
        // Ni se crea ni se reutiliza lo que no cabe en lo que puede tener vivo.
        let mut pool = Pool::default();
        assert!(pool.take(1, WHO, MIB, writer(1), |size| size < MIB).is_none());
    }
}
