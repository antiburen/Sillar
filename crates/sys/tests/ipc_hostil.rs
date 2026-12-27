//! El canal de Linux frente a un otro extremo que miente o se muere. El otro extremo es este mismo
//! binario relanzado, con su lado del socket como entrada estandar; todavia sin aislar.
#![cfg(target_os = "linux")]

use sillar_sys::ipc::{Channel, IpcError, Limits};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Que hace el hijo; sin ella, la prueba `hijo` no hace nada.
const PAPEL: &str = "SILLAR_IPC_PAPEL";

/// Con lo que sale un hijo que ha hecho su papel entero; uno que no llegara a hacer nada sale con 0.
const HECHO: i32 = 42;

/// Plazo que solo protege de un cuelgue.
const COLGADO: Duration = Duration::from_secs(60);

fn limites() -> Limits {
    Limits { read_timeout: Some(COLGADO), write_timeout: Some(COLGADO), ..Limits::default() }
}

/// Una trama de 100 bytes.
fn trama() -> Vec<u8> {
    [&100u32.to_le_bytes()[..], &[9; 100]].concat()
}

#[allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion
fn lanzar(papel: &str, socket: OwnedFd) -> Child {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "hijo", "--nocapture", "--test-threads=1"])
        .env(PAPEL, papel)
        .stdin(Stdio::from(socket))
        .stdout(Stdio::null())
        .spawn()
        .unwrap()
}

/// El hijo acabo bien: nada fallo en el ni lo mato una senal.
fn bien(mut hijo: Child, papel: &str) {
    let estado = hijo.wait().unwrap();
    assert_eq!(estado.code(), Some(HECHO), "{papel}: {estado}");
}

/// Este proceso como navegador: su canal y el hijo que hace `papel` al otro lado.
fn con_hijo(papel: &str, limits: Limits) -> (Channel, Child) {
    let (mio, suyo) = Channel::for_child(limits).unwrap();
    (mio, lanzar(papel, suyo))
}

/// Este proceso como navegador que escribe los bytes a mano.
fn crudo(papel: &str) -> (UnixStream, Child) {
    let (mio, suyo) = UnixStream::pair().unwrap();
    (mio, lanzar(papel, suyo.into()))
}

/// Espera a que el otro lado cierre, sin mirar lo que mande.
fn hasta_el_final(mut socket: &UnixStream) {
    let _ = io::copy(&mut socket, &mut io::sink());
}

#[test]
fn hijo() {
    let Ok(papel) = std::env::var(PAPEL) else { return };
    let heredado = io::stdin().as_fd().try_clone_to_owned().unwrap();
    let (que, dato) = papel.split_once(':').unwrap_or((&papel, ""));
    match que {
        // Manda los primeros `dato` bytes de una trama y se muere.
        "morir" => UnixStream::from(heredado).write_all(&trama()[..dato.parse().unwrap()]).unwrap(),
        // Manda `dato` bytes de una trama y calla.
        "callar" => {
            let mut s = UnixStream::from(heredado);
            s.write_all(&trama()[..dato.parse().unwrap()]).unwrap();
            hasta_el_final(&s);
        }
        "enorme" => {
            let mut s = UnixStream::from(heredado);
            s.write_all(&u32::MAX.to_le_bytes()).unwrap();
            hasta_el_final(&s);
        }
        // Lee un poco de lo que le mandan y se muere.
        "leer-y-morir" => UnixStream::from(heredado).read_exact(&mut [0; 10]).unwrap(),
        "no-leer" => std::thread::park(),
        "escribir-a-un-muerto" => {
            // Con la accion por defecto, escribir sin `MSG_NOSIGNAL` mata; `std` la deja ignorada.
            unsafe extern "C" {
                fn signal(signum: i32, handler: usize) -> usize;
            }
            const SIGPIPE: i32 = 13;
            const SIG_DFL: usize = 0;
            // SAFETY: restaura la accion por defecto; no se instala ningun manejador.
            unsafe { signal(SIGPIPE, SIG_DFL) };
            let canal = Channel::from_inherited(heredado, limites()).unwrap();
            assert!(matches!(canal.recv(), Err(IpcError::Disconnected)));
            let canal = Channel::from_inherited(io::stdin().as_fd().try_clone_to_owned().unwrap(), limites()).unwrap();
            assert!(matches!(canal.send(&[1; 100]), Err(IpcError::Disconnected)));
        }
        // El que muere es el navegador, tras mandar `dato` bytes de una trama.
        "leer-de-un-muerto" => {
            let canal = Channel::from_inherited(heredado, limites()).unwrap();
            let llegados: usize = dato.parse().unwrap();
            let r = canal.recv();
            match llegados {
                0 => assert!(matches!(r, Err(IpcError::Disconnected)), "{r:?}"),
                104 => {
                    assert_eq!(r.unwrap(), [9; 100]);
                    assert!(matches!(canal.recv(), Err(IpcError::Disconnected)));
                }
                _ => assert!(matches!(r, Err(IpcError::Truncated)), "{llegados}: {r:?}"),
            }
        }
        otro => panic!("papel desconocido: {otro}"),
    }
    std::process::exit(HECHO);
}

