//! La vigilancia de la memoria de los hijos aislados, de todos: renderers, medios y captura. El tope
//! del nucleo cuenta direcciones escribibles y lleva el margen de las pilas; aqui se mira lo que cada
//! hijo tiene de verdad (lo anonimo residente y lo llevado al intercambio) y al que pasa de su tope se
//! le mata.

use crate::process;
use sillar_sys_jail as jail;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

/// Cada cuanto se mira.
const EVERY: Duration = Duration::from_millis(200);
/// Lo que se deja por encima del tope: la pila del primer hilo no cuenta en el del nucleo, y uno
/// honrado que haya llegado a su tope no debe morir por ella.
const SLACK: u64 = 64 << 20;

/// Un hijo y su tope de ahora.
#[derive(Debug)]
pub(crate) struct Watched {
    pub child: Arc<jail::Child>,
    limit: AtomicU64,
}

impl Watched {
    pub fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Release);
    }

    fn look(&self) {
        let of = process::of_child(self.child.pid(), self.child.pidfd());
        // Falla con uno que ya ha acabado.
        let Ok(memory) = process::memory_usage(of) else { return };
        let limit = self.limit.load(Ordering::Acquire);
        if memory.private_bytes > limit.saturating_add(SLACK) && self.child.kill().is_ok() {
            eprintln!("sillar: un proceso aislado usa {} MiB con un tope de {} MiB: se termina", memory.private_bytes >> 20, limit >> 20);
        }
    }
}

struct Watching {
    list: Vec<Weak<Watched>>,
    /// Ya hay hilo.
    running: bool,
}

static WATCHING: Mutex<Watching> = Mutex::new(Watching { list: Vec::new(), running: false });
static ADDED: Condvar = Condvar::new();

fn watching() -> MutexGuard<'static, Watching> {
    WATCHING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Vigila a `child`, con un tope de `limit` bytes, mientras viva lo que se devuelve. Sin poder
/// crear el hilo que vigila es un error, y el hijo muere al soltarlo.
pub(crate) fn add(child: Arc<jail::Child>, limit: u64) -> io::Result<Arc<Watched>> {
    let watched = Arc::new(Watched { child, limit: AtomicU64::new(limit) });
    let mut w = watching();
    if !w.running {
        std::thread::Builder::new().name("sillar-memoria".into()).stack_size(256 << 10).spawn(run)?;
        w.running = true;
    }
    w.list.push(Arc::downgrade(&watched));
    ADDED.notify_one();
    Ok(watched)
}

fn run() {
    loop {
        let alive: Vec<Arc<Watched>> = {
            let mut w = watching();
            loop {
                w.list.retain(|p| p.strong_count() > 0);
                if !w.list.is_empty() {
                    break;
                }
                w = ADDED.wait(w).unwrap_or_else(PoisonError::into_inner);
            }
            w.list.iter().filter_map(Weak::upgrade).collect()
        };
        alive.iter().for_each(|p| p.look());
        drop(alive);
        std::thread::sleep(EVERY);
    }
}
