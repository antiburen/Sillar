//! El canal y la memoria compartida de Linux frente a un otro extremo que miente o se muere. El
//! otro extremo es este mismo binario relanzado, con su lado del socket como entrada estandar;
//! todavia sin aislar. Lo que un atacante haria a mano (`sendmsg`, `mmap`) se hace aqui a mano.
#![cfg(target_os = "linux")]

use sillar_sys::ipc::{Channel, FrozenMemory, IpcError, Limits, Peer, SharedAccess, SharedHandle, SharedMemory};
use sillar_sys_ffi::linux as libc;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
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
    // El nucleo cuenta los descriptores en vuelo por usuario y los compara con el limite de quien
    // envia: sin esto, la prueba de las 1025 fichas hace fallar el `sendmsg` de las demas. Los
    // hijos heredan el limite.
    mas_descriptores();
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

/// Manda `data` con los descriptores `fds` adjuntos.
fn mandar(socket: &UnixStream, data: &[u8], fds: &[i32]) {
    let mut control = [0u64; 66];
    assert!(fds.len() <= 128);
    control[0] = (16 + 4 * fds.len()) as u64;
    control[1] = libc::SOL_SOCKET as u64 | (libc::SCM_RIGHTS as u64) << 32;
    for (i, fd) in fds.iter().enumerate() {
        control[2 + i / 2] |= u64::from(*fd as u32) << (32 * (i % 2));
    }
    let mut iov = libc::iovec { iov_base: data.as_ptr().cast_mut().cast(), iov_len: data.len() };
    let mut msg = libc::msghdr { msg_iov: &mut iov, msg_iovlen: 1, ..libc::msghdr::default() };
    if !fds.is_empty() {
        msg.msg_control = control.as_mut_ptr().cast();
        msg.msg_controllen = 16 + (4 * fds.len()).next_multiple_of(8);
    }
    // SAFETY: `msg` apunta a datos y control que viven durante la llamada.
    let n = unsafe { libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
    assert_eq!(n, data.len() as isize, "{}", io::Error::last_os_error());
}

/// Una lectura con sitio para los descriptores: los bytes y lo que traian.
fn recibir(socket: &UnixStream, buf: &mut [u8]) -> (usize, Vec<OwnedFd>) {
    let mut control = [0u64; 66];
    let mut iov = libc::iovec { iov_base: buf.as_mut_ptr().cast(), iov_len: buf.len() };
    let mut msg = libc::msghdr { msg_iov: &mut iov, msg_iovlen: 1, ..libc::msghdr::default() };
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = size_of_val(&control);
    // SAFETY: `msg` apunta a `buf` y `control`, escribibles y vivos.
    let n = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut msg, 0) };
    assert!(n >= 0, "{}", io::Error::last_os_error());
    let mut fds = Vec::new();
    if msg.msg_controllen >= 16 {
        for i in 0..(control[0] as usize - 16) / 4 {
            let raw = (control[2 + i / 2] >> (32 * (i % 2))) as u32 as i32;
            // SAFETY: recien instalado para este proceso.
            fds.push(unsafe { OwnedFd::from_raw_fd(raw) });
        }
    }
    (n as usize, fds)
}

/// Como hijo hostil: el descriptor de la primera trama de descriptores que llegue.
fn descriptor_recibido(socket: &UnixStream) -> File {
    let mut buf = [0; 12];
    let (n, mut fds) = recibir(socket, &mut buf);
    assert_eq!((n, fds.len()), (12, 1));
    fds.pop().unwrap().into()
}

/// Un `memfd` de `len` bytes que se llama `nombre`, con los sellos `sellos`.
fn memfd(nombre: &std::ffi::CStr, len: u64, sellos: i32) -> File {
    // SAFETY: nombre terminado en NUL.
    let fd = libc::check(unsafe { libc::memfd_create(nombre.as_ptr(), libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING) }).unwrap();
    // SAFETY: recien creado.
    let file: File = unsafe { OwnedFd::from_raw_fd(fd) }.into();
    file.set_len(len).unwrap();
    if sellos != 0 {
        // SAFETY: descriptor vivo; recibe un entero.
        libc::check(unsafe { libc::fcntl(fd, libc::F_ADD_SEALS, sellos) }).unwrap();
    }
    file
}

