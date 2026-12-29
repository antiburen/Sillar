//! Opciones de socket que la biblioteca estandar no ofrece.

use std::io;
use std::net::TcpStream;
use std::time::Duration;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

mod wait;
pub use wait::wait_readable;

/// Si la conexion a Internet es de uso medido: datos contados, itinerancia o junto al limite.
/// `None` si Windows no lo sabe.
#[cfg(windows)]
pub fn metered_connection() -> Option<bool> {
    os::connection_cost().and_then(is_metered)
}

/// Lo que dicen las marcas de `NLM_CONNECTION_COST`: 0 es que no se sabe.
#[cfg(windows)]
fn is_metered(cost: u32) -> Option<bool> {
    // Fijo, variable, pasado del limite, itinerancia y junto al limite.
    const METERED: u32 = 0x2 | 0x4 | 0x1_0000 | 0x4_0000 | 0x8_0000;
    (cost != 0).then_some(cost & METERED != 0)
}

#[cfg(all(windows, test))]
mod cost_tests {
    use super::*;

    #[test]
    fn marcas_del_coste() {
        assert_eq!(
            [0, 1, 2, 4, 0x2_0001, 0x4_0001, 0x1_0002, 0x8_0004].map(is_metered),
            [None, Some(false), Some(true), Some(true), Some(false), Some(true), Some(true), Some(true)]
        );
    }

    /// La llamada de verdad: solo mira la red de este equipo. Puede no saberse (sin red, o en un
    /// servidor sin perfiles de red); lo que conteste tiene que ser alguna de las marcas que existen.
    #[test]
    fn windows_contesta_el_coste() {
        const KNOWN: u32 = 0x1 | 0x2 | 0x4 | 0x1_0000 | 0x2_0000 | 0x4_0000 | 0x8_0000;
        let cost = os::connection_cost();
        assert!(cost.is_none_or(|c| c & !KNOWN == 0), "{cost:x?}");
        assert_eq!(metered_connection(), cost.and_then(is_metered));
    }
}

/// Activa el keepalive de TCP: tras `idle` sin recibir nada se sondea al otro extremo cada
/// `interval`, y si no contesta a 10 sondeos la conexion se da por muerta: las lecturas y
/// escrituras fallan (ver [`is_keepalive_failure`]). Los tiempos van en segundos enteros, como
/// minimo 1.
pub fn set_keepalive(stream: &TcpStream, idle: Duration, interval: Duration) -> io::Result<()> {
    let seconds = |d: Duration| u32::try_from(d.as_secs()).unwrap_or(u32::MAX).clamp(1, os::MAX_SECONDS);
    os::set_probes(stream)?;
    os::set(stream, os::SOL_SOCKET, os::SO_KEEPALIVE, 1)?;
    os::set(stream, os::IPPROTO_TCP, os::TCP_KEEPIDLE, seconds(idle))?;
    os::set(stream, os::IPPROTO_TCP, os::TCP_KEEPINTVL, seconds(interval))
}

/// Espera e intervalo del keepalive de `stream`; `None` si no esta activado.
pub fn keepalive(stream: &TcpStream) -> io::Result<Option<(Duration, Duration)>> {
    if os::get(stream, os::SOL_SOCKET, os::SO_KEEPALIVE)? == 0 {
        return Ok(None);
    }
    let seconds = |name| os::get(stream, os::IPPROTO_TCP, name).map(|s| Duration::from_secs(u64::from(s)));
    Ok(Some((seconds(os::TCP_KEEPIDLE)?, seconds(os::TCP_KEEPINTVL)?)))
}

/// Corta `stream` y lo que otro hilo tenga a la espera en el, lectura o escritura.
pub fn abort(stream: &TcpStream) {
    os::abort(stream);
}

/// Los numeros de error de una conexion que el keepalive dio por muerta: en la llamada que la
/// esperaba y en las siguientes.
pub const KEEPALIVE_ERRORS: [i32; 2] = [os::KEEPALIVE_FAILED, os::AFTER_KEEPALIVE];

/// Si `error` es el de una conexion que el keepalive dio por muerta (la biblioteca estandar no le
/// pone una clase que la distinga).
pub fn is_keepalive_failure(error: &io::Error) -> bool {
    error.raw_os_error() == Some(os::KEEPALIVE_FAILED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (stream, listener.accept().unwrap().0)
    }

    #[test]
    fn keepalive_is_set_and_read_back() {
        let (stream, _other) = pair();
        assert_eq!(keepalive(&stream).unwrap(), None);
        let secs = Duration::from_secs;
        set_keepalive(&stream, secs(45), secs(7)).unwrap();
        assert_eq!(keepalive(&stream).unwrap(), Some((secs(45), secs(7))));
        set_keepalive(&stream, Duration::from_millis(10), Duration::ZERO).unwrap();
        assert_eq!(keepalive(&stream).unwrap(), Some((secs(1), secs(1))));
    }

    #[test]
    fn only_the_keepalive_error_is_a_keepalive_failure() {
        let error = io::Error::from_raw_os_error(os::KEEPALIVE_FAILED);
        assert!(is_keepalive_failure(&error));
        assert_ne!(error.kind(), io::ErrorKind::ConnectionReset);
        // En Linux es `ETIMEDOUT`, un plazo vencido; en Windows, no.
        assert_eq!(error.kind() == io::ErrorKind::TimedOut, cfg!(target_os = "linux"), "{error:?}");
        // La conexion que el otro extremo corta no lo es, ni un error sin numero.
        assert!(!is_keepalive_failure(&io::Error::from(io::ErrorKind::ConnectionReset)));
        assert!(!is_keepalive_failure(&io::Error::from_raw_os_error(os::tests::RESET)));
        assert!(!is_keepalive_failure(&io::Error::other("otro")));
    }

    #[test]
    fn abort_releases_a_write_and_a_read_that_wait() {
        let (stream, other) = pair();
        let (mut writer, mut reader) = (stream.try_clone().unwrap(), stream.try_clone().unwrap());
        let (sent, finished) = std::sync::mpsc::channel();
        let also = sent.clone();
        // El otro extremo no lee ni escribe: las dos se quedan esperando.
        std::thread::spawn(move || {
            let block = vec![0u8; 1 << 20];
            while writer.write_all(&block).is_ok() {}
            sent.send("escritura").unwrap();
        });
        std::thread::spawn(move || {
            let _ = reader.read(&mut [0u8; 16]);
            also.send("lectura").unwrap();
        });
        assert!(finished.recv_timeout(Duration::from_millis(300)).is_err(), "no esperaban");
        // Las dos pueden tardar en haber empezado: se corta hasta que acaban.
        let mut done = 0;
        for _ in 0..100 {
            abort(&stream);
            while finished.recv_timeout(Duration::from_millis(100)).is_ok() {
                done += 1;
            }
            if done == 2 {
                break;
            }
        }
        assert_eq!(done, 2, "sigue esperando tras el corte");
        drop(other);
    }
}
