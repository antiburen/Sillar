//! Los selectores de archivos y carpetas (`showOpenFilePicker`, `showDirectoryPicker`), el
//! sistema de archivos del origen (`navigator.storage.getDirectory`) y lo que se hace con ambos.
//!
//! La pagina no conoce rutas: de lo elegido tiene un numero de permiso (`root`; el 0 es la raiz
//! del origen) y nombra lo de dentro por sus nombres. El navegador comprueba cada peticion.

use crate::files::ChosenFile;

/// Una entrada elegida o listada. `id` es el permiso de la elegida (0 en las listadas); `size` y
/// `modified` (ms desde 1970), lo que mide y cuando cambio un archivo listado.
#[derive(Clone, Debug, PartialEq)]
pub struct FsEntry {
    pub id: u64,
    pub name: String,
    pub directory: bool,
    pub size: u64,
    pub modified: u64,
}

/// Lo que el documento pide; contesta con `Window::fs_answer`.
#[derive(Clone, Debug, PartialEq)]
pub enum FsCall {
    OpenFile {
        multiple: bool,
        accept: String,
    },
    OpenDirectory {
        write: bool,
    },
    File {
        root: u64,
        path: Vec<String>,
    },
    List {
        root: u64,
        path: Vec<String>,
    },
    /// `List` para `FileSystemObserver`, con lo que mide y cuando cambio cada archivo.
    Survey {
        root: u64,
        path: Vec<String>,
    },
    Child {
        root: u64,
        path: Vec<String>,
        name: String,
        directory: bool,
    },
    Relate {
        root: u64,
        path: Vec<String>,
        other: u64,
        other_path: Vec<String>,
    },
    OpenSave {
        suggested: String,
        accept: String,
    },
    /// Permiso para escribir en lo abierto `root`.
    Grant {
        root: u64,
    },
    /// Un escritor de un archivo, con lo que tiene si `keep`; `exclusive`: nada mas lo abre
    /// mientras.
    Writer {
        root: u64,
        path: Vec<String>,
        keep: bool,
        exclusive: bool,
    },
    Write {
        writer: u64,
        offset: u64,
        data: Vec<u8>,
    },
    Truncate {
        writer: u64,
        size: u64,
    },
    Commit {
        writer: u64,
    },
    Discard {
        writer: u64,
    },
    Create {
        root: u64,
        path: Vec<String>,
        name: String,
        directory: bool,
    },
    Remove {
        root: u64,
        path: Vec<String>,
        name: String,
        recursive: bool,
    },
    /// El archivo `path` pasa a la carpeta `to` con el nombre `name`.
    Move {
        root: u64,
        path: Vec<String>,
        to: Vec<String>,
        name: String,
    },
    /// Un manejador sincrono de un archivo del origen (`mode`: 0 `readwrite`, 1 `read-only`, 2
    /// `readwrite-unsafe`).
    AccessOpen {
        path: Vec<String>,
        mode: u8,
    },
    AccessRead {
        handle: u64,
        offset: u64,
        len: u32,
    },
    AccessWrite {
        handle: u64,
        offset: u64,
        data: Vec<u8>,
    },
    AccessTruncate {
        handle: u64,
        size: u64,
    },
    AccessSize {
        handle: u64,
    },
    AccessFlush {
        handle: u64,
    },
    AccessClose {
        handle: u64,
    },
}

/// Bytes de un bloque de los archivos del origen: los de un registro cifrado del navegador
/// (`sillar_protocol::limits::FS_BLOCK`). Lo que el renderer guarda va alineado a ellos.
pub const BLOCK: usize = (16 << 10) - 40;

/// Lo que se llama al llegar la respuesta de lo mandado sin esperarla, con su error si lo hubo. Si
/// la respuesta no va a llegar, se suelta sin llamarla.
pub type Posted = Box<dyn FnOnce(Option<FsError>) + Send>;

/// La respuesta a un [`FsCall`].
#[derive(Clone, Debug, PartialEq)]
pub enum FsAnswer {
    Picked(Vec<FsEntry>),
    File(ChosenFile),
    /// Un lote de lo que hay en una carpeta (`more`: vienen mas).
    Entries {
        entries: Vec<FsEntry>,
        more: bool,
    },
    Found,
    Relation(Option<Vec<String>>),
    Failed(FsError),
    /// El escritor `writer`, de un archivo que hoy mide `size`.
    Writer {
        writer: u64,
        size: u64,
    },
    /// El manejador sincrono `handle`, de un archivo de `size` bytes.
    Access {
        handle: u64,
        size: u64,
    },
    Size(u64),
    Data(Vec<u8>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FsError {
    Abort,
    NotFound,
    TypeMismatch,
    NotAllowed,
    NotReadable,
    Security,
    Name,
    Busy,
    Quota,
    NoModification,
    InvalidModification,
    InvalidState,
}
