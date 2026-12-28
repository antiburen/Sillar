//! Fuentes del sistema pedidas al navegador: el renderer no tiene disco.
//!
//! [`IpcFontSource::load`] envia `FontRequest` y espera la respuesta, que el hilo lector
//! entrega con [`FontReplies::deliver`]. Cada archivo llega como una seccion de solo lectura
//! respaldada por el propio archivo, que el renderer no abre.
//!
//! - **Congelada** (`frozen`): el archivo es de la carpeta de fuentes de Windows, en un disco
//!   fijo local, y el navegador lo mantiene abierto sin compartir la escritura ni el borrado
//!   mientras viva. Se usa sin copiarla: solo ocupa memoria lo que se consulta y la comparten
//!   todos los renderers.
//! - **Sin congelar** (otra carpeta o unidad, o alguien lo tenia abierto para escribir): se
//!   copia entera a memoria propia.
//!
//! En Linux llegan todas congeladas: el archivo que solo escribe el administrador, o una copia
//! sellada contra la escritura (ver `FrozenMemory::open_file`).
//!
//! Lo que se garantiza y por que. El lector de fuentes recibe un `&[u8]` y lo lee muchas veces
//! (guarda el directorio de tablas y poco mas; `cmap`, `hmtx` o `glyf` se releen en cada uso).
//! Cada acceso comprueba sus limites, pero eso no basta si los bytes cambian entre dos lecturas:
//! el compilador supone que un `&[u8]` no cambia y puede releer o no un dato ya comprobado. La
//! unica garantia es que no cambien: una copia propia, o el handle del navegador, con el que
//! Windows niega abrir el archivo para escribirlo, borrarlo o renombrarlo (y no lo concede si ya
//! habia un escritor o una seccion escribible). Que la seccion marcada como congelada lo este es
//! promesa del navegador, en quien el renderer confia de todos modos (lo lanzo y puede escribir
//! en su memoria). Queda fuera quien escriba el disco por debajo del sistema de archivos
//! (administrador o nucleo), y un error de lectura del disco al tocar una pagina termina el
//! proceso.

use sillar_protocol::{ToBrowser, limits};
use sillar_sys::ipc::{Channel, FrozenMemory, SharedAccess, SharedHandle, SharedMemory};
use sillar_text::{FontBytes, FontSource};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Espera maxima por un archivo de fuente.
const FONT_TIMEOUT: Duration = Duration::from_secs(15);

/// Respuestas pendientes de fuentes, compartidas con el hilo lector.
#[derive(Default)]
pub struct FontReplies {
    slots: Mutex<HashMap<u32, Option<FontBytes>>>,
    cv: Condvar,
}

impl FontReplies {
    /// Llamado por el hilo lector al recibir `FontData`.
    pub fn deliver(&self, file: u32, shared: Option<(u64, u64)>, frozen: bool) {
        let data = shared.and_then(|(h, len)| {
            let len = usize::try_from(len).ok().filter(|&l| l as u64 <= limits::MAX_FONT_BYTES)?;
            if frozen {
                // Solo el navegador envia `FontData` (ver el modulo).
                return FrozenMemory::from_broker(SharedHandle(h), len).ok().map(FontBytes::new);
            }
            let shm = SharedMemory::open_received(SharedHandle(h), len, SharedAccess::ReadOnly).ok()?;
            // Una copia: alguien podria cambiar el archivo debajo del lector de fuentes.
            let mut v = vec![0u8; len];
            shm.read(0, &mut v).ok()?;
            Some(FontBytes::from(v))
        });
        let mut g = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        g.insert(file, data);
        self.cv.notify_all();
    }

    fn wait(&self, file: u32, mut still_waiting: impl FnMut()) -> Option<FontBytes> {
        let deadline = Instant::now() + FONT_TIMEOUT;
        let mut g = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(v) = g.remove(&file) {
                return v;
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (next, slept) = self.cv.wait_timeout(g, (deadline - now).min(crate::renderer::WAIT_NOTICE)).unwrap_or_else(|p| p.into_inner());
            g = next;
            if slept.timed_out() {
                drop(g);
                still_waiting();
                g = self.slots.lock().unwrap_or_else(|p| p.into_inner());
            }
        }
    }
}

