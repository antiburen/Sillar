//! Ejemplo de lo que solo existe en Windows (ver `windows.rs`); en otro sistema no hace nada.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() -> impl std::process::Termination {
    windows::main()
}

#[cfg(not(windows))]
fn main() {}
