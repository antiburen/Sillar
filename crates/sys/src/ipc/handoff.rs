//! Los descriptores de las regiones compartidas en Linux. El numero que viaja dentro de un mensaje
//! no es un descriptor sino una ficha: la da quien comparte y quien recibe la cambia por el
//! descriptor que le llego por el canal. Asi un mensaje erroneo u hostil no puede senalar ningun
//! otro descriptor del receptor.
//!
//! Las fichas de un proceso son consecutivas, asi que por cada canal llegan siempre a mas: una
//! repetida no pasa. Solo las reparte el navegador y solo las recibe un hijo.

use std::collections::BTreeMap;
use std::io;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

/// Descriptores sin enviar (en quien comparte) o sin recoger (en quien recibe) por canal.
const MAX_PENDING: usize = 1024;
/// Marca de lo que un proceso se comparte a si mismo, para no chocar con lo que le llega.
const HERE: u64 = 1 << 63;

static NEXT: AtomicU64 = AtomicU64::new(1);
static SELF_SHARED: Mutex<BTreeMap<u64, OwnedFd>> = Mutex::new(BTreeMap::new());
/// Lo recibido por cada canal que sigue vivo.
static INBOXES: Mutex<Vec<Weak<Mutex<Received>>>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn full() -> io::Error {
    io::Error::new(io::ErrorKind::QuotaExceeded, "demasiados descriptores pendientes")
}

/// Lo compartido con el otro extremo de un canal, hasta que sale por el. `None`: canal cerrado.
#[derive(Debug)]
pub(super) struct Outbox(Mutex<Option<Vec<(u64, OwnedFd)>>>);

impl Outbox {
    pub(super) fn new() -> Outbox {
        Outbox(Mutex::new(Some(Vec::new())))
    }

    /// Deja `fd` para la siguiente escritura del canal y devuelve su ficha.
    pub(super) fn push(&self, fd: OwnedFd) -> io::Result<u64> {
        let mut queue = lock(&self.0);
        let queue = queue.as_mut().ok_or_else(|| io::Error::new(io::ErrorKind::NotConnected, "canal cerrado"))?;
        if queue.len() >= MAX_PENDING {
            return Err(full());
        }
        // Con el cerrojo puesto: el orden de la cola es el de las fichas.
        let token = NEXT.fetch_add(1, Ordering::Relaxed);
        queue.push((token, fd));
        Ok(token)
    }

    pub(super) fn take(&self) -> Vec<(u64, OwnedFd)> {
        lock(&self.0).as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// Cierra lo pendiente y no admite mas.
    pub(super) fn close(&self) {
        *lock(&self.0) = None;
    }
}

#[derive(Default)]
struct Received {
    last: u64,
    pending: BTreeMap<u64, OwnedFd>,
}

/// Lo llegado por un canal y aun sin recoger. Al soltarlo se cierra.
pub(super) struct Inbox(Arc<Mutex<Received>>);

impl Inbox {
    pub(super) fn new() -> Inbox {
        let inbox = Arc::new(Mutex::new(Received::default()));
        let mut all = lock(&INBOXES);
        all.retain(|w| w.strong_count() > 0);
        all.push(Arc::downgrade(&inbox));
        Inbox(inbox)
    }

    /// Guarda lo que llego con `token`. Error: lo que el otro extremo ha hecho mal.
    pub(super) fn put(&self, token: u64, fd: OwnedFd) -> Result<(), &'static str> {
        let mut r = lock(&self.0);
        if token <= r.last || token >= HERE {
            return Err("ficha de descriptor repetida o fuera de orden");
        }
        if r.pending.len() >= MAX_PENDING {
            return Err("demasiados descriptores sin recoger");
        }
        r.last = token;
        r.pending.insert(token, fd);
        Ok(())
    }
}

/// Comparte `fd` con este mismo proceso.
pub(super) fn share_here(fd: OwnedFd) -> io::Result<u64> {
    let mut mine = lock(&SELF_SHARED);
    if mine.len() >= MAX_PENDING {
        return Err(full());
    }
    let token = HERE | NEXT.fetch_add(1, Ordering::Relaxed);
    mine.insert(token, fd);
    Ok(token)
}

/// El descriptor de `token`. Cada ficha se recoge una sola vez.
pub(super) fn take(token: u64) -> io::Result<OwnedFd> {
    let fd = if token & HERE != 0 {
        lock(&SELF_SHARED).remove(&token)
    } else {
        lock(&INBOXES).iter().filter_map(Weak::upgrade).find_map(|inbox| lock(&inbox).pending.remove(&token))
    };
    fd.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ficha de descriptor desconocida o ya recogida"))
}
