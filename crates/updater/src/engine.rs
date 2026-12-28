//! La consulta y su estado en disco, sin hilos: la hora llega en cada llamada.

use crate::view::{Status, View};
use sillar_update::{CURRENT, DAY, MAX_STATE, State, Stored, Trust, Version, automatic, first_valid, next_check, offer, record, stale, start_delay};
use std::io::Read;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// El archivo del estado, uno por instalacion.
pub(crate) const FILE: &str = "estado";
/// Donde se pregunta: GitHub y, si no vale, la web.
pub(crate) const SOURCES: [&str; 2] =
    ["https://github.com/sillar-dev/Sillar/releases/download/actualizaciones/estable.manifest", "https://sillar.dev/update/estable.manifest"];
/// Lo que puede tardar cada origen.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(60);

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
}

impl Setup {
    /// El del programa.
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
}

impl Engine {
    /// `None` si este programa no busca, o si el estado es de una version posterior o no se deja
    /// leer: entonces no se toca.
    pub fn new(setup: Setup, now: u64, random: u64) -> Option<Engine> {
        if !setup.allowed() {
            return None;
        }
        let file = setup.dir.as_ref()?.join(FILE);
        let engine = Engine { setup, file, lock: Mutex::new(()), started: now, delay: start_delay(random) };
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
        sillar_sys::system::write_atomic(&self.file, state.encode().as_bytes()).ok()?;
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
        let Some(client) = crate::net::client(s.own_tls13, s.timeout) else { return false };
        let sources: Vec<&str> = s.sources.iter().map(String::as_str).collect();
        let found = first_valid(&sources, &s.trust, &state.seen, now, &mut |url| crate::net::get(&client, url, s.timeout));
        let random = sillar_sys::random::u64().unwrap_or(99);
        self.edit(now, |state| record(state, now, found.as_ref(), random, manual));
        true
    }

    /// Lo que se ensena ahora, sin el aviso ni el «buscando».
    pub fn view(&self, now: u64) -> View {
        let state = self.load(now).0;
        let status = if let Some(found) = offer(&state, self.setup.current, self.setup.os, now) {
            Status::Available { version: found.version.to_string(), urgent: found.urgent }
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
