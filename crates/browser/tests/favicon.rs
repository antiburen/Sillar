//! El `/favicon.ico` implicito con el navegador entero y el renderer real en su sandbox: lo pide
//! la pagina que no declara icono, y el que no esta no se vuelve a pedir en la sesion.
//! Servidores solo en 127.0.0.1 y 127.0.0.2.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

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

fn path_of(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&buf);
    head.split_whitespace().nth(1).map(str::to_string)
}

/// Sirve en `host` una pagina en cualquier ruta, sin `/favicon.ico`, y apunta lo pedido.
fn server(host: &str, page: &'static str) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind((host, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let asked = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let asked = asked.clone();
            std::thread::spawn(move || {
                while let Some(path) = path_of(&mut s) {
                    asked.lock().unwrap().push(path.clone());
                    let (status, body) = if path == "/favicon.ico" { ("404 Not Found", "no") } else { ("200 OK", page) };
                    let out = format!("HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    (port, log)
}

/// Al cargar cambia el titulo cuando Resource Timing ya ensena el icono (llego su respuesta). El
/// que el navegador no vuelve a pedir no tiene respuesta ni entrada.
const PAGE: &str = r#"<!doctype html><title>cargando</title><script>
onload = () => {
  document.title = 'listo' + location.pathname;
  const look = () => performance.getEntriesByType('resource').some(e => e.name.endsWith('/favicon.ico'))
    ? document.title = 'pedido' + location.pathname : setTimeout(look, 50);
  look();
};
</script>"#;

#[test]
fn a_missing_favicon_is_asked_once_per_origin() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (one, asked_one) = server("127.0.0.1", PAGE);
    let (two, asked_two) = server("127.0.0.2", PAGE);
    let go = |url: String, title: &str| format!("navegar {url}\nesperar_carga\nesperar_titulo {title} 120\n");
    let script = [
        go(format!("http://127.0.0.1:{one}/a"), "pedido/a"),
        go(format!("http://127.0.0.1:{one}/b"), "listo/b"),
        "esperar 500\ntitulo titulo.txt\njs fetch('/fin').then(() => document.title = 'fin')\nesperar_titulo fin 120\n".into(),
        go(format!("http://127.0.0.2:{two}/c"), "pedido/c"),
        "salir\n".into(),
    ]
    .concat();
    let dir = std::env::temp_dir().join(format!("sillar-favicon-{}", std::process::id()));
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
    let code = sillar::app::run(opts, std::time::Instant::now());
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let second = std::fs::read_to_string(dir.join("titulo.txt")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{:?} {:?} registro: {log}", asked_one.lock().unwrap(), asked_two.lock().unwrap());
    // La segunda pagina del mismo origen no lo pide: ni respuesta ni entrada.
    assert!(second.contains("listo/b"), "{second} {log}");
    let icons = |asked: &Mutex<Vec<String>>| asked.lock().unwrap().iter().filter(|p| *p == "/favicon.ico").count();
    assert_eq!((icons(&asked_one), icons(&asked_two)), (1, 1), "{:?} registro: {log}", asked_one.lock().unwrap());
}
