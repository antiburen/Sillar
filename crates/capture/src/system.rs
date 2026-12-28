//! Los aparatos del equipo. Los lee el propio navegador y no el proceso de captura: dentro de un
//! AppContainer el sistema no ensena ninguno (acceso denegado, o una lista vacia). Se leen en un
//! hilo aparte, para que un servicio de sonido que no contesta no pare la ventana.

use crate::Device;
use crate::broker::Waker;
use sillar_protocol::capture::{DeviceKind, MAX_DEVICES};
use sillar_protocol::captureproc::MAX_SYSTEM_TEXT;
use sillar_sys_capture::Kind;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Con que se lee la lista, desde el hilo que la lee.
pub(crate) type Enumerator = Arc<dyn Fn() -> io::Result<Vec<Device>> + Send + Sync>;
/// Cuantas veces ha podido cambiar. Se llama desde el hilo de la ventana: no puede esperar.
pub(crate) type Changes = Arc<dyn Fn() -> u64 + Send + Sync>;

/// Donde deja su lista el hilo que la lee.
type Mailbox = Arc<Mutex<Option<io::Result<Vec<Device>>>>>;

/// La lectura sin contestar, en su hilo.
struct Pending {
    answer: Mailbox,
    generation: u64,
    asked: Instant,
    /// Ya se dio por perdida: lo que conteste se tira.
    late: bool,
}

impl Pending {
    /// `None` mientras no ha contestado; `Some(None)` si el hilo ha muerto sin hacerlo.
    fn take(&self) -> Option<Option<io::Result<Vec<Device>>>> {
        // Se mira antes: el hilo deja la respuesta y despues suelta el buzon.
        let gone = Arc::strong_count(&self.answer) == 1;
        let answer = self.answer.lock().unwrap_or_else(PoisonError::into_inner).take();
        (gone || answer.is_some()).then_some(answer)
    }
}

pub(crate) struct System {
    list: Enumerator,
    changes: Changes,
    /// Una sola: mientras no contesta no se crea otro hilo.
    pending: Option<Pending>,
    /// El ultimo error que se registro, para no repetirlo con cada intento.
    logged: String,
}

impl System {
    /// Los aparatos del equipo.
    pub(crate) fn new() -> System {
        System::from(Arc::new(devices), Arc::new(sillar_sys_capture::changes))
    }

    pub(crate) fn from(list: Enumerator, changes: Changes) -> System {
        System { list, changes, pending: None, logged: String::new() }
    }

    pub(crate) fn changes(&self) -> u64 {
        (self.changes)()
    }

    /// Encarga una lectura. `false` si no se puede: hay una que no contesta, o no hay hilo.
    pub(crate) fn ask(&mut self, generation: u64, waker: &Waker) -> bool {
        self.discard_late();
        if self.pending.is_some() {
            return false;
        }
        let answer = Mailbox::default();
        let (list, mailbox, waker) = (self.list.clone(), answer.clone(), waker.clone());
        // Si el sistema no contesta, el hilo acaba con el proceso.
        let thread = std::thread::Builder::new().name("sillar-captura-lista".into()).stack_size(1 << 20).spawn(move || {
            let devices = list();
            *mailbox.lock().unwrap_or_else(PoisonError::into_inner) = Some(devices);
            waker();
        });
        if let Err(e) = thread {
            self.log(format!("no se pudo crear el hilo que lee la lista de aparatos: {e}"));
            return false;
        }
        self.pending = Some(Pending { answer, generation, asked: Instant::now(), late: false });
        true
    }

