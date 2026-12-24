//! Lo que una pagina puede abrir con `showOpenFilePicker` y `showDirectoryPicker`, del lado del
//! navegador.
//!
//! La pagina no nombra rutas: tiene un numero de lo que el usuario eligio y los nombres por debajo.
//! [`Places`] dice que no se da nunca, con [`Places::pick`] se acepta lo elegido y con
//! [`Places::resolve`] y [`Places::list`] se recorre sin salir de ello y sin seguir enlaces.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod places;
#[cfg(test)]
mod tests;
mod walk;

pub use places::{Places, Refusal};
pub use walk::{Entry, MAX_DEPTH, MAX_LISTED, WalkError, relative, valid_name};
