//! El hilo que atiende los archivos privados de los renderers: un motor por perfil. Lo que espera
//! al disco (`fsync`, copias) va a otros hilos, para que un origen no pare a los demas. El hilo se
//! crea con la primera peticion (o al abrir un perfil que ya guarda algo).

use crate::Client;
use crate::OriginKey;
use crate::engine::{Done, Engine, Limits, Reply, SiteUsage, UsageSink};
use sillar_files::Readers;
use sillar_protocol::{FsCall, RequestId};
use sillar_store::Cipher;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Bytes por atender de un renderer, como mucho: un script manda un trozo y espera.
const MAX_QUEUED_BYTES: usize = 32 << 20;
/// Y peticiones.
const MAX_QUEUED_CALLS: usize = 4096;
/// Lo que puede tardar en llegar al disco lo que no pide cerrarse.
const SYNC_AFTER: Duration = Duration::from_secs(1);
/// Lo que cada pasada dedica a ello antes de volver a atender, por motor.
const SYNC_MOST: Duration = Duration::from_millis(25);

/// Entropia propia de DPAPI: lo sellado aqui no lo abre otro almacen.
const ENTROPY: &[u8] = b"sillar-origin-files-v1";

struct Dpapi;
impl Cipher for Dpapi {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        sillar_crypto::seal::protect(plain, ENTROPY).ok()
    }
    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        sillar_crypto::seal::unprotect(sealed, ENTROPY).ok()
    }
    fn lost(&self, path: &Path, data: &[u8]) -> bool {
        sillar_sys::replace::lost(path, data)
    }
    fn found(&self, path: &Path) {
        sillar_sys::replace::found(path);
    }
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;
/// Que origenes se borran: particion, origen y segundo de su ultimo cambio.
pub type Goes = Box<dyn Fn(&str, &str, i64) -> bool + Send>;

#[derive(Default)]
struct Queued {
    bytes: AtomicUsize,
    calls: AtomicUsize,
}

enum Msg {
    Call { incognito: bool, client: Client, key: OriginKey, request: RequestId, call: FsCall, queued: Arc<Queued> },
    Done { incognito: bool, owner: u32, done: Done },
    Gone { client: Client },
    GoneHost { host: u32 },
    Forget { incognito: bool, key: OriginKey },
    Clear { incognito: bool, goes: Option<Goes> },
    Usage { incognito: bool, sink: UsageSink, site: SiteUsage },
    ForgetIncognito,
    Stop,
}

fn cost(call: &FsCall) -> usize {
    match call {
        FsCall::Write { data, .. } | FsCall::AccessWrite { data, .. } => data.0.len(),
        _ => 0,
    }
}

struct Thread {
    tx: Sender<Msg>,
    replies: Receiver<Reply>,
    handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct Hub {
    /// `OriginFiles` del perfil; sin ella, todo en memoria.
    dir: Option<(PathBuf, bool)>,
    /// Como contar lo que se usa, hasta que haya hilo.
    usage: [Option<(UsageSink, SiteUsage)>; 2],
    thread: Option<Thread>,
    wake: Arc<Mutex<Option<Wake>>>,
    queued: HashMap<u32, Arc<Queued>>,
    /// Los que han pedido algo y aun no se han ido.
    clients: HashSet<Client>,
    limits: Limits,
}

struct Worker {
    engines: [Engine; 2],
    limits: Limits,
    out: Sender<Reply>,
    tx: Sender<Msg>,
    readers: Readers,
    wake: Arc<Mutex<Option<Wake>>>,
}

impl Worker {
    /// Saca las respuestas y reparte los trabajos del motor `incognito`.
    fn pump(&mut self, incognito: bool) {
        let engine = &mut self.engines[usize::from(incognito)];
        let jobs = std::mem::take(&mut engine.jobs);
        let replies = std::mem::take(&mut engine.out);
        let woke = !replies.is_empty();
        for r in replies {
            let _ = self.out.send(r);
        }
        if woke && let Some(w) = self.wake.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
            w();
        }
        for (owner, job) in jobs {
            if self.readers.available() {
                let tx = self.tx.clone();
                self.readers.run(owner, move || {
                    let _ = tx.send(Msg::Done { incognito, owner, done: job() });
                });
            } else {
                let done = job();
                self.engines[usize::from(incognito)].finish(owner, done);
                self.pump(incognito);
            }
        }
    }

