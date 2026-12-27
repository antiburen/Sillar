//! La memoria de fuera del monton que sostienen los objetos de WebCodecs, con un tope por documento
//! (lo comparten sus workers) y otro por proceso.
//!
//! Cada bufer lleva su [`Charge`], que descuenta al soltarse: da igual que lo suelte `close()`, el
//! recolector, un mensaje que no llega o el final del documento o del worker. Lo que acaba en manos
//! de otros (los pixeles de un `ImageBitmap` hecho de un fotograma) se sigue con una referencia
//! debil, en una lista de todo el proceso: la de un documento ya cerrado tambien se vacia.

use sillar_js::{Runtime, Value};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

/// Tope de un solo bufer (un fotograma, un bloque de audio o un trozo).
pub const MAX_BUFFER: usize = 128 << 20;
/// Tope de lo vivo de un documento y sus workers.
pub const MAX_DOCUMENT: usize = 512 << 20;
/// Tope de lo vivo de todo el proceso.
const MAX_PROCESS: usize = 1 << 30;
/// Lo que cuenta cada bufer ademas de sus bytes: asi tampoco cabe un numero sin fin de ellos.
const ENTRY: usize = 512;
/// Tras tantas negativas seguidas se vuelve a forzar una recoleccion aunque no se haya reservado nada.
const RETRY_COLLECT: u32 = 16;

static PROCESS: AtomicUsize = AtomicUsize::new(0);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Lo que lleva gastado un documento.
pub struct Account {
    used: AtomicUsize,
    cap: usize,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Se ha reservado algo desde la ultima recoleccion forzada.
    since_collect: bool,
    refused: u32,
}

/// Buferes que tienen otros, por su direccion: su cargo se suelta cuando ellos los sueltan.
static LOOSE: Mutex<Option<Loose>> = Mutex::new(None);

#[derive(Default)]
struct Loose {
    held: HashMap<usize, (Weak<[u8]>, Charge)>,
    /// Reservas desde la ultima pasada.
    since_sweep: usize,
}

/// Suelta los cargos de lo que ya no tiene nadie. Con muchos, y sin `force`, una vez de cada tantas
/// reservas: el coste por reserva no crece con su numero.
///
/// Una referencia debil retiene los bytes de lo que ya no tiene nadie: por eso se pasa tambien al
/// soltar cada cargo. Si alguien esta ya pasando (o es esa pasada la que suelta el cargo), no hace falta.
fn sweep(force: bool) {
    let mut loose = match LOOSE.try_lock() {
        Ok(l) => l,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) if force => lock(&LOOSE),
        Err(std::sync::TryLockError::WouldBlock) => return,
    };
    let Some(l) = loose.as_mut() else { return };
    l.since_sweep += 1;
    if force || l.held.len() <= 512 || l.since_sweep >= l.held.len() / 8 {
        l.since_sweep = 0;
        l.held.retain(|_, (w, _)| w.strong_count() > 0);
    }
}

/// Alguien que compartia `bytes` ya no los quiere: si era el ultimo, su cargo y su reserva se sueltan
/// ya, sin esperar a la siguiente pasada.
pub fn released(bytes: Arc<[u8]>) {
    let at = Arc::as_ptr(&bytes).cast::<u8>() as usize;
    drop(bytes);
    let gone = lock(&LOOSE).as_mut().and_then(|l| {
        let dead = l.held.get(&at).is_some_and(|(w, _)| w.strong_count() == 0);
        if dead { l.held.remove(&at) } else { None }
    });
    // El cargo repasa la lista al soltarse: fuera del cerrojo.
    drop(gone);
}

/// Cuantos buferes compartidos de `len` bytes hay reservados (para las pruebas).
pub fn holding(len: usize) -> usize {
    lock(&LOOSE).as_ref().map_or(0, |l| l.held.values().filter(|(_, c)| c.bytes == len + ENTRY).count())
}

fn loose_insert(bytes: &Arc<[u8]>, charge: Charge) {
    let at = Arc::as_ptr(bytes).cast::<u8>() as usize;
    lock(&LOOSE).get_or_insert_default().held.insert(at, (Arc::downgrade(bytes), charge));
}

/// Los bytes reservados de un bufer.
pub struct Charge {
    account: Arc<Account>,
    bytes: usize,
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.account.used.fetch_sub(self.bytes, Ordering::SeqCst);
        PROCESS.fetch_sub(self.bytes, Ordering::SeqCst);
        sweep(false);
    }
}

impl Account {
    fn new(cap: usize) -> Arc<Account> {
        Arc::new(Account { used: AtomicUsize::new(0), cap, state: Mutex::default() })
    }

