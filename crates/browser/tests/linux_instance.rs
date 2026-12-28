//! Linux, el navegador como lo abre el usuario (sin modo de prueba) contra el compositor de mentira:
//! un segundo arranque con el mismo perfil le pasa su direccion y su testigo de activacion, y lo que
//! este sistema no tiene contesta que no hay.
//!
//! No se salta: como `linux_page`, necesita que el sistema deje aislar.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar_compositor::Compositor;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(600);

const FIRST: &str = "<!doctype html><meta charset=utf-8><title>uno</title><script>
const say = text => fetch('/dicho?' + encodeURIComponent(text));
(async () => {
  const media = navigator.mediaDevices;
  await say('aparatos ' + (await media.enumerateDevices()).length);
  for (const kind of ['audio', 'video']) {
    await media.getUserMedia({ [kind]: true }).then(() => say(kind + ' abierto'), e => say(kind + ' ' + e.name));
  }
  await say('mandos ' + navigator.getGamepads().filter(pad => pad).length);
  await say('voces ' + speechSynthesis.getVoices().length);
  await say('ubicacion ' + typeof navigator.geolocation.getCurrentPosition);
  await say('fin');
})().catch(e => say('excepcion ' + e));
</script>";

/// Dos fotogramas despues de cargar: lo que el navegador hizo al recibirla ya ha salido hacia el compositor.
const SECOND: &str = "<!doctype html><title>dos</title><script>
onload = () => requestAnimationFrame(() => requestAnimationFrame(() => fetch('/dicho?segundo')));
</script>";

/// Lo que dicen las paginas, en orden.
fn answer(mut s: TcpStream, said: &Sender<String>) {
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 && matches!(s.read(&mut byte), Ok(1)) {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let target = head.split(' ').nth(1).unwrap_or_default();
    let body = match target {
        "/uno" => FIRST,
        "/dos" => SECOND,
        _ => "",
    };
    if let Some(text) = target.strip_prefix("/dicho?") {
        let _ = said.send(text.replace("%20", " "));
    }
    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    let _ = s.write_all(head.as_bytes());
}

fn serve() -> (u16, Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (say, said) = channel();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let say = say.clone();
            std::thread::spawn(move || answer(s, &say));
        }
    });
    (port, said)
}

/// El navegador entero, con su carpeta de ejecucion y su perfil en `dir`.
fn sillar(dir: &Path, url: &str) -> Command {
    // Es el navegador entero, no un proceso suyo: `sandbox::launch` no sirve para arrancarlo.
    #[allow(clippy::disallowed_methods)]
    let mut command = Command::new(env!("CARGO_BIN_EXE_sillar"));
    command
        .arg(format!("--perfil={}", dir.join("perfil").display()))
        .arg(url)
        .env_clear()
        .env("HOME", dir.join("casa"))
        .env("XDG_RUNTIME_DIR", dir.join("run"))
        .env("WAYLAND_DISPLAY", dir.join("run/wayland-prueba"))
        .stdin(Stdio::null());
    command
}

/// Lo dicho hasta `last`.
fn until(said: &Receiver<String>, last: &str, browser: &mut Child) -> Vec<String> {
    let mut all = Vec::new();
    while all.last().is_none_or(|line| line != last) {
        match said.recv_timeout(PATIENCE) {
            Ok(line) => all.push(line),
            Err(e) => {
                let _ = browser.kill();
                panic!("no llego {last:?} ({e}): {all:?}; el navegador: {:?}", browser.wait());
            }
        }
    }
    all
}

#[test]
fn a_second_launch_reaches_the_open_browser_and_what_is_missing_says_so() {
    if let Some(refusal) = sillar_sys::sandbox::refusal() {
        panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
    }
    let dir = std::env::temp_dir().join(format!("sillar-linux-instancia-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["run", "casa"] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
    }
    let (port, said) = serve();
    let compositor = Compositor::listen(&dir.join("run/wayland-prueba")).unwrap();
    let mut browser = sillar(&dir, &format!("http://127.0.0.1:{port}/uno")).spawn().unwrap();
    let first = until(&said, "fin", &mut browser);

    let second = sillar(&dir, &format!("http://127.0.0.1:{port}/dos")).env("XDG_ACTIVATION_TOKEN", "testigo-de-prueba").output().unwrap();
    assert!(second.status.success(), "{:?}: {}", second.status, String::from_utf8_lossy(&second.stderr));
    until(&said, "segundo", &mut browser);

    let _ = browser.kill();
    let _ = browser.wait();
    let seen = compositor.finish().unwrap();
    assert_eq!(first, ["aparatos 0", "audio NotFoundError", "video NotFoundError", "mandos 0", "voces 0", "ubicacion function", "fin"]);
    assert_eq!(seen.activations, ["testigo-de-prueba"]);
    assert_eq!(seen.violations, Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}
