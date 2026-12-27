//! La lectura en voz alta con el navegador entero y el renderer real en su sandbox, y las voces de
//! mentira del modo de prueba (no suena nada): nada sin que el usuario toque la pagina, y lo que se
//! dice despues. Servidores solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

#[test]
fn engine_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::renderer::child_main(sillar::renderer::ENGINE);
    }
}

#[test]
fn media_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::media::child_entry();
    }
}

#[test]
fn gpu_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::gpu::child_entry();
    }
}

fn args(entry: &str) -> Vec<std::ffi::OsString> {
    [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()
}

fn read_path(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    String::from_utf8_lossy(&buf).split_whitespace().nth(1).map(str::to_string)
}

fn server() -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                while read_path(&mut s).is_some() {
                    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n", PAGE.len());
                    if s.write_all(out.as_bytes()).and_then(|_| s.write_all(PAGE.as_bytes())).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// El titulo es lo ultimo que ha visto la pagina (sin espacios) y, detras, todo lo que ha visto.
const PAGE: &str = r#"<!doctype html><title>cargando</title><body style="margin:0"><p style="height:300px">texto</p><script>
const seen = [];
const note = what => { seen.push(what); document.title = what + ' / ' + seen.join(', '); };
window.say = text => {
  const u = new SpeechSynthesisUtterance(text);
  u.onstart = () => note('empieza=' + text);
  u.onboundary = e => note(e.name + '=' + e.charIndex + '+' + e.charLength);
  u.onend = () => note('acaba=' + text);
  u.onerror = e => note('falla=' + e.error);
  speechSynthesis.speak(u);
};
speechSynthesis.onvoiceschanged = () => note('voces=' + speechSynthesis.getVoices().map(v => v.lang).join('+'));
note('listo');
</script>"#;

/// Ejecuta el navegador con `script`; devuelve los titulos anotados y el registro.
fn run(script: &str) -> (Vec<String>, String) {
    let dir = std::env::temp_dir().join(format!("sillar-voz-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec!["sillar://ajustes/".into()],
        ..Options::default()
    };
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let titles = read("titulos.txt").lines().map(str::to_string).collect();
    let log = read("prueba.log");
    let _ = std::fs::remove_dir_all(&dir);
    (titles, log)
}

#[test]
fn a_page_speaks_only_after_the_user_touches_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server();
    let script = [
        format!("navegar http://127.0.0.1:{port}/voz\nesperar_titulo voces= 120\ntitulo titulos.txt\n"),
        // Sin tocar la pagina no se habla.
        "js say('antes')\nesperar_titulo falla= 120\ntitulo titulos.txt\n".into(),
        "clic 100 100\nesperar 500\njs say('hola mundo')\nesperar_titulo acaba= 120\ntitulo titulos.txt\nsalir\n".into(),
    ]
    .concat();
    let (titles, log) = run(&script);
    let first = "listo, voces=es-ES+en-US";
    let second = format!("{first}, falla=not-allowed");
    assert_eq!(
        titles,
        [
            format!("voces=es-ES+en-US / {first}"),
            format!("falla=not-allowed / {second}"),
            format!("acaba=hola mundo / {second}, empieza=hola mundo, word=0+4, acaba=hola mundo"),
        ],
        "{log}"
    );
}
