//! Procesos: memoria por proceso, apertura de otros procesos y prioridad en segundo plano.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

/// Un proceso prestado, por el que preguntar (en Windows, su HANDLE).
pub use os::BorrowedProcess;
/// Clase de prioridad actual (valor Win32, p. ej. 0x40 = idle, 0x20 = normal).
#[cfg(windows)]
pub use windows::priority_class;

/// Un hijo propio, por su PID y el `pidfd` que dice si aun es el.
#[cfg(target_os = "linux")]
pub(crate) fn of_child(pid: u32, pidfd: std::os::fd::BorrowedFd<'_>) -> BorrowedProcess<'_> {
    linux::BorrowedProcess::child(pid, pidfd)
}

/// El proceso actual; no hace falta cerrarlo.
pub fn current_process() -> BorrowedProcess<'static> {
    os::current_process()
}

pub fn current_pid() -> u32 {
    os::current_pid()
}

/// Identificador del hilo actual.
pub fn current_tid() -> u32 {
    os::current_tid()
}

/// Memoria de un proceso en bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUsage {
    /// Memoria privada comprometida (no compartible con otros procesos).
    pub private_bytes: u64,
    /// Paginas residentes en RAM (incluye las compartidas).
    pub working_set: u64,
    pub peak_working_set: u64,
}

/// Memoria de `process` (requiere poder consultarlo).
pub fn memory_usage(process: BorrowedProcess<'_>) -> io::Result<MemoryUsage> {
    os::memory_usage(process)
}

pub fn current_memory_usage() -> io::Result<MemoryUsage> {
    memory_usage(current_process())
}

pub fn current_cpu_time() -> io::Result<std::time::Duration> {
    cpu_time(current_process())
}

/// Derechos con los que abrir otro proceso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessAccess {
    /// Consultar memoria y estado.
    QueryLimited,
    /// Consultar y leer su memoria.
    QueryAndRead,
    /// Consultar, cambiar prioridad y terminar.
    Manage,
}

/// Otro proceso abierto por PID.
#[derive(Debug)]
pub struct Process(os::Process);

impl Process {
    pub fn open(pid: u32, access: ProcessAccess) -> io::Result<Process> {
        os::Process::open(pid, access).map(Process)
    }

    pub fn pid(&self) -> u32 {
        self.0.pid()
    }

    /// El proceso, para las funciones que preguntan por uno prestado.
    pub fn borrowed(&self) -> BorrowedProcess<'_> {
        self.0.borrowed()
    }

    pub fn memory_usage(&self) -> io::Result<MemoryUsage> {
        memory_usage(self.borrowed())
    }

    pub fn set_background(&self, background: bool) -> io::Result<()> {
        set_background(self.borrowed(), background)
    }

    /// El ejecutable que corre.
    pub fn image_path(&self) -> io::Result<PathBuf> {
        self.0.image_path()
    }

    /// Lo termina y espera como mucho `wait` a que acabe (requiere [`ProcessAccess::Manage`]).
    pub fn terminate(&self, wait: Duration) -> io::Result<()> {
        self.0.terminate(wait)
    }
}

/// Pasa un proceso a segundo plano (prioridad baja y ahorro de energia) o lo devuelve a primer
/// plano. Requiere poder cambiarlo.
pub fn set_background(process: BorrowedProcess<'_>, background: bool) -> io::Result<()> {
    os::set_background(process, background)
}

/// Da a un proceso prioridad algo mayor que la normal: para el que decodifica en tiempo real,
/// que gasta poco pero no puede esperar turno. No es la clase alta ni la de tiempo real, con
/// las que un proceso descontrolado dejaria al equipo sin responder.
pub fn set_realtime_media(process: BorrowedProcess<'_>) -> io::Result<()> {
    os::set_realtime_media(process)
}

/// Sube al maximo, dentro de su proceso, la prioridad del hilo actual: solo para hilos que
/// trabajan un instante cada pocos milisegundos, como el que alimenta el audio.
pub fn raise_current_thread() -> io::Result<()> {
    os::raise_current_thread()
}

