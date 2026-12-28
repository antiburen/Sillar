//! La descarga: en la carpeta propia, a un `.parcial` que se reanuda y, con el tamano y el resumen
//! comprobados, a `.paquete`. Los nombres son nuestros. No instala nada.
//!
//! Lo que ya haya en la carpeta no se fia: no se sigue ningun enlace ni union, no se escribe en un
//! archivo que no haya creado esta descarga y lo descargado se vuelve a resumir entero.

use crate::net;
use sillar_net::{Event, Fetch};
use sillar_update::{DAY, MAX_ARTIFACT, MAX_RECORD, MAX_SIGNED, Record, Sha256, Version, Wanted, is_rest, space_needed, strong_etag};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// El manifiesto firmado que se guarda, el apunte de la descarga y el cerrojo.
pub(crate) const MANIFEST: &str = "manifiesto";
pub(crate) const RECORD: &str = "descarga";
pub(crate) const LOCK: &str = "cerrojo";
/// Lo que dura como mucho un intento: lo que falte se reanuda en otro.
const ATTEMPT: Duration = Duration::from_secs(4 * 3600);
/// Cada cuanto se vuelve a mirar si la red ha pasado a ser de uso medido.
const RECHECK: Duration = Duration::from_secs(30);

const SHARE_READ: u32 = 1;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const REPARSE_POINT: u32 = 0x400;
const SHARING_VIOLATION: i32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ready,
    /// Apagado o cerrando.
    Cancelled,
    Metered,
    NoSpace,
    /// La red o el disco: lo que haya queda para reanudar.
    Failed,
    /// No era lo firmado (tamano o resumen) o ya van los intentos de hoy.
    Bad,
    /// Otro proceso u otra ventana esta en ello.
    Busy,
}

/// Lo que la descarga necesita de fuera.
pub(crate) struct Env<'a> {
    pub dir: &'a Path,
    pub own_tls13: bool,
    /// Sin recibir nada este rato, se deja.
    pub stall: Duration,
    pub now: u64,
    /// Lo libre en el disco de la carpeta.
    pub space: &'a dyn Fn(&Path) -> Option<u64>,
    /// Si hay que parar: la red ha pasado a ser de uso medido o se ha apagado. Se mira al empezar y
    /// de vez en cuando.
    pub stop: &'a dyn Fn() -> Option<Outcome>,
    pub cancelled: &'a dyn Fn() -> bool,
    /// El tanto por ciento, cada vez que cambia.
    pub progress: &'a mut dyn FnMut(u8),
}

/// El nombre de lo de una version: nada de el sale del servidor, y la version son tres numeros.
pub(crate) fn name(version: Version, kind: &str) -> String {
    format!("sillar-{version}.{kind}")
}

/// Si `path` es una carpeta de verdad: ni enlace ni union.
fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.file_attributes() & REPARSE_POINT == 0)
}

/// Crea la carpeta. Falla si ella o la de encima (las dos nuestras) son un enlace o una union.
pub(crate) fn prepare(dir: &Path) -> io::Result<()> {
    let refused = || io::Error::new(io::ErrorKind::PermissionDenied, "la carpeta de actualizaciones es un enlace");
    let parent = dir.parent().ok_or_else(refused)?;
    if std::fs::symlink_metadata(parent).is_ok() && !is_real_dir(parent) {
        return Err(refused());
    }
    sillar_sys::system::create_private_dir_all(dir)?;
    if is_real_dir(parent) && is_real_dir(dir) { Ok(()) } else { Err(refused()) }
}

/// El cerrojo de la carpeta: uno a la vez entre procesos. Mientras se tiene, la carpeta no esta
/// vacia ni se puede renombrar, asi que no se cambia por una union.
pub(crate) fn lock(dir: &Path) -> Result<File, Outcome> {
    prepare(dir).map_err(|_| Outcome::Failed)?;
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false).share_mode(0).custom_flags(OPEN_REPARSE_POINT);
    let held = options.open(dir.join(LOCK)).map_err(|e| match e.raw_os_error() {
        Some(SHARING_VIOLATION) => Outcome::Busy,
        _ => Outcome::Failed,
    })?;
    if is_real_dir(dir) { Ok(held) } else { Err(Outcome::Failed) }
}

/// Abre para leer un archivo de verdad, sin seguir un enlace.
fn open_plain(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new().read(true).share_mode(SHARE_READ).custom_flags(OPEN_REPARSE_POINT).open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.file_attributes() & REPARSE_POINT != 0 {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "no es un archivo"));
    }
    Ok(file)
}

/// Lo de `path`, de como mucho `max` bytes; vacio si no esta o no vale.
pub(crate) fn read_small(path: &Path, max: usize) -> Vec<u8> {
    let mut data = Vec::new();
    match open_plain(path).and_then(|f| f.take(max as u64 + 1).read_to_end(&mut data)) {
        Ok(n) if n <= max => data,
        _ => Vec::new(),
    }
}

pub(crate) fn saved_manifest(dir: &Path) -> Vec<u8> {
    read_small(&dir.join(MANIFEST), MAX_SIGNED)
}

