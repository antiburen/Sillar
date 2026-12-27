//! El almacen de registros en su propio hilo: abrirlo, leer y guardar tocan el disco, esperan a
//! que escriba y descifran, y con eso la ventana no se puede parar. Todo pasa por una cola, en
//! orden: lo que se pide despues ve lo de antes. Lo que se guarda se deja y no se espera.
//!
//! De un origen sin nada guardado no se pregunta ni se espera al hilo: basta la lista de nombres,
//! que se hace al abrir. Lo que no se haya pedido se mira despues, un archivo cada vez y con la cola
//! siempre por delante: quien navega no espera al barrido.

use super::store::{Store, base_name, bases};
use sillar_idb::disk::Cipher;
use sillar_idb::tlv::Item;
use sillar_sw::Key;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Lo que el barrido deja al arranque antes de empezar, y entre un archivo y otro.
const SWEEP_AFTER: Duration = Duration::from_secs(2);
const SWEEP_PAUSE: Duration = Duration::from_millis(5);

type Job = Box<dyn FnOnce(&mut Store) + Send>;

pub struct Disk {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
    /// Los principios de los nombres que habia al abrir y de lo guardado desde entonces.
    listed: HashSet<String>,
}

impl Disk {
    /// Abre el almacen de `dir` en su hilo, sin esperarlo; `found` recibe lo que ocupa cada clave
    /// segun se lee. `None` si el sistema no da otro hilo.
    pub fn open(dir: &Path, cipher: Option<Arc<dyn Cipher>>, found: impl Fn(&Key, u64) + Send + 'static) -> Option<Disk> {
        let (jobs, queue) = channel::<Job>();
        // Aqui y no en el hilo: en una maquina cargada arrancarlo tarda mas que listar, y quien
        // navega no tiene que esperarlo para saber que no hay nada.
        let listed = bases(dir);
        let dir = dir.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("sw-disk".into())
            .spawn(move || {
                let mut store = Store::open(&dir, cipher);
                store.on_entry(found);
                // Una hora fija, no una espera: la cola no retrasa el barrido para siempre.
                let mut next = Instant::now() + SWEEP_AFTER;
                loop {
                    let job = if store.has_unseen() {
                        match queue.recv_timeout(next.saturating_duration_since(Instant::now())) {
                            Ok(job) => job,
                            Err(RecvTimeoutError::Timeout) => {
                                store.step();
                                store.trim();
                                next = Instant::now() + SWEEP_PAUSE;
                                continue;
                            }
                            Err(RecvTimeoutError::Disconnected) => break,
                        }
                    } else {
                        let Ok(job) = queue.recv() else { break };
                        job
                    };
                    job(&mut store);
                    // Lo pedido pudo ser lo ultimo que faltaba por mirar.
                    store.trim();
                }
            })
            .ok()?;
        Some(Disk { jobs: Some(jobs), thread: Some(thread), listed })
    }

    /// Si puede haber algo guardado de `key`, sin esperar.
    pub fn may_have(&self, key: &Key) -> bool {
        self.listed.contains(&base_name(key))
    }

    /// Lo guardado de `key`, despues de lo que ya esta en la cola.
    pub fn load(&self, key: &Key) -> Vec<Item> {
        if !self.may_have(key) {
            return Vec::new();
        }
        let key = key.clone();
        self.ask(move |s| s.load(&key))
    }

    /// Deja en la cola borrar lo de `key`, si hay algo.
    pub fn forget(&self, key: Key) {
        if self.may_have(&key) {
            self.post(move |s| s.remove(&key));
        }
    }

    /// Deja en la cola recortar a los topes, sin quitar lo de `open`.
    pub fn keep_within(&self, open: HashSet<Key>) {
        self.post(move |s| s.keep_within(open));
    }

    /// Deja en la cola guardar lo de `key`.
    pub fn save(&mut self, key: Key, items: Vec<Item>) {
        self.listed.insert(base_name(&key));
        self.post(move |s| s.save(&key, &items));
    }

    /// Deja `job` en la cola.
    pub fn post(&self, job: impl FnOnce(&mut Store) + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Box::new(job));
        }
    }

    /// Lo que conteste `job`, despues de lo que ya esta en la cola. Si el hilo ya no esta, lo de
    /// no haber nada.
    pub fn ask<T: Default + Send + 'static>(&self, job: impl FnOnce(&mut Store) -> T + Send + 'static) -> T {
        let (answer, got) = channel();
        self.post(move |s| {
            let _ = answer.send(job(s));
        });
        got.recv().unwrap_or_default()
    }

    /// Espera a que lo de la cola este hecho.
    pub fn sync(&self) {
        self.ask(|_| ());
    }
}

/// Lo que quede en la cola se hace antes de soltarlo.
impl Drop for Disk {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_idb::tlv::Item;

    /// Guardar no espera al disco, y lo que se pide despues ve lo guardado.
    #[test]
    fn guardar_no_espera_y_va_en_orden() {
        let dir = std::env::temp_dir().join(format!("sillar-sw-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let key = ("https://a.example".to_string(), "https://a.example".to_string());
        let disk = Disk::open(&dir, None, |_, _| {}).expect("un hilo");
        // El disco se queda parado hasta que la prueba lo suelte.
        let (go, stopped) = channel::<()>();
        disk.post(move |_| {
            let _ = stopped.recv();
        });
        let (saved, items) = (key.clone(), vec![Item::str("uno")]);
        disk.post(move |s| s.save(&saved, &items));
        assert!(!dir.exists(), "guardar ha esperado al disco");
        go.send(()).expect("el hilo sigue");
        let asked = key.clone();
        assert_eq!(disk.ask(move |s| s.load(&asked)), vec![Item::str("uno")]);
        let gone = key.clone();
        disk.post(move |s| s.remove(&gone));
        let last = key.clone();
        disk.post(move |s| s.save(&last, &[Item::str("dos")]));
        drop(disk);
        let mut store = Store::open(&dir, None);
        assert_eq!(store.load(&key), vec![Item::str("dos")], "lo de la cola se ha perdido al soltarlo");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// De lo que no tiene nada guardado no se pregunta al hilo del disco, aunque este parado.
    #[test]
    fn sin_nada_guardado_no_se_espera() {
        let dir = std::env::temp_dir().join(format!("sillar-sw-disk-nada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let key = |o: &str| (o.to_string(), o.to_string());
        Store::open(&dir, None).save(&key("https://a.example"), &[Item::str("uno")]);
        let mut disk = Disk::open(&dir, None, |_, _| {}).expect("un hilo");
        let (go, stopped) = channel::<()>();
        disk.post(move |_| {
            let _ = stopped.recv();
        });
        // Si esperaran al hilo, no volverian nunca.
        assert!(disk.load(&key("https://b.example")).is_empty());
        assert!(disk.may_have(&key("https://a.example")) && !disk.may_have(&key("https://b.example")));
        go.send(()).expect("el hilo sigue");
        assert_eq!(disk.load(&key("https://a.example")), [Item::str("uno")]);
        disk.save(key("https://b.example"), vec![Item::str("dos")]);
        assert_eq!(disk.load(&key("https://b.example")), [Item::str("dos")]);
        drop(disk);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