    /// La cuenta del documento de `cx`: la identifica el presupuesto de sus lienzos, que ya
    /// comparte con sus workers.
    pub fn of(cx: &Cx) -> Arc<Account> {
        static ACCOUNTS: Mutex<Vec<(Weak<AtomicUsize>, Arc<Account>)>> = Mutex::new(Vec::new());
        let key = cx.cv.budget();
        let mut all = lock(&ACCOUNTS);
        if let Some((_, a)) = all.iter().find(|(k, _)| std::ptr::eq(k.as_ptr(), Arc::as_ptr(&key))) {
            return a.clone();
        }
        all.retain(|(k, _)| k.strong_count() > 0);
        let a = Account::new(MAX_DOCUMENT);
        all.push((Arc::downgrade(&key), a.clone()));
        a
    }

    fn try_charge(self: &Arc<Self>, bytes: usize) -> Option<Charge> {
        let total = bytes.checked_add(ENTRY)?;
        let fits = |used: usize, cap: usize| used.checked_add(total).filter(|n| *n <= cap);
        self.used.try_update(Ordering::SeqCst, Ordering::SeqCst, |u| fits(u, self.cap)).ok()?;
        if PROCESS.try_update(Ordering::SeqCst, Ordering::SeqCst, |u| fits(u, MAX_PROCESS)).is_err() {
            self.used.fetch_sub(total, Ordering::SeqCst);
            return None;
        }
        Some(Charge { account: self.clone(), bytes: total })
    }

    /// Cuenta `bytes`, que pueden tener otros, mientras alguien los tenga; una sola vez.
    pub fn hold(self: &Arc<Self>, cx: &Cx, rt: &mut Runtime, bytes: &Arc<[u8]>) -> Res<()> {
        let at = Arc::as_ptr(bytes).cast::<u8>() as usize;
        // La referencia debil impide que la direccion se reutilice mientras esta en la lista.
        if lock(&LOOSE).as_ref().is_some_and(|l| l.held.contains_key(&at)) {
            return Ok(());
        }
        let charge = self.charge(cx, rt, bytes.len())?;
        loose_insert(bytes, charge);
        Ok(())
    }

    /// Reserva `bytes`. Si no caben, recoge lo que nadie alcanza y lo intenta otra vez; si siguen
    /// sin caber, `QuotaExceededError`. Puede recolectar: quien llama no guarda valores sin raiz.
    pub fn charge(self: &Arc<Self>, cx: &Cx, rt: &mut Runtime, bytes: usize) -> Res<Charge> {
        sweep(false);
        let mut got = self.try_charge(bytes);
        if got.is_none() {
            sweep(true);
            got = self.try_charge(bytes);
        }
        if got.is_none() {
            let collect = {
                let mut s = lock(&self.state);
                s.refused = s.refused.wrapping_add(1);
                std::mem::take(&mut s.since_collect) || s.refused % RETRY_COLLECT == 1
            };
            if collect {
                rt.collect_garbage();
                cx.collect(rt);
                sweep(true);
                got = self.try_charge(bytes);
            }
        }
        match got {
            Some(c) => {
                let mut s = lock(&self.state);
                (s.since_collect, s.refused) = (true, 0);
                drop(s);
                rt.external_pressure(bytes);
                Ok(c)
            }
            None => Err(refused(cx, rt)),
        }
    }
}

fn refused(cx: &Cx, rt: &mut Runtime) -> Value {
    dom_err(cx, rt, "QuotaExceededError", "Too much memory is held by media data. Call close() on the frames that are no longer needed.")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La lista es de todo el proceso: las pruebas que la repasan van de una en una.
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn a_charge_counts_until_it_is_dropped() {
        let _one = lock(&ONE);
        let a = Account::new(3 * ENTRY + 30);
        let one = a.try_charge(10).expect("cabe");
        let two = a.try_charge(10).expect("cabe");
        let three = a.try_charge(10).expect("cabe justo");
        assert!(a.try_charge(0).is_none(), "cada bufer cuenta algo aunque este vacio");
        drop(two);
        assert!(a.try_charge(11).is_none());
        assert!(a.try_charge(10).is_some());
        drop((one, three));
        assert_eq!(a.used.load(Ordering::SeqCst), 0);
        assert!(a.try_charge(usize::MAX).is_none());
    }

    /// Soltar un cargo libera tambien los bytes de los buferes que ya no tiene nadie.
    #[test]
    fn dropping_a_charge_frees_what_nobody_holds() {
        let _one = lock(&ONE);
        let a = Account::new(MAX_DOCUMENT);
        let bytes: Arc<[u8]> = vec![0u8; 8].into();
        loose_insert(&bytes, a.try_charge(8).expect("cabe"));
        let frame = a.try_charge(0).expect("cabe");
        drop(bytes);
        assert_eq!(a.used.load(Ordering::SeqCst), 2 * ENTRY + 8);
        drop(frame);
        assert_eq!(a.used.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn what_others_hold_counts_while_they_hold_it() {
        let _one = lock(&ONE);
        let a = Account::new(ENTRY + 8);
        let bytes: Arc<[u8]> = vec![0u8; 8].into();
        let c = a.try_charge(8).expect("cabe");
        loose_insert(&bytes, c);
        sweep(true);
        assert!(a.try_charge(8).is_none());
        drop(bytes);
        sweep(true);
        assert!(a.try_charge(8).is_some());
    }
}
