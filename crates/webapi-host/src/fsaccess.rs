//! Los selectores de archivos y carpetas (`showOpenFilePicker`, `showDirectoryPicker`) y lo que
//! se hace con lo abierto.
//!
//! La pagina no conoce rutas: de lo elegido tiene un numero de permiso (`root`) y nombra lo de
//! dentro por sus nombres. El navegador comprueba cada peticion.

use crate::files::ChosenFile;

/// Una entrada elegida o listada. `id` es el permiso de la elegida (0 en las listadas).
#[derive(Clone, Debug, PartialEq)]
pub struct FsEntry {
    pub id: u64,
    pub name: String,
    pub directory: bool,
}

/// Lo que el documento pide; contesta con `Window::fs_answer`.
#[derive(Clone, Debug, PartialEq)]
pub enum FsCall {
    OpenFile { multiple: bool, accept: String },
    OpenDirectory { write: bool },
    File { root: u64, path: Vec<String> },
    List { root: u64, path: Vec<String> },
    Child { root: u64, path: Vec<String>, name: String, directory: bool },
    Relate { root: u64, path: Vec<String>, other: u64, other_path: Vec<String> },
}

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
}
