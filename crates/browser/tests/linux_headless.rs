//! Linux sin pantalla (`sillar_sys::window::set_headless`), de extremo a extremo: el navegador carga una
//! pagina, anima, se escribe en ella, se copia y se pega, se captura y se cierra sin tocar Wayland, el bus
//! de sesion ni el servidor de sonido, y tambien sin ninguna variable de sesion. El portapapeles y el
//! sonido de `sys` se prueban en `sillar-sys` (el modo de prueba usa los suyos).
//!
//! Como `linux_page`, necesita que el sistema deje crear espacios de usuario al navegador.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(600);

/// `requestAnimationFrame` y los temporizadores han de correr.
const PAGE: &str = "<!doctype html><meta charset=utf-8><title>cargando</title>
<style>body{margin:0;background:#c01080}input{position:absolute;left:20px;width:300px;height:60px;margin:0}</style>
<input id=uno style=top:20px><input id=dos style=top:100px>
<script>
let n = 0;
const paso = () => ++n < 20 ? requestAnimationFrame(paso) : setTimeout(() =>
  document.title = ['listo', innerWidth > 0 && innerWidth <= 900, devicePixelRatio, screen.width, document.hasFocus()].join(' '), 10);
onload = () => requestAnimationFrame(paso);
uno.oninput = () => document.title = 'escrito-' + uno.value;
uno.oncopy = () => setTimeout(() => document.title = 'copiado');
dos.oninput = () => document.title = 'pegado-' + dos.value;
</script>";

const SCRIPT: &str = "esperar_titulo listo 300
esperar_color c01080 9000
capturar uno.png
informe antes.txt
clic 100 138
teclear hola
esperar_titulo escrito-hola
tecla ctrl+a
tecla ctrl+c
esperar_titulo copiado
clic 100 218
tecla ctrl+v
esperar_titulo pegado-hola
js document.title = 'por-js'
esperar_titulo por-js
informe despues.txt
cerrar_ventana
";

fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
                while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 && matches!(s.read(&mut byte), Ok(1)) {
                    head.push(byte[0]);
                }
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", PAGE.len());
                let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(PAGE.as_bytes()));
            });
        }
    });
    port
}

/// `true`: con `WAYLAND_DISPLAY`, bus de sesion y servidor de sonido que escuchan y no deben oir nada.
fn run(with_session: bool) {
    let dir = std::env::temp_dir().join(format!("sillar-sinpantalla-{}-{with_session}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["run", "casa", "salida"] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
    }
    let out = dir.join("salida");
    std::fs::write(out.join("guion.txt"), SCRIPT).unwrap();
    let arg = |name: &str, value: std::path::PathBuf| format!("--{name}={}", value.display());
    // Es el navegador entero, no un proceso suyo: `sandbox::launch` no sirve para arrancarlo.
    #[allow(clippy::disallowed_methods)]
    let mut command = Command::new(env!("CARGO_BIN_EXE_sillar"));
    command
        .args([arg("perfil", dir.join("perfil")), arg("prueba", out.join("guion.txt"))])
        .args(["--tamano=900x600", "--lang=es"])
        .arg(format!("http://127.0.0.1:{}/", serve()))
        .env_clear()
        .env("HOME", dir.join("casa"))
        .env("SILLAR_SIN_PANTALLA", "1");
    let mut traps = Vec::new();
    if with_session {
        let mut trap = |name: &str| {
            let path = dir.join("run").join(name);
            let listener = UnixListener::bind(&path).unwrap();
            listener.set_nonblocking(true).unwrap();
            traps.push((name.to_string(), listener));
            path
        };
        command.env("XDG_RUNTIME_DIR", dir.join("run")).env("WAYLAND_DISPLAY", trap("wayland"));
        command.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={}", trap("bus").display()));
        command.env("PULSE_SERVER", trap("sonido"));
    }
    let errors = std::fs::File::create(out.join("errores.txt")).unwrap();
    let mut browser = command.stdin(Stdio::null()).stderr(errors).spawn().unwrap();
    let end = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = browser.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > end {
            let _ = browser.kill();
            let _ = browser.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = |name: &str| std::fs::read_to_string(out.join(name)).unwrap_or_default();
    let why = || format!("{status:?}\n{}\n{}\n{}\n{}", text("errores.txt"), text("prueba.log"), text("antes.txt"), text("despues.txt"));
    assert_eq!(status.and_then(|s| s.code()), Some(0), "{}", why());
    // Escala 1, el monitor inventado y el foco en la ventana.
    assert!(text("antes.txt").contains("titulo=\"listo true 1 1920 true\""), "{}", why());
    // La ultima orden antes de cerrar: el guion ha llegado al final.
    assert!(text("despues.txt").contains("titulo=\"por-js\""), "{}", why());
    let png = std::fs::read(out.join("uno.png")).unwrap();
    assert!(png.starts_with(b"\x89PNG"), "{}", why());
    let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!((side(16), side(20)), (900, 600), "el tamano pedido");
    for (name, listener) in traps {
        assert_eq!(listener.accept().map(drop).map_err(|e| e.kind()), Err(io::ErrorKind::WouldBlock), "alguien ha llamado a {name}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_screen_the_browser_loads_draws_and_closes_without_the_session() {
    if let Some(refusal) = sillar_sys::sandbox::refusal() {
        panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
    }
    run(true);
    run(false);
}
