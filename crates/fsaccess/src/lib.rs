//! Lo que una pagina puede abrir con `showOpenFilePicker` y `showDirectoryPicker`, del lado del
//! navegador.
//!
//! La pagina no nombra rutas: tiene un numero de lo que el usuario eligio y los nombres por debajo.
//! [`Places`] dice que no se da nunca, con [`Places::pick`] y [`Places::pick_save`] se acepta lo
//! elegido y con [`Places::resolve`] y [`Places::list`] se recorre sin salir de ello y sin seguir
//! enlaces. [`Places::child`] y [`Places::removable`] dicen que se puede cambiar.
//!
//! Con las mismas reglas, [`Places::local_folder`] y [`Places::local_file`] dicen que puede leer un
//! documento `file:`.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod local;
mod names;
mod places;
#[cfg(test)]
mod tests;
mod vcs;
mod walk;

pub use local::{Folder, Kind, lives_where_named, storage_key};
pub use names::{valid_name, writable_name};
pub use places::{Places, Refusal, inside};
pub use walk::{Entry, MAX_DEPTH, MAX_LISTED, WalkError, relative};
