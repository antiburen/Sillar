//! Lista de camaras, microfonos y salidas de audio del equipo, y aviso de que cambio. Solo
//! enumera: no activa ni abre ningun dispositivo (no enciende la camara ni el microfono). En Linux
//! todavia no hay: pedir las listas contesta «no disponible».

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

use std::io;

/// Clase de un dispositivo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    AudioInput,
    VideoInput,
    AudioOutput,
}

/// Un dispositivo presente.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Device {
    pub kind: Kind,
    /// Identificador del sistema (estable mientras no se reinstale): no sale de este equipo.
    pub id: String,
    pub name: String,
    /// El mismo en los que son de un mismo aparato; vacio si no se sabe.
    pub container: String,
    /// El predeterminado de su clase.
    pub default: bool,
}

/// Los microfonos y las salidas de audio presentes. Dentro de un AppContainer el sistema no los
/// ensena: hay que llamarla fuera. Puede tardar lo que tarde el servicio de sonido.
pub fn audio_devices() -> io::Result<Vec<Device>> {
    os::audio_devices()
}

/// Las camaras presentes. Falla en las ediciones sin Media Foundation.
pub fn cameras() -> io::Result<Vec<Device>> {
    os::cameras()
}

/// Empieza a contar las altas y bajas de dispositivos. Solo la primera llamada hace algo.
pub fn watch() {
    os::watch();
}

/// Cuantas veces se ha dado de alta o de baja un dispositivo desde [`watch`]. Cambiar el
/// predeterminado sin tocar aparatos no cuenta. No espera a nada.
pub fn changes() -> u64 {
    os::changes()
}