/// Los sellos que pone `sillar-sys` a lo que comparte.
const SELLOS: i32 = libc::F_SEAL_SHRINK | libc::F_SEAL_GROW | libc::F_SEAL_SEAL;

/// Cuantos descriptores abiertos de este proceso son el `memfd` `nombre`, y sus numeros.
fn abiertos(nombre: &str) -> Vec<String> {
    let de = |e: std::fs::DirEntry| {
        let enlace = std::fs::read_link(e.path()).ok()?;
        enlace.to_string_lossy().contains(nombre).then(|| e.file_name().to_string_lossy().into_owned())
    };
    std::fs::read_dir("/proc/self/fd").unwrap().filter_map(|e| de(e.unwrap())).collect()
}

/// Cabecera y fichas de una trama de descriptores.
fn trama_de_fichas(fichas: &[u64]) -> Vec<u8> {
    let mut t = ((1u32 << 31) | (fichas.len() * 8) as u32).to_le_bytes().to_vec();
    for f in fichas {
        t.extend_from_slice(&f.to_le_bytes());
    }
    t
}

fn mensaje(bytes: &[u8]) -> Vec<u8> {
    [&(bytes.len() as u32).to_le_bytes()[..], bytes].concat()
}

/// Sube el limite de descriptores de este proceso hasta donde deje el sistema.
fn mas_descriptores() {
    #[repr(C)]
    struct Limite {
        blando: u64,
        duro: u64,
    }
    unsafe extern "C" {
        fn getrlimit(que: i32, limite: *mut Limite) -> i32;
        fn setrlimit(que: i32, limite: *const Limite) -> i32;
    }
    const RLIMIT_NOFILE: i32 = 7;
    let mut l = Limite { blando: 0, duro: 0 };
    // SAFETY: `l` es escribible.
    assert_eq!(unsafe { getrlimit(RLIMIT_NOFILE, &mut l) }, 0);
    l.blando = l.duro;
    // SAFETY: `l` es legible.
    assert_eq!(unsafe { setrlimit(RLIMIT_NOFILE, &l) }, 0);
}

/// Intenta mapear `file` para escribir; y para leer, cambiandolo luego a escribible.
fn mapear_escribible(file: &File) -> (bool, bool) {
    let mapear = |prot| {
        // SAFETY: sin direccion fija.
        let p = unsafe { libc::mmap(std::ptr::null_mut(), 4096, prot, libc::MAP_SHARED, file.as_raw_fd(), 0) };
        (p != libc::MAP_FAILED).then_some(p)
    };
    let directo = mapear(libc::PROT_READ | libc::PROT_WRITE).is_some();
    // SAFETY: la pagina recien mapeada, que nadie mas usa.
    let despues = mapear(libc::PROT_READ).is_some_and(|p| unsafe { libc::mprotect(p, 4096, libc::PROT_READ | libc::PROT_WRITE) } == 0);
    (directo, despues)
}

