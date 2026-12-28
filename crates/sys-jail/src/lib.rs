//! El aislamiento en Linux de un proceso que procesa paginas web (uno de los crates con unsafe): lanzar
//! un hijo en sus espacios de nombres y lo que el hijo se quita antes de leer la primera entrada
//! hostil. En otros sistemas, vacio.
//!
//! [`launch`] relanza el propio ejecutable; el hijo, antes de `main` ([`enter_if_marked`]), cambia su
//! raiz por una vacia y llama a [`seal`]; y [`launch`] solo vuelve cuando ha visto desde fuera que
//! esta aislado. Con cualquier fallo el hijo muere.
//!
//! La entrada pone ademas el tope de hilos ([`MAX_TASKS`]), que solo cuenta bien dentro del espacio de
//! usuarios del hijo, y deja ignoradas `SIGSEGV` y `SIGBUS` para que la biblioteca estandar no use
//! `mprotect` en cada hilo.
//!
//! [`seal`] pone, en este orden, los limites de recursos, ninguna capacidad, no volcable,
//! `no_new_privs`, las mitigaciones de especulacion, MDWE, Landlock sin ninguna regla y el filtro
//! `seccomp`, y solo vuelve bien si el nucleo confirma que han quedado puestos. Un error deja el
//! proceso a medias: hay que acabarlo sin darle nada que procesar.
//!
//! Entre la entrada en [`seal`] y su vuelta no se reserva memoria ni se toman cerrojos: vale tras un
//! `fork` o antes de `main`.

#![doc(test(attr(forbid(unsafe_code))))]

#[cfg(target_os = "linux")]
mod child;
#[cfg(target_os = "linux")]
mod enter;
#[cfg(target_os = "linux")]
mod landlock;
#[cfg(target_os = "linux")]
mod launch;
#[cfg(target_os = "linux")]
mod outside;
#[cfg(target_os = "linux")]
mod seal;
// Sin sistema: tambien se prueba fuera de Linux.
#[cfg(any(target_os = "linux", test))]
mod seccomp;
#[cfg(target_os = "linux")]
mod sys;
#[cfg(all(target_os = "linux", feature = "pruebas"))]
mod trace;

#[cfg(test)]
mod filter_tests;
#[cfg(all(test, target_os = "linux"))]
mod launch_tests;
#[cfg(all(test, target_os = "linux"))]
mod sealed_tests;

#[cfg(target_os = "linux")]
pub use child::{Child, SIGNALED};
#[cfg(target_os = "linux")]
pub use enter::{MARK, Status, enter_if_marked, read_meminfo, status, verify_entered};
#[cfg(target_os = "linux")]
pub use landlock::landlock_abi;
#[cfg(target_os = "linux")]
pub use launch::{CHANNEL_FD, GROWTH, STACK_MARGIN, Spawn, ZONES_FD, cause_in_english, lacks_profile, launch, launch_detached, probe};
#[cfg(target_os = "linux")]
pub use seal::{Error, Limits, MAX_TASKS, Sealed, Speculation, Step, seal, verify};
