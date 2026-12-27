//! Lo que el renderer sabe de un manejador sincrono cuyo archivo nadie mas puede cambiar
//! (`readwrite`, que es exclusivo, y `read-only`, que solo convive con otros que no escriben): su
//! tamano y los bloques leidos. Las escrituras que no cambian el tamano se mandan sin esperar la
//! respuesta: el navegador las atiende antes que nada de lo que se le pida despues, y lo guardado
//! aqui ya las lleva.
//!
//! El fallo de una escritura que no se espero se guarda y sale una vez, en la siguiente llamada que
//! segun la norma puede darlo (`write`, `truncate`, `flush`), y lo guardado de ese archivo se
//! olvida. `close` no puede fallar.
//!
//! Entre todos los manejadores del proceso, lo guardado y lo que va sin contestar no pasan de
//! [`TOTAL`]; al llegar se suelta el bloque usado hace mas tiempo.

use sillar_webapi_host::fsaccess::{BLOCK, FsAnswer, FsCall, FsError, Posted};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Lo mas que guarda el proceso, contando lo que va sin contestar.
const TOTAL: usize = 32 << 20;
/// Escrituras sin contestar, y sus bytes.
const MAX_POSTED: usize = 64;
const MAX_POSTED_BYTES: usize = 8 << 20;
/// Una lectura mayor va directa, sin guardarse.
const DIRECT: usize = 256 << 10;
/// Bloques que se adelantan como mucho leyendo seguido.
const AHEAD: u64 = 16;
/// Lo mas que va en un mensaje.
pub(crate) const CHUNK: usize = 1 << 20;
const B: u64 = BLOCK as u64;

/// El navegador, como lo ve un manejador.
pub(crate) trait Browser {
    /// Pide y espera la respuesta.
    fn ask(&self, call: FsCall) -> Result<FsAnswer, FsError>;
    /// Manda sin esperar (ver `ThreadServices::fs_post`).
    fn post(&self, call: FsCall, done: Posted) -> Result<(), FsCall>;
    /// El worker se esta cerrando.
    fn closing(&self) -> bool;
}

/// Por que falla una operacion: lo contesto el navegador a ella, o es el fallo guardado de una
/// escritura anterior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    Now(FsError),
    Lost(FsError),
}

struct Block {
    data: Box<[u8]>,
    /// Cuando se uso por ultima vez.
    used: u64,
}

/// Lo guardado por todos los manejadores del proceso y lo que va sin contestar.
struct Store {
    /// Por archivo y numero de bloque.
    blocks: BTreeMap<(u64, u64), Block>,
    /// Por el ultimo uso: el primero es el que hace mas que no se usa.
    ages: BTreeMap<u64, (u64, u64)>,
    held: usize,
    posted: usize,
    posted_bytes: usize,
    clock: u64,
}

impl Store {
    const fn new() -> Store {
        Store { blocks: BTreeMap::new(), ages: BTreeMap::new(), held: 0, posted: 0, posted_bytes: 0, clock: 0 }
    }

    fn has(&self, file: u64, block: u64) -> bool {
        self.blocks.contains_key(&(file, block))
    }

    /// Copia a `out` lo guardado del bloque desde `skip`; `None` si no esta.
    fn copy(&mut self, file: u64, block: u64, skip: usize, out: &mut [u8]) -> Option<usize> {
        let b = self.blocks.get_mut(&(file, block))?;
        let from = b.data.get(skip..).filter(|d| !d.is_empty())?;
        let n = from.len().min(out.len());
        out[..n].copy_from_slice(&from[..n]);
        self.clock += 1;
        self.ages.remove(&b.used);
        b.used = self.clock;
        self.ages.insert(b.used, (file, block));
        Some(n)
    }

    /// Suelta lo usado hace mas tiempo hasta que quepan `extra` bytes mas. `false`: no caben.
    fn make_room(&mut self, extra: usize) -> bool {
        while self.held + self.posted_bytes + extra > TOTAL {
            let Some((_, key)) = self.ages.pop_first() else { return false };
            if let Some(b) = self.blocks.remove(&key) {
                self.held -= b.data.len();
            }
        }
        true
    }

    fn put(&mut self, file: u64, block: u64, data: &[u8]) {
        self.remove(file, block);
        if !self.make_room(data.len()) {
            return;
        }
        self.clock += 1;
        self.held += data.len();
        self.ages.insert(self.clock, (file, block));
        self.blocks.insert((file, block), Block { data: data.into(), used: self.clock });
    }

