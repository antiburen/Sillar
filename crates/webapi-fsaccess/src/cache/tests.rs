use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

/// Lo guardado y lo que va en vuelo son del proceso entero: estas pruebas, de una en una.
static ONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Un navegador con un archivo: atiende en orden, y lo mandado sin esperar, antes de lo que se le
/// pida despues.
#[derive(Default)]
struct Fake {
    data: RefCell<Vec<u8>>,
    queue: RefCell<VecDeque<(FsCall, Posted)>>,
    /// Lo pedido esperando y lo mandado sin esperar.
    asked: Cell<usize>,
    posted: Cell<usize>,
    /// La escritura que hace este numero, contando desde uno, falla con este error.
    reject: Cell<Option<(usize, FsError)>>,
    writes: Cell<usize>,
    /// No se atiende nada hasta que se pida algo.
    stuck: Cell<bool>,
    closing: Cell<bool>,
}

impl Fake {
    fn with(len: usize) -> Fake {
        let fake = Fake::default();
        *fake.data.borrow_mut() = (0..len).map(|i| (i % 251) as u8).collect();
        fake
    }

    fn apply(&self, call: FsCall) -> Result<FsAnswer, FsError> {
        let mut data = self.data.borrow_mut();
        match call {
            FsCall::AccessRead { offset, len, .. } => {
                let from = (offset as usize).min(data.len());
                let to = (from + len as usize).min(data.len());
                Ok(FsAnswer::Data(data[from..to].to_vec()))
            }
            FsCall::AccessWrite { offset, data: bytes, .. } => {
                self.writes.set(self.writes.get() + 1);
                if let Some((_, why)) = self.reject.get().filter(|r| r.0 == self.writes.get()) {
                    return Err(why);
                }
                if !bytes.is_empty() {
                    let end = offset as usize + bytes.len();
                    if end > data.len() {
                        data.resize(end, 0);
                    }
                    data[offset as usize..end].copy_from_slice(&bytes);
                }
                Ok(FsAnswer::Size(data.len() as u64))
            }
            FsCall::AccessTruncate { size, .. } => {
                data.resize(size as usize, 0);
                Ok(FsAnswer::Size(size))
            }
            FsCall::AccessSize { .. } => Ok(FsAnswer::Size(data.len() as u64)),
            FsCall::AccessFlush { .. } | FsCall::AccessClose { .. } => Ok(FsAnswer::Found),
            _ => Err(FsError::InvalidState),
        }
    }

    fn serve(&self) {
        loop {
            let next = self.queue.borrow_mut().pop_front();
            let Some((call, done)) = next else { return };
            done(self.apply(call).err());
        }
    }
}

impl Browser for Fake {
    fn ask(&self, call: FsCall) -> Result<FsAnswer, FsError> {
        self.serve();
        self.asked.set(self.asked.get() + 1);
        self.apply(call)
    }
    fn post(&self, call: FsCall, done: Posted) -> Result<(), FsCall> {
        self.posted.set(self.posted.get() + 1);
        self.queue.borrow_mut().push_back((call, done));
        if !self.stuck.get() && self.queue.borrow().len() > 3 {
            self.serve();
        }
        Ok(())
    }
    fn closing(&self) -> bool {
        self.closing.get()
    }
}

/// Lo guardado mas lo que va en vuelo.
fn kept() -> usize {
    let s = store();
    s.held + s.posted_bytes
}

fn on_the_way() -> (usize, usize) {
    let s = store();
    (s.posted, s.posted_bytes)
}

fn read(file: &mut File, fake: &Fake, at: u64, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    let n = file.read(fake, &mut out, at).unwrap();
    out.truncate(n);
    out
}

