//! La consulta, la descarga y su estado en disco, sin hilos: la hora llega en cada llamada.

use crate::download::{self, Env, MANIFEST, Outcome};
use crate::view::{Stage, Status, View};
use sillar_update::{
    DAY, MAX_STATE, State, Stored, Trust, Version, Wanted, automatic, first_valid, keeps, next_check, offer, record, stale, start_delay, wanted,
};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::Duration;

#[cfg(not(feature = "ensayo"))]
use sillar_update::CURRENT;
/// El archivo del estado, uno por instalacion.
pub(crate) const FILE: &str = "estado";
/// Donde se pregunta: GitHub y, si no vale, la web.
#[cfg(any(test, not(feature = "ensayo")))]
pub(crate) const SOURCES: [&str; 2] =
    ["https://github.com/sillar-dev/Sillar/releases/download/actualizaciones/estable.manifest", "https://sillar.dev/update/estable.manifest"];
/// Lo que puede tardar cada origen.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(60);
/// Cada cuanto, como mucho, se vuelve a mirar (la rampa avanza y el equipo se suspende).
pub(crate) const IDLE: Duration = Duration::from_secs(15 * 60);
/// Lo que se espera para repetir una descarga que no salio.
pub(crate) const AGAIN: u64 = 3600;
/// Las veces que se insiste en guardar un archivo, con un momento entre ellas.
const WRITE_TRIES: u32 = 30;
/// Lo que Windows dice de la red y lo que hay libre en un disco: las pruebas ponen lo suyo.
pub(crate) type Metered = Box<dyn Fn() -> Option<bool> + Send + Sync>;
pub(crate) type Space = Box<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