fn reabrir_para_escribir(file: &File) -> io::Result<File> {
    std::fs::OpenOptions::new().write(true).open(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

/// El error que se esperaba de un canal cortado por lo que ha hecho el otro.
fn cortado(r: Result<Vec<u8>, IpcError>, por: &str) {
    match r {
        Err(IpcError::Io(e)) if e.kind() == io::ErrorKind::InvalidData => assert!(e.to_string().contains(por), "{e}"),
        r => panic!("esperaba un corte por «{por}», {r:?}"),
    }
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
            // Igual con descriptores, que salen por otra llamada.
            let (browser, child) = Channel::pair().unwrap();
            drop(child);
            SharedMemory::create(16).unwrap().share_with(browser.peer(), SharedAccess::ReadOnly).unwrap();
            assert!(matches!(browser.send(b"tarde"), Err(IpcError::Disconnected)));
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
        otro => hostil(otro, dato, heredado),
    }
    std::process::exit(HECHO);
}

/// Los papeles de las pruebas de descriptores y memoria.
fn hostil(que: &str, dato: &str, heredado: OwnedFd) {
    let canal = |fd: OwnedFd| Channel::from_inherited(fd, limites()).unwrap();
    let crudo = |fd: OwnedFd| {
        let s = UnixStream::from(fd);
        s.set_read_timeout(Some(COLGADO)).unwrap();
        s
    };
    // Espera a que el navegador corte: el final, y no el plazo.
    let cortado_por_el = |mut s: &UnixStream| assert!(matches!(s.read(&mut [0; 64]), Ok(0)), "el navegador no ha cortado");
    match que {
        // Un hijo que manda un descriptor, con un mensaje o con una trama de descriptores.
        "subir" => {
            let s = crudo(heredado);
            let regalo = memfd(c"sillar-arriba", 4096, 0);
            let datos = if dato == "trama" { trama_de_fichas(&[1]) } else { mensaje(b"toma") };
            mandar(&s, &datos, &[regalo.as_raw_fd()]);
            cortado_por_el(&s);
        }
        "trama-arriba" => {
            let s = crudo(heredado);
            mandar(&s, &trama_de_fichas(&[1]), &[]);
            cortado_por_el(&s);
        }
        // El hijo bueno de una sesion normal: abre lo que le citan y contesta en la primera region.
        "usar" => {
            let canal = canal(heredado);
            let fichas = canal.recv().unwrap();
            let regiones: Vec<_> = fichas
                .chunks(8)
                .map(|f| SharedMemory::open_received(SharedHandle(u64::from_le_bytes(f.try_into().unwrap())), 4096, SharedAccess::ReadWrite).unwrap())
                .collect();
            for (i, r) in regiones.iter().enumerate() {
                let mut b = [0; 1];
                r.read(0, &mut b).unwrap();
                assert_eq!(b[0], i as u8);
            }
            regiones[0].write(1, b"visto").unwrap();
            // No comparte con el navegador.
            let r = SharedMemory::create(16).unwrap().share_with(canal.peer(), SharedAccess::ReadOnly);
            assert_eq!(r.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
            canal.send(b"listo").unwrap();
        }
        // Recibe una ficha inexistente y luego una buena, que solo vale una vez.
        "fichas" => {
            let canal = canal(heredado);
            let abrir = |f: u64| SharedMemory::open_received(SharedHandle(f), 4096, SharedAccess::ReadOnly).map(drop).map_err(|e| e.kind());
            assert_eq!(canal.recv().unwrap(), b"cita");
            assert_eq!(abrir(8), Err(io::ErrorKind::NotFound));
            assert_eq!(abrir(7), Ok(()));
            assert_eq!(abrir(7), Err(io::ErrorKind::NotFound));
        }
        "repetida" => cortado(canal(heredado).recv(), "repetida"),
        "muchas" => {
            let canal = canal(heredado);
            if dato == "1024" {
                assert_eq!(canal.recv().unwrap(), b"ya");
                assert_eq!(abiertos("sillar-muchas").len(), 1024);
                // Soltar el canal cierra lo que nadie recogio.
                drop(canal);
                assert_eq!(abiertos("sillar-muchas").len(), 0);
            } else {
                cortado(canal.recv(), "sin recoger");
            }
        }
        // Descriptores que no casan con lo que se dice: se corta y no queda ninguno abierto.
        "sobran" => {
            let canal = canal(heredado);
            cortado(canal.recv(), dato);
            drop(canal);
            assert_eq!(abiertos("sillar-sobra"), Vec::<String>::new());
        }
        "cloexec" => {
            let canal = canal(heredado);
            assert_eq!(canal.recv().unwrap(), b"ya");
            for n in abiertos("sillar-hereda") {
                let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{n}")).unwrap();
                let flags = info.lines().find_map(|l| l.strip_prefix("flags:")).unwrap();
                assert_ne!(u32::from_str_radix(flags.trim(), 8).unwrap() & 0o2_000_000, 0, "{flags}");
            }
            assert_eq!(abiertos("sillar-hereda").len(), 1);
        }
        "a-medias" => assert!(matches!(canal(heredado).recv(), Err(IpcError::Truncated))),
        "sin-mensaje" => {
            let canal = canal(heredado);
            assert!(matches!(canal.recv(), Err(IpcError::Disconnected)));
            drop(canal);
            assert_eq!(abiertos("sillar-huerfano"), Vec::<String>::new());
        }
        // Regiones que el navegador no deberia mandar: sin sellar, o mas cortas de lo que dice.
        "region-mala" => {
            let canal = canal(heredado);
            assert_eq!(canal.recv().unwrap(), b"ya");
            let abrir = |f| SharedMemory::open_received(SharedHandle(f), 4096, SharedAccess::ReadOnly).map(drop);
            assert_eq!(abrir(1).unwrap_err().to_string(), "region sin sellar");
            assert_eq!(abrir(2).unwrap_err().to_string(), "la region es menor que lo anunciado");
        }
        // Lo que un hijo comprometido intenta con un descriptor de solo lectura.
        "escribir" => {
            let s = crudo(heredado);
            let region = descriptor_recibido(&s);
            assert_eq!(mapear_escribible(&region), (false, false));
            assert!((&region).write(b"x").is_err());
            assert_eq!(reabrir_para_escribir(&region).map(drop).map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied));
        }
        // La congelada, ademas, ni aunque recupere el permiso del archivo (es el mismo usuario).
        "congelada" => {
            let s = crudo(heredado);
            let region = descriptor_recibido(&s);
            assert_eq!(mapear_escribible(&region), (false, false));
            region.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
            let mut escribible = reabrir_para_escribir(&region).unwrap();
            assert_eq!(escribible.write(b"x").map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied));
            assert_eq!(mapear_escribible(&escribible), (false, false));
        }
        // Acortar mataria al navegador con SIGBUS al leer.
        "acortar" => {
            let s = crudo(heredado);
            let region = descriptor_recibido(&s);
            for len in [0, 1 << 20] {
                assert_eq!(region.set_len(len).map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied), "{len}");
            }
            // Ni ponerle mas sellos: con `F_SEAL_FUTURE_WRITE` nadie podria volver a mapearla para escribir.
            const F_SEAL_FUTURE_WRITE: i32 = 0x10;
            // SAFETY: descriptor vivo; recibe un entero.
            let r = libc::check(unsafe { libc::fcntl(region.as_raw_fd(), libc::F_ADD_SEALS, F_SEAL_FUTURE_WRITE) });
            assert_eq!(r.map_err(|e| e.kind()), Err(io::ErrorKind::PermissionDenied), "no se ponen mas sellos");
        }
        // Un archivo del sistema llega tal cual, de solo lectura.
        "del-sistema" => {
            let canal = canal(heredado);
            let pedido = canal.recv().unwrap();
            let (ficha, len) = pedido.split_at(8);
            let len = u64::from_le_bytes(len.try_into().unwrap()) as usize;
            let m = FrozenMemory::from_broker(SharedHandle(u64::from_le_bytes(ficha.try_into().unwrap())), len).unwrap();
            assert_eq!(m.as_ref(), std::fs::read(dato).unwrap());
        }
        otro => panic!("papel desconocido: {otro}"),
    }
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

