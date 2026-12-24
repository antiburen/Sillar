//! Presupuesto de memoria de WebAssembly: su tope y, por encima de lo que no pide permiso, lo que alguien
//! de fuera del proceso concede.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// Quien concede memoria por encima de la libre (ver [`MemoryBudget::set_grantor`]).
pub trait MemoryGrantor: Send + Sync {
    /// Que lo concedido pase a `total` bytes. `false`: no, y sigue como estaba. Puede esperar, con plazo.
    fn raise(&self, total: u64) -> bool;
    /// Lo concedido baja a `total`. No falla ni espera respuesta.
    fn lower(&self, total: u64);
}

/// Presupuesto de memoria lineal compartido por varios almacenes (por ejemplo, todo un proceso): cada
/// memoria se cobra al crearse y al crecer, antes de reservar, y se devuelve al soltar su almacen.
#[derive(Default)]
pub struct MemoryBudget {
    used: AtomicU64,
    cap: AtomicU64,
    grant: OnceLock<Grant>,
}

impl fmt::Debug for MemoryBudget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryBudget").field("used", &self.used()).field("cap", &self.cap()).finish()
    }
}

struct Grant {
    who: Box<dyn MemoryGrantor>,
    step: u64,
    free: u64,
    held: Mutex<Held>,
}

#[derive(Clone, Copy)]
struct Held {
    /// Lo concedido (como poco, lo libre).
    total: u64,
    /// De lo cobrado, lo que no cuenta para el permiso.
    outside: u64,
}

impl Grant {
    fn held(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Que lo concedido llegue a `need`, pidiendo escalones enteros y nunca mas del tope.
    fn cover(&self, h: &mut Held, need: u64, cap: u64) -> bool {
        if need <= h.total {
            return true;
        }
        let want = need.checked_next_multiple_of(self.step).map_or(cap, |w| w.min(cap));
        if want > h.total && self.who.raise(want) {
            h.total = want;
        }
        need <= h.total
    }
}

impl MemoryBudget {
    pub fn new(cap: u64) -> MemoryBudget {
        MemoryBudget { used: 0.into(), cap: cap.into(), grant: OnceLock::new() }
    }

    /// Desde ahora, lo que pase de `free` bytes pide permiso a `who`, en escalones de `step`, y lo que
    /// sobre al bajar (con un escalon de margen) se le devuelve. Solo la primera llamada vale, y va antes
    /// de cobrar nada.
    pub fn set_grantor(&self, who: Box<dyn MemoryGrantor>, free: u64, step: u64) {
        let _ = self.grant.set(Grant { who, step: step.max(1), free, held: Mutex::new(Held { total: free, outside: 0 }) });
    }

    pub fn set_cap(&self, cap: u64) {
        self.cap.store(cap, Ordering::Relaxed);
    }

    pub fn cap(&self) -> u64 {
        self.cap.load(Ordering::Relaxed)
    }

    pub fn used(&self) -> u64 {
        self.used.load(Ordering::Relaxed)
    }

    fn reserve(&self, n: u64) -> bool {
        let cap = self.cap();
        self.used.try_update(Ordering::AcqRel, Ordering::Acquire, |u| u.checked_add(n).filter(|t| *t <= cap)).is_ok()
    }

    fn unreserve(&self, n: u64) {
        let _ = self.used.try_update(Ordering::AcqRel, Ordering::Acquire, |u| Some(u.saturating_sub(n)));
    }

    /// Cobra `n` bytes si caben en el tope y estan concedidos.
    pub fn try_charge(&self, n: u64) -> bool {
        let Some(g) = self.grant.get() else { return self.reserve(n) };
        let mut h = g.held();
        if !self.reserve(n) {
            return false;
        }
        let need = self.used().saturating_sub(h.outside);
        let fits = g.cover(&mut h, need, self.cap());
        if !fits {
            self.unreserve(n);
        }
        fits
    }

    /// Devuelve `n` bytes cobrados, y el permiso que con ello sobre.
    pub fn release(&self, n: u64) {
        self.unreserve(n);
        self.settle();
    }

    /// Como [`MemoryBudget::try_charge`] para lo que cuenta en el tope pero no pide permiso, por tener su
    /// reserva aparte.
    pub fn try_charge_outside(&self, n: u64) -> bool {
        let Some(g) = self.grant.get() else { return self.reserve(n) };
        let mut h = g.held();
        let ok = self.reserve(n);
        if ok {
            h.outside += n;
        }
        ok
    }

    pub fn release_outside(&self, n: u64) {
        let Some(g) = self.grant.get() else { return self.unreserve(n) };
        let mut h = g.held();
        self.unreserve(n);
        h.outside = h.outside.saturating_sub(n);
    }

    /// Si `n` bytes mas caben en el tope y en lo concedido (pidiendolo), sin cobrarlos.
    pub fn can_charge(&self, n: u64) -> bool {
        let Some(want) = self.used().checked_add(n).filter(|t| *t <= self.cap()) else { return false };
        let Some(g) = self.grant.get() else { return true };
        let mut h = g.held();
        let need = want.saturating_sub(h.outside);
        g.cover(&mut h, need, self.cap())
    }

    /// Mientras dura la copia de un crecimiento estan a la vez lo viejo y lo nuevo (ya cobrado lo nuevo):
    /// se pide permiso tambien para los `old` bytes. Sin el se sigue: la copia puede fallar, y entonces el
    /// crecimiento tambien. Despues, [`MemoryBudget::settle`].
    pub fn cover_peak(&self, old: u64) {
        if let Some(g) = self.grant.get() {
            let mut h = g.held();
            let need = self.used().saturating_sub(h.outside).saturating_add(old);
            g.cover(&mut h, need, self.cap());
        }
    }

    /// Devuelve el permiso que sobre.
    pub fn settle(&self) {
        if let Some(g) = self.grant.get() {
            let mut h = g.held();
            let need = self.used().saturating_sub(h.outside);
            let target = need.checked_next_multiple_of(g.step).unwrap_or(u64::MAX).saturating_add(g.step).max(g.free);
            if target < h.total {
                h.total = target;
                g.who.lower(target);
            }
        }
    }
}

impl rsm_shmem::Budget for MemoryBudget {
    fn try_charge(&self, n: u64) -> bool {
        MemoryBudget::try_charge(self, n)
    }
    fn release(&self, n: u64) {
        MemoryBudget::release(self, n)
    }
}