    /// Si hay una lectura que aun se espera.
    pub(crate) fn reading(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| !p.late)
    }

    /// La lectura que haya acabado, o la que pasa de `limit` sin contestar: (generacion,
    /// dispositivos). Sin dispositivos es que no se han podido leer, y queda registrado.
    pub(crate) fn poll(&mut self, limit: Duration) -> Option<(u64, Option<Vec<Device>>)> {
        self.discard_late();
        let pending = self.pending.as_mut().filter(|p| !p.late)?;
        let generation = pending.generation;
        let (devices, error) = match pending.take() {
            None if pending.asked.elapsed() < limit => return None,
            None => {
                pending.late = true;
                (None, "el sistema no contesta al pedirle la lista de camaras, microfonos y altavoces".into())
            }
            Some(answer) => {
                self.pending = None;
                match answer {
                    Some(Ok(devices)) => (Some(devices), String::new()),
                    Some(Err(e)) => (None, format!("no se pudo leer la lista de camaras, microfonos y altavoces: {e}")),
                    None => (None, "el hilo que lee la lista de aparatos ha muerto".into()),
                }
            }
        };
        self.log(error);
        Some((generation, devices))
    }

    /// Lo que conteste una lectura que ya se dio por perdida no vale: solo libera el hueco.
    fn discard_late(&mut self) {
        if self.pending.as_ref().is_some_and(|p| p.late && p.take().is_some()) {
            self.pending = None;
        }
    }

    /// Registra `error` si no es el mismo de la vez anterior; vacio: ya va bien.
    fn log(&mut self, error: String) {
        if !error.is_empty() && error != self.logged {
            eprintln!("sillar: {error}");
        }
        self.logged = error;
    }
}

/// Los del equipo. Ninguna prueba llega aqui.
fn devices() -> io::Result<Vec<Device>> {
    // En Linux todavia no se enumeran: la lista esta vacia.
    if cfg!(target_os = "linux") {
        return Ok(Vec::new());
    }
    // Antes de leer, para no perderse lo que cambie mientras tanto.
    sillar_sys_capture::watch();
    compose(sillar_sys_capture::audio_devices()?, sillar_sys_capture::cameras())
}

/// La lista con lo leido de cada clase. Sin camaras que leer (ediciones sin Media Foundation) la
/// del audio vale; vacia y con un error no es una lista.
fn compose(audio: Vec<sillar_sys_capture::Device>, cameras: io::Result<Vec<sillar_sys_capture::Device>>) -> io::Result<Vec<Device>> {
    let cameras = match cameras {
        Ok(cameras) => cameras,
        Err(e) if audio.is_empty() => return Err(e),
        Err(e) => {
            static LOGGED: AtomicBool = AtomicBool::new(false);
            if !LOGGED.swap(true, Ordering::Relaxed) {
                eprintln!("sillar: no se pudo leer la lista de camaras: {e}");
            }
            Vec::new()
        }
    };
    Ok(audio
        .into_iter()
        .chain(cameras)
        .map(|d| Device {
            kind: match d.kind {
                Kind::AudioInput => DeviceKind::AudioInput,
                Kind::VideoInput => DeviceKind::VideoInput,
                Kind::AudioOutput => DeviceKind::AudioOutput,
            },
            system_id: cut(d.id),
            label: cut(d.name),
            group: cut(d.container),
            default: d.default,
        })
        .take(MAX_DEVICES)
        .collect())
}

/// Como mucho `MAX_SYSTEM_TEXT` bytes, sin partir un caracter.
fn cut(mut text: String) -> String {
    let mut end = text.len().min(MAX_SYSTEM_TEXT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(kind: Kind, id: &str) -> sillar_sys_capture::Device {
        sillar_sys_capture::Device { kind, id: id.into(), name: format!("{id} {}", "ñ".repeat(MAX_SYSTEM_TEXT)), container: id.into(), default: true }
    }

    #[test]
    fn without_cameras_the_audio_is_the_list_but_an_empty_one_is_not() {
        let broken = || Err(io::Error::other("sin Media Foundation"));
        let list = compose(vec![found(Kind::AudioInput, "micro"), found(Kind::AudioOutput, "altavoz")], broken()).unwrap();
        assert_eq!(
            list.iter().map(|d| (d.kind, d.system_id.as_str(), d.default)).collect::<Vec<_>>(),
            [(DeviceKind::AudioInput, "micro", true), (DeviceKind::AudioOutput, "altavoz", true)]
        );
        // El nombre cabe en lo que admite el protocolo, sin partir un caracter.
        assert!(list.iter().all(|d| d.label.len() <= MAX_SYSTEM_TEXT && d.label.ends_with('ñ')));
        assert!(compose(Vec::new(), broken()).is_err());
        assert_eq!(compose(Vec::new(), Ok(vec![found(Kind::VideoInput, "camara")])).unwrap()[0].kind, DeviceKind::VideoInput);
    }
}