/// El hilo que la pide, para subirlo y devolverlo a la prioridad normal, tambien desde otro hilo
/// (un vigilante). Posee lo necesario para cambiar como se planifica ese hilo y ninguno mas: no
/// hay identificadores que puedan acabar en otro.
#[derive(Debug)]
pub struct ThreadBoost(os::ThreadBoost);

impl ThreadBoost {
    /// El hilo actual.
    pub fn current() -> io::Result<ThreadBoost> {
        os::ThreadBoost::current().map(ThreadBoost)
    }

    /// La prioridad mas alta de la clase de su proceso, sin entrar en la franja de tiempo real, y
    /// sin ahorro de energia.
    pub fn raise(&self) -> io::Result<()> {
        self.0.raise()
    }

    /// Prioridad normal, y el ahorro de energia lo vuelve a decidir el sistema.
    pub fn lower(&self) -> io::Result<()> {
        self.0.lower()
    }

    /// Si tiene la prioridad alta.
    pub fn raised(&self) -> io::Result<bool> {
        self.0.raised()
    }
}

/// Prepara el hilo actual para alimentar el audio: la prioridad mas alta dentro de su proceso,
/// fuera del ahorro de energia aunque el proceso pase a segundo plano y, si el sistema lo admite,
/// en su planificador multimedia (se sale solo al acabar el hilo). Devuelve si entro en el; el
/// error es el de la prioridad o el del ahorro de energia.
pub fn set_audio_thread() -> io::Result<bool> {
    os::set_audio_thread()
}

/// Baja un nivel, dentro de su proceso, la prioridad del hilo actual: para trabajo de fondo que
/// no debe quitarle tiempo al hilo principal.
pub fn lower_current_thread() -> io::Result<()> {
    os::lower_current_thread()
}

/// Tiempo de CPU (usuario mas nucleo) que lleva gastado `process`, con todos sus hilos.
pub fn cpu_time(process: BorrowedProcess<'_>) -> io::Result<std::time::Duration> {
    os::cpu_time(process)
}

/// Ciclos de procesador que llevan gastados todos los hilos de `process`. A diferencia de
/// [`cpu_time`], que puede repartirse por ticks de reloj, es exacto: sirve para medir trabajos
/// cortos.
pub fn cpu_cycles(process: BorrowedProcess<'_>) -> io::Result<u64> {
    os::cpu_cycles(process)
}

/// Ciclos por segundo del contador de [`cpu_cycles`], estimados girando unos milisegundos.
pub fn cycles_per_second() -> io::Result<f64> {
    os::cycles_per_second()
}

/// Tiempo de CPU ocupado de todo el sistema (todos los procesadores, sin el tiempo ocioso):
/// incluye lo que gastan por nosotros otros procesos, como el compositor de ventanas.
pub fn system_busy_time() -> io::Result<std::time::Duration> {
    os::system_busy_time()
}

/// Tiempo de CPU que lleva gastado el hilo actual.
pub fn current_thread_cpu_time() -> io::Result<std::time::Duration> {
    os::current_thread_cpu_time()
}

/// Si el proceso actual esta en segundo plano (prioridad ociosa, ver [`set_background`]).
pub fn current_is_background() -> io::Result<bool> {
    os::current_is_background()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_memory() {
        let m = current_memory_usage().unwrap();
        assert!(m.working_set > 0 && m.private_bytes > 0);
        // Se gasta CPU hasta que el contador lo diga (avanza a saltos, y en un equipo cargado 30 ms
        // de reloj pueden no dar ni uno); el plazo solo protege de un contador parado.
        let spin = std::time::Instant::now();
        while current_cpu_time().unwrap().is_zero() && spin.elapsed() < std::time::Duration::from_secs(60) {}
        assert!(current_cpu_time().unwrap() > std::time::Duration::ZERO);
        let p = Process::open(current_pid(), ProcessAccess::QueryLimited).unwrap();
        assert!(p.memory_usage().unwrap().working_set > 0);
        assert!(Process::open(0xFFFF_FFF0, ProcessAccess::QueryLimited).is_err());
    }

    #[test]
    fn current_process_is_not_background() {
        assert!(!current_is_background().unwrap());
    }
}
