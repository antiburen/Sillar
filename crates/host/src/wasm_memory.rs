//! La memoria de WebAssembly que el navegador concede a cada renderer por encima de la que no pide
//! permiso ([`WASM_FREE_BYTES`]): con tope por proceso y entre todos, y con el job del proceso a la par.
//! El renderer es hostil: lo mas que consigue con lo que mande es un «no».

use sillar_protocol::{ToBrowser, ToRenderer, WASM_FREE_BYTES};
use sillar_sys::ipc::IpcError;
use sillar_sys::sandbox::SandboxedProcess;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

/// Los topes y lo concedido entre todos los procesos.
pub(crate) struct Ledger {
    each: u64,
    all: u64,
    sum: Mutex<u64>,
}

/// Lo concedido a un proceso; al soltarlo se devuelve.
pub(crate) struct Grant {
    ledger: Arc<Ledger>,
    /// Bytes concedidos (0: solo lo libre). Solo cambia con la suma tomada.
    total: AtomicU64,
}

impl Ledger {
    pub(crate) fn new(each: u64, all: u64) -> Arc<Ledger> {
        Arc::new(Ledger { each, all, sum: Mutex::new(0) })
    }

    pub(crate) fn sum(&self) -> MutexGuard<'_, u64> {
        self.sum.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Grant {
    pub(crate) fn new(ledger: Arc<Ledger>) -> Grant {
        Grant { ledger, total: AtomicU64::new(0) }
    }

    /// Que lo concedido pase a `total` bytes. `apply` pone al proceso lo que pasa de lo libre; si al
    /// subir falla, no se concede.
    pub(crate) fn set(&self, total: u64, apply: impl FnOnce(u64) -> bool) -> bool {
        let new = if total > WASM_FREE_BYTES { total } else { 0 };
        let mut sum = self.ledger.sum();
        let old = self.total.load(Ordering::Relaxed);
        let others = sum.saturating_sub(old);
        if new > old && (new > self.ledger.each || others.checked_add(new).is_none_or(|s| s > self.ledger.all)) {
            return false;
        }
        if new == old {
            return true;
        }
        if !apply(new.saturating_sub(WASM_FREE_BYTES)) && new > old {
            return false;
        }
        *sum = others + new;
        self.total.store(new, Ordering::Relaxed);
        true
    }

    /// Bytes concedidos por encima de lo libre.
    pub(crate) fn extra(&self) -> u64 {
        self.total.load(Ordering::Relaxed).saturating_sub(WASM_FREE_BYTES)
    }

    /// En el hilo que lee del renderer, sin esperar a nadie: si lo leido es una peticion de memoria, la
    /// atiende y devuelve la respuesta, si la pide (`Some`); lo demas sigue su camino (`None`). Con un
    /// canal roto, lo concedido queda libre. `base`: el limite del job sin nada concedido.
    pub(crate) fn serve(&self, read: &Result<Vec<u8>, IpcError>, process: &Weak<SandboxedProcess>, base: usize) -> Option<Option<Vec<u8>>> {
        let Ok(data) = read else {
            self.set(0, |_| true);
            return None;
        };
        if !ToBrowser::is_wasm_memory(data) {
            return None;
        }
        // La que no se puede leer sigue su camino, que la trata como tal.
        let Ok(ToBrowser::WasmMemory { id, total }) = ToBrowser::decode(data) else { return None };
        let granted = self.set(total, |extra| {
            let limit = usize::try_from(extra).ok().and_then(|e| base.checked_add(e));
            process.upgrade().zip(limit).is_some_and(|(p, limit)| p.set_memory_limit(limit).is_ok())
        });
        Some((id != 0).then(|| ToRenderer::WasmMemoryReply { id, granted }.encode()))
    }
}

impl Drop for Grant {
    fn drop(&mut self) {
        let mut sum = self.ledger.sum();
        *sum = sum.saturating_sub(self.total.load(Ordering::Relaxed));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn ask(g: &Grant, total: u64) -> bool {
        g.set(total, |_| true)
    }

    #[test]
    fn each_process_and_all_of_them_have_a_ceiling() {
        let ledger = Ledger::new(1024 * MB, 1536 * MB);
        let (a, b) = (Grant::new(ledger.clone()), Grant::new(ledger.clone()));
        assert!(ask(&a, 512 * MB));
        assert!(ask(&a, 1024 * MB));
        assert!(!ask(&a, 1280 * MB), "pasa del tope del proceso");
        assert!(ask(&b, 512 * MB));
        assert!(!ask(&b, 768 * MB), "pasa del tope de todos");
        assert_eq!((a.extra(), b.extra(), *ledger.sum()), (768 * MB, 256 * MB, 1536 * MB));
        drop(a);
        assert!(ask(&b, 1024 * MB), "lo del que se fue queda libre");
        drop(b);
        assert_eq!(*ledger.sum(), 0);
    }

    #[test]
    fn a_lying_renderer_only_gets_noes() {
        let ledger = Ledger::new(1024 * MB, 2048 * MB);
        let g = Grant::new(ledger.clone());
        for _ in 0..1000 {
            assert!(!ask(&g, u64::MAX));
            assert!(!ask(&g, 1025 * MB));
        }
        assert_eq!((g.extra(), *ledger.sum()), (0, 0));
        assert!(ask(&g, 768 * MB));
        // Devolver mas de lo que tiene solo lo deja sin nada.
        assert!(ask(&g, 0));
        assert!(ask(&g, 0));
        assert_eq!((g.extra(), *ledger.sum()), (0, 0));
        // Una subida que el sistema no admite no se concede ni se apunta.
        assert!(!g.set(768 * MB, |_| false));
        assert_eq!((g.extra(), *ledger.sum()), (0, 0));
    }
}