    fn run(mut self, jobs: Receiver<Msg>) {
        let mut synced = Instant::now();
        let mut dirty = false;
        loop {
            let msg = if dirty {
                match jobs.recv_timeout(SYNC_AFTER) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match jobs.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                }
            };
            match msg {
                Some(Msg::Stop) => break,
                Some(m) => {
                    self.handle(m);
                    dirty = true;
                }
                None => {}
            }
            if dirty && synced.elapsed() >= SYNC_AFTER {
                let mut left = false;
                for engine in &mut self.engines {
                    left |= engine.idle(SYNC_MOST);
                }
                self.pump(false);
                synced = Instant::now();
                dirty = left || self.engines.iter().any(Engine::pending);
            }
        }
        for engine in &mut self.engines {
            engine.idle(Duration::MAX);
            // Lo que quede por borrar, antes de salir.
            std::mem::take(&mut engine.jobs).into_iter().for_each(|(_, job)| drop(job()));
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Call { incognito, client, key, request, call, queued } => {
                let bytes = cost(&call);
                self.engines[usize::from(incognito)].call(client, &key, request, call);
                queued.bytes.fetch_sub(bytes, Ordering::Relaxed);
                queued.calls.fetch_sub(1, Ordering::Relaxed);
                self.pump(incognito);
            }
            Msg::Done { incognito, owner, done } => {
                self.engines[usize::from(incognito)].finish(owner, done);
                self.pump(incognito);
            }
            Msg::Gone { client } => self.engines.iter_mut().for_each(|e| e.gone(client)),
            Msg::GoneHost { host } => self.engines.iter_mut().for_each(|e| e.gone_host(host)),
            Msg::Forget { incognito, key } => self.engines[usize::from(incognito)].forget(&key),
            Msg::Clear { incognito, goes } => {
                let engine = &mut self.engines[usize::from(incognito)];
                match goes {
                    Some(goes) => engine.clear(&*goes),
                    None => engine.clear_all(),
                }
            }
            Msg::Usage { incognito, sink, site } => self.engines[usize::from(incognito)].set_usage(sink, site),
            Msg::ForgetIncognito => self.engines[1] = Engine::memory(self.limits),
            Msg::Stop => {}
        }
    }
}

impl Hub {
    pub fn new() -> Hub {
        Hub::default()
    }

    /// Otros topes (pruebas); antes de la primera peticion.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    /// Como despertar al broker cuando hay respuestas.
    pub fn set_waker(&mut self, wake: Wake) {
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(wake);
    }

    /// El perfil normal guarda en `dir` (con el indice sellado si `encrypt`).
    pub fn open_profile(&mut self, dir: &Path, encrypt: bool) {
        // Sin sellado no se monta el disco: lo del perfil se queda en memoria, y lo que hubiera, como esta.
        if encrypt && !sillar_crypto::seal::available() {
            return;
        }
        self.dir = Some((dir.to_path_buf(), encrypt));
        // Lo ya guardado cuenta desde el principio.
        if dir.is_dir() {
            self.start();
        }
    }

    /// A quien contar lo de cada origen del perfil y como saber lo de su sitio.
    pub fn set_usage(&mut self, incognito: bool, sink: UsageSink, site: SiteUsage) {
        match &self.thread {
            Some(t) => {
                let _ = t.tx.send(Msg::Usage { incognito, sink, site });
            }
            None => self.usage[usize::from(incognito)] = Some((sink, site)),
        }
        if !incognito && self.dir.as_ref().is_some_and(|d| d.0.is_dir()) {
            self.start();
        }
    }