    /// Lo escrito en `at`, que no pasa del final del archivo, en los bloques que esten.
    fn patch(&mut self, file: u64, at: u64, data: &[u8]) {
        let end = at + data.len() as u64;
        for (&(_, block), b) in self.blocks.range_mut((file, at / B)..=(file, end / B)) {
            let start = block * B;
            let (from, to) = (at.max(start), end.min(start + b.data.len() as u64));
            if from < to {
                b.data[(from - start) as usize..(to - start) as usize].copy_from_slice(&data[(from - at) as usize..(to - at) as usize]);
            }
        }
    }

    fn remove(&mut self, file: u64, block: u64) {
        if let Some(b) = self.blocks.remove(&(file, block)) {
            self.ages.remove(&b.used);
            self.held -= b.data.len();
        }
    }

    /// Olvida los bloques de `file` desde `block`.
    fn drop_from(&mut self, file: u64, block: u64) {
        let gone: Vec<u64> = self.blocks.range((file, block)..=(file, u64::MAX)).map(|(&(_, b), _)| b).collect();
        gone.into_iter().for_each(|b| self.remove(file, b));
    }
}

static STORE: Mutex<Store> = Mutex::new(Store::new());
/// Avisa cuando algo de lo mandado sin esperar deja de estar en vuelo.
static ROOM: Condvar = Condvar::new();
static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// El sitio que ocupa una escritura mientras no se contesta.
struct InFlight(usize);

impl Drop for InFlight {
    fn drop(&mut self) {
        let mut s = store();
        s.posted -= 1;
        s.posted_bytes -= self.0;
        drop(s);
        ROOM.notify_all();
    }
}

/// Un manejador sincrono cuyo archivo solo puede cambiar el mismo (o nadie).
pub(crate) struct File {
    handle: u64,
    /// Con el que se guardan sus bloques, unico en el proceso.
    id: u64,
    size: u64,
    /// Donde acabo la ultima lectura y cuanto se adelanta.
    next: u64,
    ahead: u64,
    lost: Arc<Mutex<Option<FsError>>>,
}

impl Drop for File {
    fn drop(&mut self) {
        store().drop_from(self.id, 0);
    }
}

fn data(answer: FsAnswer) -> Result<Vec<u8>, Fail> {
    match answer {
        FsAnswer::Data(data) => Ok(data),
        _ => Err(Fail::Now(FsError::InvalidState)),
    }
}