#[test]
fn a_child_that_sends_descriptors_is_cut_off_and_none_is_installed() {
    for como in ["mensaje", "trama"] {
        let papel = format!("subir:{como}");
        let (canal, hijo) = con_hijo(&papel, limites());
        cortado(canal.recv(), "un hijo ha mandado descriptores");
        assert_eq!(abiertos("sillar-arriba"), Vec::<String>::new());
        assert!(matches!(canal.recv(), Err(IpcError::Broken)));
        // Sin soltar el canal: el corte ya lo ve el hijo.
        bien(hijo, &papel);
    }
}

#[test]
fn a_descriptor_frame_from_a_child_is_a_protocol_error() {
    let (canal, hijo) = con_hijo("trama-arriba", limites());
    cortado(canal.recv(), "un hijo ha mandado una trama");
    bien(hijo, "trama-arriba");
}

#[test]
fn regions_reach_the_child_ahead_of_the_message_that_names_them() {
    let (canal, hijo) = con_hijo("usar", limites());
    // Mas de una trama de descriptores.
    let regiones: Vec<SharedMemory> = (0..40)
        .map(|i| {
            let m = SharedMemory::create(4096).unwrap();
            m.write(0, &[i]).unwrap();
            m
        })
        .collect();
    let mut fichas = Vec::new();
    for r in &regiones {
        fichas.extend_from_slice(&r.share_with(canal.peer(), SharedAccess::ReadWrite).unwrap().0.to_le_bytes());
    }
    canal.send(&fichas).unwrap();
    assert_eq!(canal.recv().unwrap(), b"listo");
    bien(hijo, "usar");
    // El hijo ya no esta: lo mapeado aqui sigue.
    let mut visto = [0; 5];
    regiones[0].read(1, &mut visto).unwrap();
    assert_eq!(&visto, b"visto");
}

