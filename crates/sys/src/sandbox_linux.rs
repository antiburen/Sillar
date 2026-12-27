//! Aislamiento en Linux: todavia no hay. Nada se da por aislado.

use std::io;

/// Lo que dira del aislamiento del proceso; hasta que lo haya no se puede crear ninguno.
#[derive(Clone, Copy, Debug)]
pub enum SandboxStatus {}

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin aislamiento de procesos en Linux")
}

pub fn current_status() -> io::Result<SandboxStatus> {
    Err(missing())
}

/// Falla siempre: el proceso no esta aislado, y quien la llama no debe procesar ninguna entrada.
pub fn verify_current() -> io::Result<SandboxStatus> {
    Err(missing())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_process_passes_as_isolated() {
        assert_eq!(verify_current().unwrap_err().kind(), io::ErrorKind::Unsupported);
        assert_eq!(current_status().unwrap_err().kind(), io::ErrorKind::Unsupported);
    }
}