impl File {
    pub(crate) fn new(handle: u64, size: u64) -> File {
        File { handle, id: NEXT_FILE.fetch_add(1, Ordering::Relaxed), size, next: 0, ahead: 0, lost: Arc::default() }
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    /// El fallo guardado, una sola vez.
    fn take_lost(&self) -> Option<Fail> {
        self.lost.lock().unwrap_or_else(PoisonError::into_inner).take().map(Fail::Lost)
    }

    fn refresh_size(&mut self, b: &dyn Browser) {
        if let Ok(FsAnswer::Size(n)) = b.ask(FsCall::AccessSize { handle: self.handle }) {
            self.size = n;
        }
    }

    pub(crate) fn read(&mut self, b: &dyn Browser, out: &mut [u8], at: u64) -> Result<usize, Fail> {
        let len = (out.len() as u64).min(self.size.saturating_sub(at)) as usize;
        if len == 0 {
            return Ok(0);
        }
        let out = &mut out[..len];
        self.ahead = if at == self.next { (self.ahead * 2).clamp(1, AHEAD) } else { 0 };
        self.next = at + len as u64;
        let mut done = 0;
        if len > DIRECT {
            while done < len {
                let want = (len - done).min(CHUNK);
                let call = FsCall::AccessRead { handle: self.handle, offset: at + done as u64, len: want as u32 };
                let got = data(b.ask(call).map_err(Fail::Now)?)?;
                let n = got.len().min(want);
                out[done..done + n].copy_from_slice(&got[..n]);
                done += n;
                if n < want {
                    break;
                }
            }
            return Ok(done);
        }
        let last = (at + len as u64 - 1) / B;
        while done < len {
            let pos = at + done as u64;
            let (block, skip) = (pos / B, (pos % B) as usize);
            if let Some(n) = store().copy(self.id, block, skip, &mut out[done..]) {
                done += n;
                continue;
            }
            // Lo que falta de aqui al final de lo pedido, y algo mas si se lee seguido.
            let mut end = block + 1;
            {
                let s = store();
                while end <= last && !s.has(self.id, end) {
                    end += 1;
                }
            }
            if end > last {
                end += self.ahead;
            }
            let start = block * B;
            let want = (end * B).min(self.size) - start;
            let got = data(b.ask(FsCall::AccessRead { handle: self.handle, offset: start, len: want as u32 }).map_err(Fail::Now)?)?;
            let got = &got[..got.len().min(want as usize)];
            let Some(from) = got.get(skip..).filter(|d| !d.is_empty()) else { break };
            let n = from.len().min(len - done);
            out[done..done + n].copy_from_slice(&from[..n]);
            done += n;
            let mut s = store();
            for (i, piece) in (block..).zip(got.chunks(BLOCK)) {
                // Solo bloques enteros, o el ultimo del archivo.
                if piece.len() as u64 == B.min(self.size - i * B) {
                    s.put(self.id, i, piece);
                }
            }
            if got.len() < want as usize {
                break;
            }
        }
        Ok(done)
    }

    /// Escribe `bytes` en `at`.
    pub(crate) fn write(&mut self, b: &dyn Browser, bytes: &[u8], at: u64) -> Result<(), Fail> {
        if let Some(lost) = self.take_lost() {
            return Err(lost);
        }
        let end = at.checked_add(bytes.len() as u64).ok_or(Fail::Now(FsError::Quota))?;
        if !bytes.is_empty() && end <= self.size {
            for (i, chunk) in bytes.chunks(CHUNK).enumerate() {
                let offset = at + (i * CHUNK) as u64;
                // Antes de mandar: lo que se lea desde ya tiene que verlo.
                store().patch(self.id, offset, chunk);
                if let Err(e) = self.send(b, offset, chunk) {
                    store().drop_from(self.id, 0);
                    return Err(Fail::Now(e));
                }
            }
            return Ok(());
        }
        // Cambia el tamano: se espera, que la cuota la sabe el navegador. Lo guardado desde donde
        // se escribe, o desde el final de antes, deja de valer.
        store().drop_from(self.id, at.min(self.size) / B);
        let mut done = 0;
        loop {
            let want = (bytes.len() - done).min(CHUNK);
            let call = FsCall::AccessWrite { handle: self.handle, offset: at + done as u64, data: bytes[done..done + want].to_vec() };
            if let Err(e) = b.ask(call) {
                // Puede haber quedado algo escrito.
                self.refresh_size(b);
                return Err(Fail::Now(e));
            }
            done += want;
            if done >= bytes.len() {
                break;
            }
        }
        if !bytes.is_empty() {
            self.size = self.size.max(end);
        }
        Ok(())
    }

    /// Manda una escritura sin esperarla, haciendo sitio antes.
    fn send(&self, b: &dyn Browser, offset: u64, chunk: &[u8]) -> Result<(), FsError> {
        let n = chunk.len();
        {
            let mut s = store();
            while s.posted >= MAX_POSTED || s.posted_bytes + n > MAX_POSTED_BYTES {
                if b.closing() {
                    return Err(FsError::InvalidState);
                }
                s = ROOM.wait_timeout(s, Duration::from_millis(20)).unwrap_or_else(PoisonError::into_inner).0;
            }
            s.make_room(n);
            s.posted += 1;
            s.posted_bytes += n;
        }
        let slot = InFlight(n);
        let (lost, id) = (self.lost.clone(), self.id);
        let done: Posted = Box::new(move |why| {
            if let Some(why) = why {
                lost.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(why);
                store().drop_from(id, 0);
            }
            drop(slot);
        });
        let call = FsCall::AccessWrite { handle: self.handle, offset, data: chunk.to_vec() };
        match b.post(call, done) {
            Ok(()) => Ok(()),
            Err(call) => b.ask(call).map(drop),
        }
    }

    pub(crate) fn truncate(&mut self, b: &dyn Browser, size: u64) -> Result<(), Fail> {
        if let Some(lost) = self.take_lost() {
            return Err(lost);
        }
        store().drop_from(self.id, 0);
        match b.ask(FsCall::AccessTruncate { handle: self.handle, size }) {
            Ok(_) => {
                self.size = size;
                Ok(())
            }
            Err(e) => {
                self.refresh_size(b);
                Err(Fail::Now(e))
            }
        }
    }

    /// No vuelve hasta que lo escrito esta en disco; si algo de ello se perdio, falla.
    pub(crate) fn flush(&mut self, b: &dyn Browser) -> Result<(), Fail> {
        // Las respuestas de lo mandado antes llegan antes que esta.
        let flushed = b.ask(FsCall::AccessFlush { handle: self.handle });
        match self.take_lost() {
            Some(lost) => Err(lost),
            None => flushed.map(drop).map_err(Fail::Now),
        }
    }
}

#[cfg(test)]
mod tests;
