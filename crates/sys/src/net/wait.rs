//! Esperar a que un socket tenga algo que leer y, a la vez, a un aviso de otro hilo que llega por un
//! socket propio: `WSAPoll` en Windows y `poll` en Linux. No cambian el modo del socket (con
//! `WSAEventSelect` quedaria sin bloqueo) y miran lo que hay, no lo que ha cambiado: nada se pierde
//! por haber llegado antes de empezar a esperar.

use std::io;
use std::net::{TcpStream, UdpSocket};
use std::time::Duration;

/// Espera a que `stream` tenga algo que leer (datos, el final o un error), a que lo tenga `wake` o a
/// que pase `timeout` (`None`: sin plazo; cero: solo mira). Dice que: (`stream`, `wake`). No ve lo
/// que una capa como TLS tenga ya leido del socket.
pub fn wait_readable(stream: &TcpStream, wake: Option<&UdpSocket>, timeout: Option<Duration>) -> io::Result<(bool, bool)> {
    // Hacia arriba, para no volver antes del plazo.
    let ms = timeout.map_or(-1, |t| i32::try_from(t.as_nanos().div_ceil(1_000_000)).unwrap_or(i32::MAX));
    os::poll(stream, wake, ms)
}

#[cfg(windows)]
mod os {
    use std::io;
    use std::net::{TcpStream, UdpSocket};
    use std::os::windows::io::AsRawSocket;

    #[repr(C)]
    struct PollFd {
        socket: usize,
        events: i16,
        revents: i16,
    }

    const POLLRDNORM: i16 = 0x0100;

    #[link(name = "ws2_32")]
    unsafe extern "system" {
        fn WSAPoll(fds: *mut PollFd, count: u32, timeout_ms: i32) -> i32;
        fn WSAGetLastError() -> i32;
    }

    pub(super) fn poll(stream: &TcpStream, wake: Option<&UdpSocket>, ms: i32) -> io::Result<(bool, bool)> {
        let entry = |socket| PollFd { socket, events: POLLRDNORM, revents: 0 };
        let mut fds = [entry(stream.as_raw_socket() as usize), entry(wake.map_or(0, |w| w.as_raw_socket() as usize))];
        let count = 1 + u32::from(wake.is_some());
        // SAFETY: `count` elementos escribibles de `fds`; los sockets siguen abiertos mientras duran
        // los prestamos.
        if unsafe { WSAPoll(fds.as_mut_ptr(), count, ms) } < 0 {
            // SAFETY: no recibe nada; lee el ultimo error de Winsock de este hilo.
            return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
        }
        Ok((fds[0].revents != 0, fds[1].revents != 0))
    }
}

#[cfg(target_os = "linux")]
mod os {
    use sillar_sys_ffi::linux as libc;
    use std::io;
    use std::net::{TcpStream, UdpSocket};
    use std::os::fd::AsRawFd;

    pub(super) fn poll(stream: &TcpStream, wake: Option<&UdpSocket>, ms: i32) -> io::Result<(bool, bool)> {
        let entry = |fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // `poll` ignora un descriptor negativo.
        let mut fds = [entry(stream.as_raw_fd()), entry(wake.map_or(-1, AsRawFd::as_raw_fd))];
        // SAFETY: dos elementos escribibles; los descriptores siguen abiertos mientras duran los prestamos.
        match libc::check(unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) }) {
            Ok(_) => Ok((fds[0].revents != 0, fds[1].revents != 0)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => Ok((false, false)),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;

    /// Las esperas sin nada que las acabe llevan un plazo largo: una que no viese lo que hay
    /// fallaria al vencer, no colgaria.
    #[test]
    fn says_which_one_has_something() {
        let long = Some(Duration::from_secs(60));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut peer = listener.accept().unwrap().0;
        let wake = UdpSocket::bind("127.0.0.1:0").unwrap();
        wake.connect(wake.local_addr().unwrap()).unwrap();

        assert_eq!(wait_readable(&stream, Some(&wake), Some(Duration::ZERO)).unwrap(), (false, false));
        assert_eq!(wait_readable(&stream, None, Some(Duration::from_millis(1))).unwrap(), (false, false));
        // Lo que llego antes de esperar se ve, y sigue ahi la vez siguiente.
        wake.send(&[1]).unwrap();
        for _ in 0..2 {
            assert_eq!(wait_readable(&stream, Some(&wake), long).unwrap(), (false, true));
        }
        wake.recv(&mut [0]).unwrap();
        peer.write_all(b"x").unwrap();
        assert_eq!(wait_readable(&stream, Some(&wake), long).unwrap(), (true, false));
        // El final tambien cuenta, con el byte ya leido.
        std::io::Read::read_exact(&mut &stream, &mut [0]).unwrap();
        drop(peer);
        assert_eq!(wait_readable(&stream, None, None).unwrap(), (true, false));
    }
}