#[test]
fn what_is_read_is_what_was_written() {
    let _one = alone();
    let fake = Fake::with(3 * BLOCK + 100);
    let mut file = File::new(1, fake.data.borrow().len() as u64);
    let mut model = fake.data.borrow().clone();
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut cursor = 0;
    for step in 0..6000 {
        let at = if next(3) == 0 { cursor } else { next(model.len() + 2 * BLOCK) };
        let len = match next(10) {
            0 => DIRECT + next(BLOCK),
            1 => BLOCK + next(3 * BLOCK),
            2 => 0,
            _ => 1 + next(5000),
        };
        match next(20) {
            0 => {
                let size = next(40 * BLOCK);
                file.truncate(&fake, size as u64).unwrap();
                model.resize(size, 0);
            }
            1 => file.flush(&fake).unwrap(),
            2..=9 => {
                let bytes: Vec<u8> = (0..len).map(|i| (step + i) as u8).collect();
                let at = if model.len() > 40 * BLOCK { at.min(model.len().saturating_sub(len)) } else { at };
                file.write(&fake, &bytes, at as u64).unwrap();
                if !bytes.is_empty() {
                    if at + len > model.len() {
                        model.resize(at + len, 0);
                    }
                    model[at..at + len].copy_from_slice(&bytes);
                }
            }
            _ => {
                let got = read(&mut file, &fake, at as u64, len);
                let from = at.min(model.len());
                assert!(got == model[from..(from + len).min(model.len())], "paso {step}: {at} {len}");
                cursor = at + got.len();
            }
        }
        assert_eq!(file.size(), model.len() as u64, "paso {step}");
    }
    file.flush(&fake).unwrap();
    assert!(*fake.data.borrow() == model);
}

#[test]
fn what_is_cached_needs_no_trip_and_shows_what_was_just_sent() {
    let _one = alone();
    let fake = Fake::with(4 * BLOCK);
    fake.stuck.set(true);
    let mut file = File::new(1, 4 * B);
    read(&mut file, &fake, B - 10, 20);
    let asked = fake.asked.get();
    // A caballo de dos bloques: se manda, no se espera, y leerlo ya lo ve.
    file.write(&fake, &[9; 30], B - 15).unwrap();
    let mut want: Vec<u8> = fake.data.borrow()[BLOCK - 20..BLOCK + 20].to_vec();
    want[5..35].fill(9);
    assert_eq!(read(&mut file, &fake, B - 20, 40), want);
    assert_eq!((fake.asked.get(), fake.posted.get()), (asked, 1));
    assert!(fake.data.borrow()[BLOCK - 15..BLOCK] != [9; 15], "aun no ha llegado");
    // Lo que no esta guardado se pide, y llega detras de lo mandado.
    file.write(&fake, &[7; 8], 3 * B).unwrap();
    assert_eq!(read(&mut file, &fake, 3 * B, 8), [7; 8]);
}

#[test]
fn reading_on_fetches_ahead() {
    let _one = alone();
    let fake = Fake::with(200 * BLOCK);
    let mut file = File::new(1, 200 * B);
    for i in 0..200 {
        assert_eq!(read(&mut file, &fake, i * B, BLOCK).len(), BLOCK);
    }
    assert!(fake.asked.get() <= 20, "{} viajes para 200 bloques", fake.asked.get());
}

#[test]
fn a_full_disk_is_told_once_by_the_next_call_that_can_tell_it() {
    let _one = alone();
    let fake = Fake::with(2 * BLOCK);
    let mut file = File::new(1, 2 * B);
    let before = read(&mut file, &fake, 0, 8);
    // Por `flush`.
    fake.reject.set(Some((1, FsError::Quota)));
    file.write(&fake, &[1; 8], 0).unwrap();
    assert_eq!(file.flush(&fake), Err(Fail::Lost(FsError::Quota)));
    assert_eq!(file.flush(&fake), Ok(()));
    assert_eq!(read(&mut file, &fake, 0, 8), before, "lo guardado de lo que no llego se olvida");
    // Por la siguiente escritura, que entonces no se manda; leer y el tamano no fallan.
    fake.reject.set(Some((2, FsError::Quota)));
    file.write(&fake, &[2; 8], 0).unwrap();
    assert_eq!(read(&mut file, &fake, B, 4).len(), 4);
    assert_eq!(file.size(), 2 * B);
    let sent = fake.posted.get();
    assert_eq!(file.write(&fake, &[3; 8], 0), Err(Fail::Lost(FsError::Quota)));
    assert_eq!(fake.posted.get(), sent);
    assert_eq!(file.write(&fake, &[3; 8], 0), Ok(()));
    assert_eq!(file.flush(&fake), Ok(()));
    // Alargando se espera: el error es de esa llamada.
    fake.reject.set(Some((fake.writes.get() + 1, FsError::Quota)));
    assert_eq!(file.write(&fake, &[4; 8], 2 * B), Err(Fail::Now(FsError::Quota)));
    assert_eq!(file.size(), 2 * B);
}

