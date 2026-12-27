//! Hilos para decodificar fuera del hilo principal. Son comunes a todas las paginas del
//! proceso y se crean con el primer trabajo.
//!
//! Hay dos colas: la de lo que hace falta para pintar la pagina y la de lo que pide un script
//! (`createImageBitmap`, `img.decode()`, `toBlob`), que cede el paso a la primera y deja
//! siempre un hilo libre si hay mas de uno.
//!
//! Interno del motor.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// Despierta al hilo del motor desde otro hilo; provoca una llamada a `Page::tick`.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Jobs {
    urgent: VecDeque<Job>,
    behind: VecDeque<Job>,
    /// Hilos ocupados con trabajos de `behind`.
    behind_running: usize,
}

#[derive(Default)]
struct Queue {
    jobs: Mutex<Jobs>,
    ready: Condvar,
}

/// Pila de cada hilo: basta para los decodificadores y el analisis de SVG.
const STACK: usize = 2 << 20;

fn threads() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 4)
}

fn queue() -> &'static Arc<Queue> {
    static QUEUE: OnceLock<Arc<Queue>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let q = Arc::new(Queue::default());
        let n = threads();
        let most_behind = (n - 1).max(1);
        for _ in 0..n {
            let q = q.clone();
            // Si no se puede crear el hilo, quedan los demas.
            let _ = std::thread::Builder::new().name("sillar-decode".into()).stack_size(STACK).spawn(move || work(&q, most_behind));
        }
        q
    })
}

fn work(q: &Queue, most_behind: usize) {
    let lock = || q.jobs.lock().unwrap_or_else(|p| p.into_inner());
    loop {
        let (job, behind) = {
            let mut g = lock();
            loop {
                if let Some(j) = g.urgent.pop_front() {
                    break (j, false);
                }
                if g.behind_running < most_behind
                    && let Some(j) = g.behind.pop_front()
                {
                    g.behind_running += 1;
                    break (j, true);
                }
                g = q.ready.wait(g).unwrap_or_else(|p| p.into_inner());
            }
        };
        job();
        if behind {
            // Este mismo hilo vuelve a mirar las colas: no hace falta avisar a otro.
            lock().behind_running -= 1;
        }
    }
}

/// Encola un trabajo de los que hacen falta para pintar.
pub fn spawn(job: impl FnOnce() + Send + 'static) {
    let q = queue();
    q.jobs.lock().unwrap_or_else(|p| p.into_inner()).urgent.push_back(Box::new(job));
    q.ready.notify_one();
}

/// Como [`spawn`], para lo que pide un script.
pub fn spawn_behind(job: Box<dyn FnOnce() + Send>) {
    let q = queue();
    q.jobs.lock().unwrap_or_else(|p| p.into_inner()).behind.push_back(job);
    q.ready.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn what_scripts_ask_for_leaves_a_thread_for_painting() {
        if threads() < 2 {
            return;
        }
        // Mas trabajos de script que hilos, todos parados: el de pintado tiene que correr igual.
        let held: Vec<_> = (0..threads() * 2)
            .map(|_| {
                let (release, wait) = channel::<()>();
                spawn_behind(Box::new(move || {
                    let _ = wait.recv();
                }));
                release
            })
            .collect();
        let (done, ran) = channel();
        spawn(move || {
            let _ = done.send(());
        });
        assert_eq!(ran.recv(), Ok(()));
        drop(held);
    }
}
