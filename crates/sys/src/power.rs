//! Peticion de energia: mientras viva, la pantalla no se apaga o el equipo no se suspende por inactividad, sin cambiar ajustes.
//! Si el proceso muere, se suelta. En Linux la da el portal del escritorio; sin el, pedirla es un error.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

pub use os::PowerRequest;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    Display = 0,
    System = 1,
}