/// Sustituye un archivo que quien pregunta si hay version lista lee a la vez (tambien puede tenerlo
/// abierto un antivirus): Windows no deja mientras tanto, asi que se insiste un momento.
fn keep(path: &Path, data: &[u8]) -> std::io::Result<()> {
    for _ in 1..WRITE_TRIES {
        if sillar_sys::system::write_atomic(path, data).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    sillar_sys::system::write_atomic(path, data)
}

/// Con que se busca.
pub(crate) struct Setup {
    pub sources: Vec<String>,
    pub trust: Trust,
    /// Carpeta del estado.
    pub dir: Option<PathBuf>,
    pub current: Version,
    pub os: Version,
    pub publication: bool,
    pub test_mode: bool,
    pub own_tls13: bool,
    pub timeout: Duration,
    /// Si esta es la copia instalada: la unica que descarga.
    pub installed: bool,
    /// Si la red es de uso medido; `None`, que no se sabe (cuenta como normal).
    pub metered: Metered,
    pub space: Space,
}

/// Si `exe` es el programa que puso el instalador en `folder`.
pub(crate) fn is_installed(exe: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| p.to_string_lossy().to_lowercase();
    exe.file_name().is_some_and(|n| n.eq_ignore_ascii_case("sillar.exe"))
        && exe.parent().is_some_and(|p| lower(p) == lower(folder))
        && download::read_small(&folder.join("install.list"), 64 * 1024).starts_with(b"sillar-install 1\n")
}

#[cfg(not(feature = "ensayo"))]
fn installed() -> bool {
    let (Ok(exe), Ok(folders)) = (std::env::current_exe(), sillar_sys::install::folders()) else { return false };
    is_installed(&exe, &folders.programs.join("Sillar"))
}

impl Setup {
    /// El del programa. El de una compilacion de ensayo esta en `rehearsal.rs`.
    #[cfg(not(feature = "ensayo"))]
    pub fn program(test_mode: bool) -> Setup {
        let (major, minor, patch) = sillar_sys::system::windows_version().unwrap_or_default();
        Setup {
            sources: SOURCES.map(String::from).to_vec(),
            trust: sillar_update::TRUST,
            dir: sillar_sys::system::local_data_dir().ok().map(|d| d.join("Sillar").join("Actualizaciones")),
            current: Version::parse(CURRENT).unwrap_or(Version { major: u32::MAX, minor: 0, patch: 0 }),
            os: Version { major, minor, patch },
            publication: crate::PUBLICATION,
            test_mode,
            own_tls13: false,
            timeout: TIMEOUT,
            installed: crate::PUBLICATION && !test_mode && installed(),
            metered: Box::new(sillar_sys::net::metered_connection),
            space: Box::new(|dir| sillar_sys::system::disk_space(dir).ok().map(|s| s.0)),
        }
    }

    /// Sin claves de verdad, fuera de una publicacion o en modo de prueba no se busca.
    pub fn allowed(&self) -> bool {
        self.publication && !self.test_mode && self.trust.roots.iter().any(Option::is_some) && self.dir.is_some()
    }
}

pub(crate) struct Engine {
    setup: Setup,
    file: PathBuf,
    /// Leer, cambiar y escribir de una vez.
    lock: Mutex<()>,
    /// Cuando arranco y cuanto se espera desde entonces.
    started: u64,
    delay: u64,
    fetching: Mutex<Fetching>,
    /// Apagado o cerrando: la descarga en curso se deja.
    off: AtomicBool,
    quit: AtomicBool,
}

/// Como va la descarga, en memoria.
#[derive(Default)]
struct Fetching {
    /// La version a la que se refiere `stage`.
    version: Option<Version>,
    stage: Option<Stage>,
    /// El resumen de lo que ya esta comprobado.
    done: Option<[u8; 32]>,
    retry_at: u64,
    /// La que el usuario pidio bajar aunque la red sea de uso medido.
    forced: Option<Version>,
}

impl Engine {
    /// `None` si este programa no busca, o si el estado es de una version posterior o no se deja
    /// leer: entonces no se toca.
    pub fn new(setup: Setup, now: u64, random: u64) -> Option<Engine> {
        if !setup.allowed() {
            return None;
        }
        let file = setup.dir.as_ref()?.join(FILE);
        let engine = Engine {
            setup,
            file,
            lock: Mutex::new(()),
            started: now,
            // En un ensayo no se espera para buscar.
            delay: if cfg!(feature = "ensayo") { 0 } else { start_delay(random) },
            fetching: Mutex::default(),
            off: AtomicBool::new(false),
            quit: AtomicBool::new(false),
        };
        let (_, writable) = engine.load(now);
        if !writable {
            return None;
        }
        // La primera vez queda apuntado desde cuando no hay noticias.
        if !engine.file.exists() {
            engine.edit(now, |_| {});
        }
        Some(engine)
    }

    /// El estado y si se puede escribir. Uno danado cuenta como apagado: no se adivina que el
    /// usuario lo queria encendido.
    pub fn load(&self, now: u64) -> (State, bool) {
        let off = || State { enabled: false, since: now, ..State::default() };
        let mut data = Vec::new();
        let read = std::fs::File::open(&self.file).and_then(|f| f.take(MAX_STATE as u64 + 1).read_to_end(&mut data));
        match read {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (State { since: now, ..State::default() }, true),
            Err(_) => (off(), false),
            Ok(_) => match State::decode(&data) {
                Stored::State(state) => (*state, true),
                Stored::Newer => (off(), false),
                Stored::Damaged => (off(), true),
            },
        }
    }

    /// Cambia el estado guardado. `None` si no se pudo escribir.
    pub fn edit(&self, now: u64, change: impl FnOnce(&mut State)) -> Option<State> {
        let _guard = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut state, writable) = self.load(now);
        if !writable {
            return None;
        }
        change(&mut state);
        sillar_sys::system::create_private_dir_all(self.file.parent()?).ok()?;
        keep(&self.file, state.encode().as_bytes()).ok()?;
        Some(state)
    }

    /// Segundos hasta la siguiente busqueda sola; `None` si no toca buscar solo.
    pub fn due_in(&self, now: u64) -> Option<u64> {
        let state = self.load(now).0;
        automatic(&state).then(|| next_check(&state, self.started, self.delay, now).saturating_sub(now))
    }

    /// Busca, si lo pide el usuario (`manual`) o si toca. El intento se apunta antes de salir a la
    /// red: sin poder apuntarlo no se busca solo, o cada arranque preguntaria otra vez. `true` si
    /// se pregunto.
    pub fn check(&self, now: u64, manual: bool) -> bool {
        if !manual && self.due_in(now) != Some(0) {
            return false;
        }
        let state = match self.edit(now, |s| s.tried = now) {
            Some(state) => state,
            None if manual => self.load(now).0,
            None => return false,
        };
        let s = &self.setup;
        let Some(client) = crate::net::client(s.own_tls13, s.timeout, Some(s.timeout), sillar_update::MAX_SIGNED as u64) else { return false };
        let sources: Vec<&str> = s.sources.iter().map(String::as_str).collect();
        // `first_valid` para en el primero que vale: el ultimo traido es el suyo.
        let mut signed = Vec::new();
        let found = first_valid(&sources, &s.trust, &state.seen, now, &mut |url| {
            signed = crate::net::get(&client, url, s.timeout)?;
            Some(signed.clone())
        });
        let random = sillar_sys::random::u64().unwrap_or(99);
        self.edit(now, |state| record(state, now, found.as_ref(), random, manual));
        if found.is_some() {
            self.save_manifest(&signed);
            self.fetching().retry_at = 0;
        }
        true
    }

    /// El manifiesto firmado, tal cual llego: antes de usarlo se vuelve a verificar.
    fn save_manifest(&self, signed: &[u8]) {
        if let Some(dir) = self.setup.dir.as_deref().filter(|_| self.setup.installed)
            && download::prepare(dir).is_ok()
        {
            let _ = keep(&dir.join(MANIFEST), signed);
        }
    }

    fn fetching(&self) -> std::sync::MutexGuard<'_, Fetching> {
        self.fetching.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Lo que hay que tener descargado. Nada en una copia suelta, apagado o sin un manifiesto que
    /// siga valiendo.
    fn wanted(&self, now: u64) -> Option<Wanted> {
        let s = &self.setup;
        let dir = s.dir.as_deref().filter(|_| s.installed)?;
        let state = self.load(now).0;
        if !automatic(&state) {
            return None;
        }
        wanted(&download::saved_manifest(dir), &s.trust, &state, s.current, s.os, now)
    }

    /// Desde cuando puede salir a la red sin que lo pida el usuario.
    pub fn network_from(&self) -> u64 {
        self.started.saturating_add(self.delay)
    }

    /// Segundos hasta que toque descargar; `None` si no hay nada que bajar.
    pub fn download_in(&self, now: u64) -> Option<u64> {
        let wanted = self.wanted(now)?;
        let f = self.fetching();
        (f.done != Some(wanted.artifact.sha256)).then(|| f.retry_at.saturating_sub(now))
    }

    /// El boton: esta version se baja aunque la red sea de uso medido.
    pub fn force_download(&self, now: u64) {
        let version = self.wanted(now).map(|w| w.version);
        let mut f = self.fetching();
        (f.forced, f.retry_at) = (version, 0);
    }

    pub fn switched(&self, on: bool) {
        self.off.store(!on, SeqCst);
        if on {
            self.fetching().retry_at = 0;
        }
    }

    pub fn stop(&self) {
        self.quit.store(true, SeqCst);
    }

    /// Quita de la carpeta lo que ya no hace falta.
    pub fn tidy(&self, now: u64) {
        let s = &self.setup;
        let Some(dir) = s.dir.as_deref().filter(|d| s.installed && d.is_dir()) else { return };
        let state = self.load(now).0;
        if let Ok(_lock) = download::lock(dir) {
            download::tidy(dir, &|v| keeps(&state, s.current, v));
            // El apunte cuenta los intentos del dia: solo se va si ya no hay nada que bajar.
            if !state.latest.is_some_and(|l| keeps(&state, s.current, l.version)) {
                let _ = std::fs::remove_file(dir.join(download::RECORD));
            }
        }
    }

    /// Descarga lo que toque, o solo mira si ya esta (`network` falso). Tarda lo que tarde la red;
    /// `changed` avisa de que `view` dice otra cosa.
    pub fn fetch_update(&self, now: u64, network: bool, changed: &mut dyn FnMut()) {
        let Some(wanted) = self.wanted(now) else { return };
        let s = &self.setup;
        let Some(dir) = s.dir.as_deref() else { return };
        let version = wanted.version;
        let forced = self.fetching().forced == Some(version);
        let space = |d: &Path| (s.space)(d);
        let stop = || {
            if !automatic(&self.load(now).0) { Some(Outcome::Cancelled) } else { (!forced && (s.metered)() == Some(true)).then_some(Outcome::Metered) }
        };
        let cancelled = || self.quit.load(SeqCst) || self.off.load(SeqCst);
        let mut progress = |percent| {
            let mut f = self.fetching();
            (f.version, f.stage) = (Some(version), Some(Stage::Downloading(percent)));
            drop(f);
            changed();
        };
        let mut env = Env { dir, own_tls13: s.own_tls13, stall: s.timeout, now, space: &space, stop: &stop, cancelled: &cancelled, progress: &mut progress };
        let outcome = match download::ready(&env, &wanted) {
            Some(Outcome::Ready) => Outcome::Ready,
            _ if !network => return,
            _ => download::run(&mut env, &wanted),
        };
        let stage = match outcome {
            Outcome::Ready => Some(Stage::Ready),
            Outcome::Cancelled => None,
            Outcome::Metered => Some(Stage::Metered),
            Outcome::NoSpace => Some(Stage::NoSpace),
            Outcome::Failed | Outcome::Bad => Some(Stage::Failed),
            Outcome::Busy => Some(Stage::Downloading(download::percent_on_disk(dir, &wanted))),
        };
        let mut f = self.fetching();
        (f.version, f.stage) = (Some(version), stage);
        f.done = (outcome == Outcome::Ready).then_some(wanted.artifact.sha256);
        f.retry_at = now.saturating_add(match outcome {
            Outcome::Ready => 0,
            // Cancelada con el interruptor aun puesto (no se pudo guardar): no se reintenta en bucle.
            Outcome::Cancelled | Outcome::Metered | Outcome::Busy => IDLE.as_secs(),
            Outcome::NoSpace | Outcome::Failed | Outcome::Bad => AGAIN,
        });
        drop(f);
        changed();
    }

    /// Lo que se ensena ahora, sin el aviso ni el «buscando».
    pub fn view(&self, now: u64) -> View {
        let state = self.load(now).0;
        let status = if let Some(found) = offer(&state, self.setup.current, self.setup.os, now) {
            let (version, urgent) = (found.version.to_string(), found.urgent);
            let f = self.fetching();
            match f.stage.filter(|_| self.setup.installed && automatic(&state) && f.version == Some(found.version)) {
                Some(stage) => Status::Download { version, urgent, stage },
                None => Status::Available { version, urgent },
            }
        } else if stale(&state, now) {
            Status::Stale
        } else if state.failures > 0 {
            Status::Failed
        } else if !state.enabled && now.saturating_sub(state.succeeded) > DAY {
            Status::Off
        } else if state.succeeded == 0 {
            Status::NotYet
        } else {
            Status::UpToDate
        };
        View { status, can_check: true, enabled: state.enabled, ..View::default() }
    }
}