#[test]
fn a_token_that_is_unknown_or_spent_opens_nothing() {
    let (mio, hijo) = crudo("fichas");
    let region = memfd(c"sillar-ficha", 4096, SELLOS);
    mandar(&mio, &trama_de_fichas(&[7]), &[region.as_raw_fd()]);
    mandar(&mio, &mensaje(b"cita"), &[]);
    bien(hijo, "fichas");
}

#[test]
fn a_repeated_token_cuts_the_channel() {
    // La de siempre, una anterior y una de las que un proceso se da a si mismo.
    for segunda in [5, 4, 1 << 63 | 9] {
        let (mio, hijo) = crudo("repetida");
        let region = memfd(c"sillar-repetida", 4096, SELLOS);
        mandar(&mio, &trama_de_fichas(&[5]), &[region.as_raw_fd()]);
        mandar(&mio, &trama_de_fichas(&[segunda]), &[region.as_raw_fd()]);
        bien(hijo, "repetida");
    }
}

#[test]
fn more_than_1024_uncollected_descriptors_cut_the_channel() {
    let region = memfd(c"sillar-muchas", 4096, SELLOS);
    for total in [1024u64, 1025] {
        let papel = format!("muchas:{total}");
        let (mio, hijo) = crudo(&papel);
        let fichas: Vec<u64> = (1..=total).collect();
        for tanda in fichas.chunks(16) {
            mandar(&mio, &trama_de_fichas(tanda), &vec![region.as_raw_fd(); tanda.len()]);
        }
        if total == 1024 {
            mandar(&mio, &mensaje(b"ya"), &[]);
        }
        bien(hijo, &papel);
    }
}

#[test]
fn descriptors_that_do_not_match_their_frame_cut_the_channel() {
    let sobra = memfd(c"sillar-sobra", 4096, SELLOS);
    let fd = sobra.as_raw_fd();
    // La copia propia se cierra en el hijo al lanzarlo (`CLOEXEC`): lo que quede abierto es lo llegado.
    let casos: [(&str, Vec<u8>, usize); 5] = [
        ("no trae los descriptores que dice", trama_de_fichas(&[1, 2]), 1),
        ("no trae los descriptores que dice", trama_de_fichas(&[1]), 3),
        ("fuera de su trama", mensaje(b"con regalo"), 1),
        // Mas de los que caben en el bufer de control: el nucleo recorta y se corta.
        ("mas descriptores de los que caben", trama_de_fichas(&[1]), 17),
        ("fuera de su trama", [&(1u32 << 31 | 3).to_le_bytes()[..], b"abc"].concat(), 1),
    ];
    for (por, datos, cuantos) in casos {
        let papel = format!("sobran:{por}");
        let (mio, hijo) = crudo(&papel);
        mandar(&mio, &datos, &vec![fd; cuantos]);
        bien(hijo, &papel);
    }
}

#[test]
fn received_descriptors_are_not_inherited() {
    let (mio, hijo) = crudo("cloexec");
    let region = memfd(c"sillar-hereda", 4096, SELLOS);
    mandar(&mio, &trama_de_fichas(&[1]), &[region.as_raw_fd()]);
    mandar(&mio, &mensaje(b"ya"), &[]);
    bien(hijo, "cloexec");
}

