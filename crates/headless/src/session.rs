//! El puente entre el hilo que decide y el de la interfaz.

use sillar_host::host::Processes;
use sillar_protocol::PageId;
use sillar_sys::window::WindowEvent;
use sillar_url::Url;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Mensajes de consola guardados de todas las pestanas.
const MAX_LOG: usize = 1000;
/// Resultados sin leer de cada pestana: cada una su cupo, y una no echa lo de otra.
const MAX_RESULTS: usize = 64;
/// Lo que dice el renderizador de un documento que no ejecuta scripts.
const NO_SCRIPTS: &str = "[Warning] :0 [js] el documento no ejecuta scripts";
/// Cuanto puede tardar el hilo de la interfaz en atender una peticion.
const UI_PATIENCE: Duration = Duration::from_secs(120);

/// Una pestana, tal como la ve quien la maneja.
#[derive(Clone, Debug, Default)]
pub struct TabState {
    /// La pagina web que ensena, si ensena una.
    pub page: Option<PageId>,
    pub url: String,
    pub title: String,
    pub loading: bool,
    /// Lo que se ensena en lugar de la pagina: no se pudo cargar o se cayo.
    pub error: Option<String>,
    pub active: bool,
    pub can_back: bool,
    pub can_forward: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Command {
    Back,
    Forward,
    /// Una pestana nueva en `about:blank`, delante.
    NewTab,
    CloseTab(usize),
    SelectTab(usize),
}

/// Lo que la sesion necesita de la aplicacion. Todo sobre su unica ventana y su pestana activa.
pub trait Shell {
    fn procs(&mut self) -> &mut Processes;
    fn tabs(&mut self) -> Vec<TabState>;
    /// Raton y teclado, por donde entra lo del usuario.
    fn input(&mut self, event: WindowEvent);
    fn navigate(&mut self, url: Url);
    fn command(&mut self, command: Command);
    /// Contesta que no a todo lo que este preguntando y da lo que ha descartado.
    fn settle(&mut self) -> Vec<String>;
    fn quit(&mut self);
}

type Job = Box<dyn FnOnce(&mut dyn Shell) + Send>;
type Work = Box<dyn FnOnce(Remote) -> i32 + Send>;

/// Lo que se va viendo en el hilo de la interfaz y aun no se ha leido.
#[derive(Default)]
pub(crate) struct Seen {
    /// Resultados de lo evaluado, con la pagina que los dio: una no contesta por otra.
    results: VecDeque<(PageId, String)>,
    pub console: VecDeque<(PageId, String)>,
    pub dismissed: Vec<String>,
    /// Cuantos resultados han llegado, y como estaban las pestanas la ultima vez que se miro.
    answers: u64,
    tabs: Vec<(Option<PageId>, bool, bool, bool)>,
    changes: u64,
}

/// Lo visto y el aviso de que hay algo nuevo, para que quien lo espera no tenga que preguntar.
#[derive(Default)]
struct Board {
    seen: Mutex<Seen>,
    news: Condvar,
}

/// Lo que hay tras la marca de la consola.
pub(crate) fn value(line: &str) -> &str {
    line.split_once("[js] ").map_or("", |(_, v)| v)
}

impl Seen {
    /// Aparta una linea de la consola de `page`.
    fn sort(&mut self, page: PageId, line: String) {
        // Lo evaluado sale sin archivo y en la linea cero. Una pagina puede escribir lineas asi:
        // por eso solo valen para ella misma.
        let ours = ["[Log] :0 [js] ", "[Error] :0 [js] ", "[Warning] :0 [js] "].iter().any(|p| line.starts_with(p));
        if ours {
            if self.results.iter().filter(|(p, _)| *p == page).count() >= MAX_RESULTS
                && let Some(i) = self.results.iter().position(|(p, _)| *p == page)
            {
                self.results.remove(i);
            }
            self.results.push_back((page, line));
            self.answers += 1;
        } else if !line.starts_with("[Debug] sillar:") {
            // Menos las marcas de tiempos, que son del navegador.
            self.console.push_back((page, line));
            if self.console.len() > MAX_LOG {
                self.console.pop_front();
            }
        }
    }

    /// Olvida los resultados de `page`.
    pub fn forget(&mut self, page: PageId) {
        self.results.retain(|(p, _)| *p != page);
    }

    /// Si `page` ya ha dado `mark`.
    pub fn has(&self, page: PageId, mark: &str) -> bool {
        self.results.iter().any(|(p, l)| *p == page && value(l) == mark)
    }

    /// Si `page` ha dicho que su documento no ejecuta scripts.
    pub fn refused(&self, page: PageId) -> bool {
        self.results.iter().any(|(p, l)| *p == page && l == NO_SCRIPTS)
    }

    /// Cuando `page` ya ha dado `mark`, la linea que dio justo antes (`Some(None)`: ninguna).
    pub fn answer(&mut self, page: PageId, mark: &str) -> Option<Option<String>> {
        let mut before = None;
        for (p, line) in &self.results {
            if *p == page {
                if value(line) == mark {
                    let found = before.map(|l: &String| l.to_owned());
                    self.forget(page);
                    return Some(found);
                }
                before = Some(line);
            }
        }
        None
    }

    /// El primer resultado sin leer de `page`.
    pub fn first(&mut self, page: PageId) -> Option<String> {
        let at = self.results.iter().position(|(p, _)| *p == page)?;
        self.results.remove(at).map(|(_, line)| line)
    }
}

fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(|e| e.into_inner())
}

/// Con que salio la sesion.
pub(crate) struct Outcome(Arc<AtomicI64>);

impl Outcome {
    pub fn code(&self) -> Option<i32> {
        i32::try_from(self.0.load(Ordering::SeqCst)).ok().filter(|&c| c >= 0)
    }
}