#[test]
fn a_child_dying_at_any_point_is_an_error() {
    for llegados in [0, 2, 4, 54, 104] {
        let papel = format!("morir:{llegados}");
        let (canal, hijo) = con_hijo(&papel, limites());
        bien(hijo, &papel);
        let r = canal.recv();
        match llegados {
            0 => assert!(matches!(r, Err(IpcError::Disconnected)), "{r:?}"),
            104 => {
                assert_eq!(r.unwrap(), [9; 100]);
                assert!(matches!(canal.recv(), Err(IpcError::Disconnected)));
            }
            _ => assert!(matches!(r, Err(IpcError::Truncated)), "{llegados}: {r:?}"),
        }
        assert!(canal.send(b"tarde").is_err());
    }
}

#[test]
fn a_browser_dying_at_any_point_is_an_error_for_the_child() {
    for llegados in [0, 2, 4, 54, 104] {
        let papel = format!("leer-de-un-muerto:{llegados}");
        let (mut mio, hijo) = crudo(&papel);
        mio.write_all(&trama()[..llegados]).unwrap();
        drop(mio);
        bien(hijo, &papel);
    }
}

#[test]
fn half_a_frame_and_silence_ends_by_timeout() {
    let limits = Limits { read_timeout: Some(Duration::from_millis(200)), ..limites() };
    for llegados in [2, 54] {
        let papel = format!("callar:{llegados}");
        let (canal, hijo) = con_hijo(&papel, limits);
        assert!(matches!(canal.recv(), Err(IpcError::TimedOut)));
        assert!(canal.is_broken());
        drop(canal);
        bien(hijo, &papel);
    }
}

#[test]
fn a_huge_length_from_the_child_is_refused_without_allocating() {
    let (canal, hijo) = con_hijo("enorme", limites());
    assert!(matches!(canal.recv(), Err(IpcError::TooLarge { len, .. }) if len == u32::MAX as usize));
    drop(canal);
    bien(hijo, "enorme");
}

#[test]
fn a_child_dying_while_being_written_to_does_not_hang_the_sender() {
    let big = vec![1; 8 << 20];
    let (canal, hijo) = con_hijo("leer-y-morir", limites());
    assert!(matches!(canal.send(&big), Err(IpcError::Disconnected)));
    bien(hijo, "leer-y-morir");

    // Uno que no lee y al que hay que matar.
    let (canal, mut hijo) = con_hijo("no-leer", limites());
    std::thread::scope(|s| {
        let envio = s.spawn(|| canal.send(&big));
        hijo.kill().unwrap();
        assert!(matches!(envio.join().unwrap(), Err(IpcError::Disconnected)));
    });
    hijo.wait().unwrap();
}

#[test]
fn writing_to_a_dead_peer_is_an_error_and_not_a_signal() {
    let (canal, hijo) = con_hijo("escribir-a-un-muerto", limites());
    drop(canal);
    bien(hijo, "escribir-a-un-muerto");
}