    fn start(&mut self) -> Option<&Thread> {
        if self.thread.is_none() {
            let (tx, jobs) = channel();
            let (out, replies) = channel();
            let limits = self.limits;
            let normal = match &self.dir {
                Some((dir, encrypt)) => {
                    let cipher: Option<Arc<dyn Cipher>> = if *encrypt { Some(Arc::new(Dpapi)) } else { None };
                    Engine::disk(dir, cipher, limits)
                }
                None => Engine::memory(limits),
            };
            let worker =
                Worker { engines: [normal, Engine::memory(limits)], limits, out, tx: tx.clone(), readers: Readers::default(), wake: self.wake.clone() };
            for (incognito, usage) in self.usage.iter_mut().enumerate() {
                if let Some((sink, site)) = usage.take() {
                    let _ = tx.send(Msg::Usage { incognito: incognito == 1, sink, site });
                }
            }
            let handle = std::thread::Builder::new().name("sillar-opfs".into()).spawn(move || worker.run(jobs)).ok()?;
            self.thread = Some(Thread { tx, replies, handle: Some(handle) });
        }
        self.thread.as_ref()
    }

    fn send(&self, m: Msg) {
        if let Some(t) = &self.thread {
            let _ = t.tx.send(m);
        }
    }

    /// Lo que `client` pide de `key`. `false`: tiene demasiado sin atender (o no hay hilo).
    #[must_use]
    pub fn call(&mut self, incognito: bool, client: Client, key: OriginKey, request: RequestId, call: FsCall) -> bool {
        if self.start().is_none() {
            return false;
        }
        let queued = self.queued.entry(client.host).or_default().clone();
        let bytes = cost(&call);
        if queued.bytes.load(Ordering::Relaxed) + bytes > MAX_QUEUED_BYTES || queued.calls.load(Ordering::Relaxed) >= MAX_QUEUED_CALLS {
            return false;
        }
        queued.bytes.fetch_add(bytes, Ordering::Relaxed);
        queued.calls.fetch_add(1, Ordering::Relaxed);
        self.clients.insert(client);
        self.send(Msg::Call { incognito, client, key, request, call, queued });
        true
    }

    /// Las respuestas que hay.
    pub fn replies(&mut self) -> Vec<Reply> {
        self.thread.as_ref().map_or_else(Vec::new, |t| t.replies.try_iter().collect())
    }

    /// Suelta lo que tenian los documentos que ya no cumplen `live`.
    pub fn retain(&mut self, live: impl Fn(Client) -> bool) {
        let gone: Vec<Client> = self.clients.iter().filter(|c| !live(**c)).copied().collect();
        for client in gone {
            self.clients.remove(&client);
            self.send(Msg::Gone { client });
        }
    }

    /// El renderer `host` se fue.
    pub fn gone_host(&mut self, host: u32) {
        self.queued.remove(&host);
        if self.clients.iter().any(|c| c.host == host) {
            self.clients.retain(|c| c.host != host);
            self.send(Msg::GoneHost { host });
        }
    }

    /// Borra lo del origen.
    pub fn forget(&mut self, incognito: bool, key: OriginKey) {
        if !incognito && self.dir.as_ref().is_some_and(|d| d.0.is_dir()) {
            self.start();
        }
        self.send(Msg::Forget { incognito, key });
    }

    /// Borra los origenes que cumplen `goes`; sin ella, todo.
    pub fn clear(&mut self, incognito: bool, goes: Option<Goes>) {
        if !incognito && self.dir.as_ref().is_some_and(|d| d.0.is_dir()) {
            self.start();
        }
        self.send(Msg::Clear { incognito, goes });
    }

    /// Se cerro la sesion de incognito.
    pub fn forget_incognito(&mut self) {
        self.send(Msg::ForgetIncognito);
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        if let Some(mut t) = self.thread.take() {
            let _ = t.tx.send(Msg::Stop);
            if let Some(h) = t.handle.take() {
                let _ = h.join();
            }
        }
    }
}