pub struct IpcFontSource {
    count: u32,
    chan: Arc<Channel>,
    replies: Arc<FontReplies>,
    /// Serializa peticiones: una a la vez.
    lock: Mutex<()>,
}

impl IpcFontSource {
    pub fn new(count: u32, chan: Arc<Channel>, replies: Arc<FontReplies>) -> IpcFontSource {
        IpcFontSource { count, chan, replies, lock: Mutex::new(()) }
    }
}

impl FontSource for IpcFontSource {
    fn file_count(&self) -> u32 {
        self.count
    }

    fn read(&self, file: u32, offset: u64, len: usize) -> Option<Vec<u8>> {
        let data = self.load(file)?;
        let start = usize::try_from(offset).ok()?.min(data.len());
        let end = start.saturating_add(len).min(data.len());
        Some(data[start..end].to_vec())
    }

    fn load(&self, file: u32) -> Option<FontBytes> {
        if file >= self.count {
            return None;
        }
        let _g = self.lock.lock().unwrap_or_else(|p| p.into_inner());
        self.chan.send(&ToBrowser::FontRequest { file }.encode()).ok()?;
        self.replies.wait(file, || crate::renderer::still_waiting(&self.chan))
    }

    fn file_name(&self, file: u32) -> String {
        format!("ipc:{file}")
    }

    fn mapped(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Congelada se usa la propia seccion; sin congelar, una copia que ya no cambia.
    // Solo Windows: da por congelada una seccion que aun se escribe; en Linux hacen falta sellos.
    #[cfg(windows)]
    #[test]
    fn only_frozen_sections_are_borrowed() {
        let m = SharedMemory::create(8).unwrap();
        m.write(0, b"antes...").unwrap();
        let replies = FontReplies::default();
        for (file, frozen) in [(1, false), (2, true)] {
            let h = m.share_with(sillar_sys::ipc::Peer::this_process(), SharedAccess::ReadOnly).unwrap();
            replies.deliver(file, Some((h.0, 8)), frozen);
        }
        let (copied, borrowed) = (replies.wait(1, || {}).unwrap(), replies.wait(2, || {}).unwrap());
        // Cambiar la seccion no es algo que un archivo congelado permita: aqui solo sirve para
        // ver cual de las dos la sigue mirando. No se lee mientras se escribe.
        m.write(0, b"despues.").unwrap();
        assert_eq!(&copied[..], b"antes...");
        assert_eq!(&borrowed[..], b"despues.");
    }

    /// En Linux solo se usa sin copia una region sellada: una sin sellos que llegue como congelada
    /// se rechaza, y la que no llega como congelada se copia.
    #[cfg(target_os = "linux")]
    #[test]
    fn only_sealed_regions_are_borrowed() {
        let m = SharedMemory::create(8).unwrap();
        m.write(0, b"antes...").unwrap();
        let replies = FontReplies::default();
        for (file, frozen) in [(1, false), (2, true)] {
            let h = m.share_with(sillar_sys::ipc::Peer::this_process(), SharedAccess::ReadOnly).unwrap();
            replies.deliver(file, Some((h.0, 8)), frozen);
        }
        let copied = replies.wait(1, || {}).unwrap();
        assert!(replies.wait(2, || {}).is_none(), "sin sellos no se toma por congelada");
        m.write(0, b"despues.").unwrap();
        assert_eq!(&copied[..], b"antes...");

        let path = std::env::temp_dir().join(format!("sillar-fuente-sellada-{}.ttf", std::process::id()));
        std::fs::write(&path, b"sellada.").unwrap();
        let sealed = FrozenMemory::open_file(&path).unwrap();
        let h = sealed.share_with(sillar_sys::ipc::Peer::this_process()).unwrap();
        replies.deliver(3, Some((h.0, 8)), true);
        assert_eq!(&replies.wait(3, || {}).unwrap()[..], b"sellada.");
        std::fs::remove_file(&path).unwrap();
    }

    /// Lo que llega del navegador son vistas de los archivos del sistema: la base de fuentes no
    /// debe contarlas en su presupuesto ni expulsarlas, o las volveria a pedir por IPC.
    #[test]
    fn served_fonts_are_mapped() {
        let (chan, _other) = Channel::pair().unwrap();
        let source = IpcFontSource::new(0, Arc::new(chan), Arc::new(FontReplies::default()));
        assert!(source.mapped());
    }
}
