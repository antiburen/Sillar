//! Los registros de los service workers en disco: el almacen (`Store`) y el hilo que lo atiende (`Disk`).
//! Quien decide que se guarda y cuando es el broker (`sillar-host`).

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod disk;
mod store;

pub use disk::Disk;
pub use store::{Dpapi, Store};