fn digest(file: &mut File) -> io::Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0))?;
    let (mut hash, mut chunk) = (Sha256::new(), vec![0; 64 << 10]);
    loop {
        match file.read(&mut chunk)? {
            0 => return Ok(hash.finish()),
            n => hash.update(&chunk[..n]),
        }
    }
}

/// Si `path` es, ahora mismo, el artefacto firmado.
fn is_artifact(path: &Path, wanted: &Wanted) -> bool {
    let a = &wanted.artifact;
    open_plain(path).is_ok_and(|mut f| f.metadata().is_ok_and(|m| m.len() == a.size) && digest(&mut f).is_ok_and(|d| d == a.sha256))
}

/// Quita los restos: todo lo nuestro que no sea de la version de `keep`. Con el cerrojo cogido.
/// Solo se miran nuestros nombres, y de un enlace se va el enlace.
pub(crate) fn tidy(dir: &Path, keep: &dyn Fn(Version) -> bool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some((version, kind)) = file.to_str().and_then(ours) else { continue };
        if kind == "anterior" || !keep(version) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn ours(file: &str) -> Option<(Version, &str)> {
    let (version, kind) = file.strip_prefix("sillar-")?.rsplit_once('.')?;
    matches!(kind, "parcial" | "paquete" | "anterior").then_some((Version::parse(version)?, kind))
}

/// Lo que ya hay de la descarga, de 0 a 100 (para cuando la lleva otro).
pub(crate) fn percent_on_disk(dir: &Path, wanted: &Wanted) -> u8 {
    let len = std::fs::symlink_metadata(dir.join(name(wanted.version, "parcial"))).map_or(0, |m| m.len());
    percent(len, wanted.artifact.size)
}

fn percent(done: u64, size: u64) -> u8 {
    (done.min(size).saturating_mul(100) / size.max(1)) as u8
}

/// Si ya esta descargado y comprobado. Sin red.
pub(crate) fn ready(env: &Env, wanted: &Wanted) -> Option<Outcome> {
    let _lock = match lock(env.dir) {
        Ok(held) => held,
        Err(outcome) => return Some(outcome),
    };
    let package = env.dir.join(name(wanted.version, "paquete"));
    is_artifact(&package, wanted).then_some(Outcome::Ready)
}

/// Deja `wanted` descargado y comprobado, o dice por que no.
pub(crate) fn run(env: &mut Env, wanted: &Wanted) -> Outcome {
    let _lock = match lock(env.dir) {
        Ok(held) => held,
        Err(outcome) => return outcome,
    };
    tidy(env.dir, &|v| v == wanted.version);
    let package = env.dir.join(name(wanted.version, "paquete"));
    if is_artifact(&package, wanted) {
        return Outcome::Ready;
    }
    let _ = std::fs::remove_file(&package);
    let record_file = env.dir.join(RECORD);
    let mut record = Record::of(&read_small(&record_file, MAX_RECORD), wanted.artifact.sha256);
    let day = env.now / DAY;
    if record.spent(day) {
        return Outcome::Bad;
    }
    if let Some(outcome) = (env.stop)() {
        return outcome;
    }
    if (env.space)(env.dir).is_some_and(|free| free < space_needed(wanted.artifact.size)) {
        return Outcome::NoSpace;
    }
    let outcome = attempt(env, wanted, &mut record, &package);
    if outcome == Outcome::Bad {
        record.failed(day);
        let _ = std::fs::remove_file(env.dir.join(name(wanted.version, "parcial")));
    }
    if outcome != Outcome::Ready {
        let _ = sillar_sys::system::write_atomic(&record_file, record.encode().as_bytes());
    } else {
        let _ = std::fs::remove_file(&record_file);
    }
    outcome
}

/// El `.parcial` abierto para escribir, con lo que se pueda aprovechar de antes, y cuanto es. Es
/// siempre un archivo recien creado: lo de antes se copia, porque el nombre viejo podria ser un
/// enlace fisico a otro archivo.
fn partial(env: &Env, wanted: &Wanted, resume: bool) -> io::Result<(File, u64)> {
    let part = env.dir.join(name(wanted.version, "parcial"));
    let old = env.dir.join(name(wanted.version, "anterior"));
    let _ = std::fs::remove_file(&old);
    let before = std::fs::rename(&part, &old).and_then(|()| open_plain(&old));
    let mut options = OpenOptions::new();
    let mut file = options.read(true).write(true).create_new(true).share_mode(SHARE_READ).open(&part)?;
    let mut offset = 0;
    if let Ok(mut before) = before {
        let len = before.metadata()?.len();
        // Entero y sin comprobar (se cerro justo ahi) vale sin validador: lo dira el resumen.
        if len <= wanted.artifact.size && (resume || len == wanted.artifact.size) {
            offset = io::copy(&mut before, &mut file)?;
        }
    }
    let _ = std::fs::remove_file(&old);
    Ok((file, offset))
}

fn write_error(e: &io::Error) -> Outcome {
    if e.kind() == io::ErrorKind::StorageFull { Outcome::NoSpace } else { Outcome::Failed }
}

fn attempt(env: &mut Env, wanted: &Wanted, record: &mut Record, package: &Path) -> Outcome {
    let size = wanted.artifact.size;
    let (mut file, offset) = match partial(env, wanted, record.etag.is_some()) {
        Ok(opened) => opened,
        Err(e) => return write_error(&e),
    };
    if offset < size {
        match transfer(env, wanted, record, &mut file, offset) {
            Outcome::Ready => {}
            other => return other,
        }
    }
    if file.flush().and_then(|()| file.sync_all()).is_err() {
        return Outcome::Failed;
    }
    match digest(&mut file) {
        Ok(d) if d == wanted.artifact.sha256 => {}
        Ok(_) => return Outcome::Bad,
        Err(_) => return Outcome::Failed,
    }
    drop(file);
    if std::fs::rename(env.dir.join(name(wanted.version, "parcial")), package).is_err() {
        return Outcome::Failed;
    }
    // Entre cerrarlo y ponerle el nombre lo ha podido cambiar otro: se comprueba lo que quedo.
    if is_artifact(package, wanted) { Outcome::Ready } else { Outcome::Bad }
}

/// Trae lo que falta desde `offset`. `Ready`: el archivo tiene el tamano declarado.
fn transfer(env: &mut Env, wanted: &Wanted, record: &mut Record, file: &mut File, mut offset: u64) -> Outcome {
    let size = wanted.artifact.size;
    let Some(client) = net::client(env.own_tls13, env.stall, None, MAX_ARTIFACT) else { return Outcome::Failed };
    let (range, etag) = (format!("bytes={offset}-"), record.etag.clone().unwrap_or_default());
    let headers = [("range", range.as_str()), ("if-range", etag.as_str())];
    let headers: &[(&str, &str)] = if offset > 0 { &headers } else { &[] };
    let started = Instant::now();
    let (stall, cancelled) = (env.stall, env.cancelled);
    let mut next = |fetch: &mut Fetch| {
        let quiet = Instant::now();
        loop {
            if cancelled() || quiet.elapsed() > stall || started.elapsed() > ATTEMPT {
                return None;
            }
            if let Ok(event) = fetch.recv_timeout(Duration::from_millis(200)) {
                return event;
            }
        }
    };
    let gone = |cancelled: bool| if cancelled { Outcome::Cancelled } else { Outcome::Failed };
    let Some((mut fetch, head)) = net::follow(&client, &wanted.artifact.url, headers, &mut next) else { return gone(cancelled()) };
    let sent_etag = head.headers.get("etag").and_then(strong_etag);
    match head.status {
        // El archivo entero: no admite rangos o ya no es el de antes.
        200 => {
            if file.set_len(0).and_then(|()| file.seek(SeekFrom::Start(0))).is_err() {
                return Outcome::Failed;
            }
            offset = 0;
            record.etag = sent_etag.map(str::to_string);
            if head.content_length.is_some_and(|n| n > size) {
                return Outcome::Bad;
            }
        }
        206 if offset > 0 => {
            let rest = head.headers.get("content-range").is_some_and(|r| is_rest(r, offset, size));
            if !rest || sent_etag.is_some_and(|e| record.etag.as_deref() != Some(e)) {
                return Outcome::Bad;
            }
        }
        416 => {
            record.etag = None;
            let _ = file.set_len(0);
            return Outcome::Failed;
        }
        _ => return Outcome::Failed,
    }
    // Apuntado ya: si el programa se cierra a medias, al volver se sabe con que reanudar.
    let _ = sillar_sys::system::write_atomic(&env.dir.join(RECORD), record.encode().as_bytes());
    let mut shown = percent(offset, size);
    (env.progress)(shown);
    let mut checked = Instant::now();
    loop {
        let Some(event) = next(&mut fetch) else { return gone(cancelled()) };
        match event {
            Event::Data(data) => {
                offset += data.len() as u64;
                if offset > size {
                    return Outcome::Bad;
                }
                if let Err(e) = file.write_all(&data) {
                    return write_error(&e);
                }
                if percent(offset, size) != shown {
                    shown = percent(offset, size);
                    (env.progress)(shown);
                }
                if checked.elapsed() > RECHECK {
                    checked = Instant::now();
                    if let Some(outcome) = (env.stop)() {
                        return outcome;
                    }
                }
            }
            Event::Head(_) | Event::Progress { .. } => {}
            Event::Done { .. } => break,
            Event::Error(_) => return Outcome::Failed,
        }
    }
    // Acabada antes de tiempo: se reanuda.
    if offset == size { Outcome::Ready } else { Outcome::Failed }
}

/// Donde acaba cada cosa, para las pruebas.
#[cfg(test)]
pub(crate) fn paths(dir: &Path, version: Version) -> [PathBuf; 3] {
    ["parcial", "paquete", "anterior"].map(|k| dir.join(name(version, k)))
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn disco_lleno_a_media_escritura() {
        assert_eq!(write_error(&io::ErrorKind::StorageFull.into()), Outcome::NoSpace);
        assert_eq!(write_error(&io::ErrorKind::PermissionDenied.into()), Outcome::Failed);
    }
}
