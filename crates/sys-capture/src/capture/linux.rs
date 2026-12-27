//! En Linux todavia no hay enumeracion de dispositivos.

use super::Device;
use std::io;

fn missing() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "sin captura de camara ni de microfono en Linux")
}

pub fn audio_devices() -> io::Result<Vec<Device>> {
    Err(missing())
}

pub fn cameras() -> io::Result<Vec<Device>> {
    Err(missing())
}

/// No hay de donde recibir avisos.
pub fn watch() {}

/// Ningun aviso ha llegado.
pub fn changes() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    #[test]
    fn linux_lists_no_device() {
        super::watch();
        assert_eq!(super::audio_devices().unwrap_err().kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(super::cameras().unwrap_err().kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(super::changes(), 0);
    }
}
