//! El aislamiento en Linux de un proceso que procesa paginas web (uno de los crates con unsafe): lo que
//! el propio proceso se quita antes de leer la primera entrada hostil. En otros sistemas, vacio.
//!
//! [`seal`] pone, en este orden, los limites de recursos, ninguna capacidad, no volcable,
//! `no_new_privs`, las mitigaciones de especulacion, MDWE, Landlock sin ninguna regla y el filtro
//! `seccomp`, y solo vuelve bien si el nucleo confirma que han quedado puestos. Un error deja el
//! proceso a medias: hay que acabarlo sin darle nada que procesar.
//!
//! Los espacios de nombres y la raiz vacia son de quien lanza el proceso y no estan aqui.
//!
//! Entre la entrada en [`seal`] y su vuelta no se reserva memoria ni se toman cerrojos: vale tras un
//! `fork` o antes de `main`.

#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(target_os = "linux")]
mod landlock;
#[cfg(target_os = "linux")]
mod seal;
// Sin sistema: tambien se prueba fuera de Linux.
#[cfg(any(target_os = "linux", test))]
mod seccomp;
#[cfg(target_os = "linux")]
mod sys;

#[cfg(test)]
mod filter_tests;
#[cfg(all(test, target_os = "linux"))]
mod sealed_tests;

#[cfg(target_os = "linux")]
pub use landlock::landlock_abi;
#[cfg(target_os = "linux")]
pub use seal::{Error, Limits, Sealed, Speculation, Step, seal, verify};