#[test]
fn a_write_the_browser_rejects_halfway_is_told_once_and_the_rest_arrive() {
    let _one = alone();
    let fake = Fake::with(BLOCK);
    fake.stuck.set(true);
    let mut file = File::new(1, B);
    fake.reject.set(Some((3, FsError::InvalidState)));
    for i in 0..6 {
        file.write(&fake, &[100 + i; 4], u64::from(i) * 4).unwrap();
    }
    assert_eq!(file.truncate(&fake, 24), Ok(()), "nada se sabe todavia: la respuesta llega antes que la suya");
    assert_eq!(file.truncate(&fake, 24), Err(Fail::Lost(FsError::InvalidState)));
    assert_eq!(file.truncate(&fake, 24), Ok(()));
    assert_eq!(read(&mut file, &fake, 0, 8), [100, 100, 100, 100, 101, 101, 101, 101]);
    assert_ne!(read(&mut file, &fake, 8, 4), [102; 4]);
    assert_eq!(read(&mut file, &fake, 20, 4), [105; 4]);
}

#[test]
fn the_process_keeps_no_more_than_the_cap_and_drops_what_was_used_longest_ago() {
    let _one = alone();
    let blocks = 2 * TOTAL / BLOCK;
    let fake = Fake::with(blocks * BLOCK);
    let size = (blocks * BLOCK) as u64;
    let (mut a, mut b) = (File::new(1, size), File::new(2, size));
    read(&mut a, &fake, 0, 8);
    read(&mut a, &fake, 50 * B, 8);
    // De dos en dos bloques y a saltos (sin lectura adelantada), algo mas de lo que cabe.
    for i in 0..(TOTAL / BLOCK) as u64 / 2 + 40 {
        read(&mut b, &fake, (100 + i * 3) * B, 2 * BLOCK);
        // El primero de `a` se sigue usando.
        if i % 64 == 0 {
            read(&mut a, &fake, 0, 8);
        }
        assert!(kept() <= TOTAL);
    }
    assert!(store().held > TOTAL - 2 * BLOCK);
    let asked = fake.asked.get();
    read(&mut a, &fake, 0, 8);
    assert_eq!(fake.asked.get(), asked, "lo usado hace poco sigue");
    read(&mut a, &fake, 50 * B, 8);
    assert_eq!(fake.asked.get(), asked + 1, "lo que no, se fue");
    drop((a, b));
    assert_eq!(store().held, 0, "al cerrar no queda nada");
}

#[test]
fn what_is_on_the_way_has_a_cap_and_counts_in_it() {
    let _one = alone();
    let fake = Fake::with(16 << 20);
    fake.stuck.set(true);
    let mut file = File::new(1, 16 << 20);
    for i in 0..MAX_POSTED_BYTES / CHUNK {
        file.write(&fake, &vec![1; CHUNK], (i * CHUNK) as u64).unwrap();
    }
    assert_eq!(store().posted_bytes, MAX_POSTED_BYTES);
    // La siguiente espera sitio; con el worker cerrandose deja de esperar.
    fake.closing.set(true);
    assert_eq!(file.write(&fake, &[1; 8], 0), Err(Fail::Now(FsError::InvalidState)));
    fake.closing.set(false);
    fake.serve();
    assert_eq!(on_the_way(), (0, 0));
    // Lo que se suelta sin contestar (la pagina se fue) tambien deja de contar.
    for _ in 0..MAX_POSTED {
        file.write(&fake, &[1; 8], 0).unwrap();
    }
    assert_eq!(store().posted, MAX_POSTED);
    fake.queue.borrow_mut().clear();
    assert_eq!(on_the_way(), (0, 0));
}