/// La parte que vive en el hilo de la interfaz.
pub struct Session {
    work: Option<Work>,
    jobs: Option<Receiver<Job>>,
    seen: Arc<Board>,
    code: Arc<AtomicI64>,
}

impl Session {
    pub(crate) fn new(work: impl FnOnce(Remote) -> i32 + Send + 'static) -> (Session, Outcome) {
        let code = Arc::new(AtomicI64::new(-1));
        (Session { work: Some(Box::new(work)), jobs: None, seen: Default::default(), code: code.clone() }, Outcome(code))
    }

    /// Echa a andar el hilo que decide. `wake` despierta al de la interfaz.
    pub fn start(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(work) = self.work.take() else { return };
        let (tx, rx) = channel();
        self.jobs = Some(rx);
        let remote = Remote { tx, wake, seen: self.seen.clone() };
        let code = self.code.clone();
        let spawned = std::thread::Builder::new().name("sillar-headless".into()).spawn(move || {
            // Si lo de dentro falla, la aplicacion tiene que cerrarse igual.
            let end = Quit(remote.clone(), code);
            let n = work(remote);
            end.1.store(i64::from(n), Ordering::SeqCst);
        });
        if spawned.is_err() {
            self.jobs = None;
        }
    }

    /// Despues de cada suceso de la interfaz. `false`: ya no hay quien pida nada.
    pub fn tick(&mut self, shell: &mut dyn Shell) -> bool {
        let Some(jobs) = &self.jobs else { return false };
        self.collect(shell);
        while let Ok(job) = jobs.try_recv() {
            job(shell);
            self.collect(shell);
        }
        true
    }

    /// Guarda lo que las paginas escribieron y lo que se les descarto.
    fn collect(&self, shell: &mut dyn Shell) {
        let dismissed = shell.settle();
        let tabs: Vec<_> = shell.tabs().iter().map(|t| (t.page, t.loading, t.error.is_some(), t.active)).collect();
        let pages: Vec<PageId> = tabs.iter().filter_map(|t| t.0).collect();
        let mut seen = lock(&self.seen.seen);
        let answers = seen.answers;
        seen.dismissed.extend(dismissed);
        seen.dismissed.truncate(20);
        seen.results.retain(|(p, _)| pages.contains(p));
        for page in pages {
            for line in shell.procs().take_console(page) {
                seen.sort(page, line);
            }
        }
        let moved = seen.tabs != tabs;
        if moved {
            (seen.tabs, seen.changes) = (tabs, seen.changes + 1);
        }
        if moved || seen.answers != answers {
            self.seen.news.notify_all();
        }
    }
}

struct Quit(Remote, Arc<AtomicI64>);

impl Drop for Quit {
    fn drop(&mut self) {
        self.0.post(|s| s.quit());
    }
}

/// La parte que vive en el hilo que decide.
#[derive(Clone)]
pub(crate) struct Remote {
    tx: Sender<Job>,
    wake: Arc<dyn Fn() + Send + Sync>,
    seen: Arc<Board>,
}

impl Remote {
    fn post(&self, job: impl FnOnce(&mut dyn Shell) + Send + 'static) -> bool {
        let sent = self.tx.send(Box::new(job)).is_ok();
        (self.wake)();
        sent
    }

    /// Ejecuta `f` en el hilo de la interfaz y espera su resultado.
    pub fn ui<T: Send + 'static>(&self, f: impl FnOnce(&mut dyn Shell) -> T + Send + 'static) -> Result<T, String> {
        let (tx, rx) = channel();
        let gone = || "the browser is not answering".to_string();
        if !self.post(move |s| drop(tx.send(f(s)))) {
            return Err(gone());
        }
        rx.recv_timeout(UI_PATIENCE).map_err(|_| gone())
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        lock(&self.seen.seen)
    }

    /// Suelta `seen` hasta que haya algo nuevo o pase `most`.
    pub fn news<'a>(&'a self, seen: MutexGuard<'a, Seen>, most: Duration) -> MutexGuard<'a, Seen> {
        self.seen.news.wait_timeout(seen, most).map(|r| r.0).unwrap_or_else(|e| e.into_inner().0)
    }

    /// Cuantas veces han cambiado las pestanas (carga, pagina, error, cual esta delante).
    pub fn changes(&self) -> u64 {
        self.seen().changes
    }

    /// Espera a que las pestanas cambien desde `since`, como mucho `most`.
    pub fn moved(&self, since: u64, most: Duration) {
        let end = Instant::now() + most;
        let mut seen = self.seen();
        while seen.changes == since {
            let Some(left) = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else { return };
            seen = self.news(seen, left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_only_answers_for_itself() {
        let mut seen = Seen::default();
        // La 2 se adelanta con todo lo que podria colar, marca incluida.
        for line in ["[Log] :0 [js] forged", NO_SCRIPTS, "[Log] :0 [js] mark"] {
            seen.sort(2, line.to_string());
        }
        assert!(!seen.refused(1));
        assert_eq!(seen.answer(1, "mark"), None);
        for _ in 0..10 * MAX_RESULTS {
            seen.sort(2, "[Log] :0 [js] more".to_string());
        }
        seen.sort(1, "[Log] :0 [js] stale".to_string());
        seen.sort(1, "[Log] :0 [js] mine".to_string());
        seen.sort(1, "[Log] :0 [js] mark".to_string());
        assert_eq!(seen.answer(1, "mark"), Some(Some("[Log] :0 [js] mine".to_string())));
        assert_eq!(seen.first(1), None);
        assert_eq!(seen.results.len(), MAX_RESULTS);
        assert!(seen.console.is_empty());
    }
}