#[test]
fn a_browser_dying_around_a_descriptor_frame_leaves_nothing_open() {
    let region = memfd(c"sillar-huerfano", 4096, SELLOS);
    // A media trama de descriptores.
    let (mio, hijo) = crudo("a-medias");
    mandar(&mio, &trama_de_fichas(&[1, 2])[..12], &[region.as_raw_fd(); 2]);
    drop(mio);
    bien(hijo, "a-medias");
    // Entre la trama y el mensaje que la cita.
    let (mio, hijo) = crudo("sin-mensaje");
    mandar(&mio, &trama_de_fichas(&[1]), &[region.as_raw_fd()]);
    drop(mio);
    bien(hijo, "sin-mensaje");
}

#[test]
fn an_unsealed_or_short_region_is_not_mapped() {
    let (mio, hijo) = crudo("region-mala");
    let sin_sellar = memfd(c"sillar-suelta", 4096, 0);
    let corta = memfd(c"sillar-corta", 100, SELLOS);
    mandar(&mio, &trama_de_fichas(&[1, 2]), &[sin_sellar.as_raw_fd(), corta.as_raw_fd()]);
    mandar(&mio, &mensaje(b"ya"), &[]);
    bien(hijo, "region-mala");
}

#[test]
fn a_read_only_region_cannot_be_written_by_the_child() {
    let (canal, hijo) = con_hijo("escribir", limites());
    let m = SharedMemory::create(4096).unwrap();
    m.write(0, b"original").unwrap();
    m.share_with(canal.peer(), SharedAccess::ReadOnly).unwrap();
    canal.send(b"").unwrap();
    bien(hijo, "escribir");
    let mut b = [0; 8];
    m.read(0, &mut b).unwrap();
    assert_eq!(&b, b"original");
}

#[test]
fn a_frozen_region_stays_frozen_even_for_its_owner() {
    let path = std::env::temp_dir().join(format!("sillar-hostil-{}", std::process::id()));
    std::fs::write(&path, [3; 4096]).unwrap();
    let frozen = FrozenMemory::open_file(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let (canal, hijo) = con_hijo("congelada", limites());
    frozen.share_with(canal.peer()).unwrap();
    canal.send(b"").unwrap();
    bien(hijo, "congelada");
    assert_eq!(frozen.as_ref(), [3; 4096]);
}

#[test]
fn a_child_cannot_resize_a_shared_region() {
    let (canal, hijo) = con_hijo("acortar", limites());
    let m = SharedMemory::create(4096).unwrap();
    m.share_with(canal.peer(), SharedAccess::ReadWrite).unwrap();
    canal.send(b"").unwrap();
    bien(hijo, "acortar");
    // Con la region acortada, esta lectura mataria el proceso.
    let mut b = [0; 4096];
    m.read(0, &mut b).unwrap();
}

#[test]
fn a_file_only_root_can_write_is_passed_as_it_is() {
    let papel = "del-sistema:/etc/passwd";
    let (canal, hijo) = con_hijo(papel, limites());
    let m = FrozenMemory::open_file(std::path::Path::new("/etc/passwd")).unwrap();
    let ficha = m.share_with(canal.peer()).unwrap();
    canal.send(&[ficha.0.to_le_bytes(), (m.len() as u64).to_le_bytes()].concat()).unwrap();
    bien(hijo, papel);
}

#[test]
fn what_waits_to_be_sent_is_bounded_and_dies_with_the_channel() {
    mas_descriptores();
    let (browser, _child) = Channel::pair().unwrap();
    let m = SharedMemory::create(64).unwrap();
    for _ in 0..1024 {
        m.share_with(browser.peer(), SharedAccess::ReadOnly).unwrap();
    }
    assert_eq!(m.share_with(browser.peer(), SharedAccess::ReadOnly).unwrap_err().kind(), io::ErrorKind::QuotaExceeded);
    browser.close();
    assert_eq!(m.share_with(browser.peer(), SharedAccess::ReadOnly).unwrap_err().kind(), io::ErrorKind::NotConnected);
    assert_eq!(m.share_with(Peer::this_process(), SharedAccess::ReadOnly).map(drop).map_err(|e| e.kind()), Ok(()));
}
