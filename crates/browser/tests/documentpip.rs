//! Document Picture-in-Picture con el navegador entero y el renderer real en su sandbox: la
//! ventana se abre solo con un gesto y en blanco, la pagina que la pide la llena y la maneja,
//! sus botones vuelven a la pestana y cierran, y se va al navegar cualquiera de las dos.
//!
//! En modo de prueba la ventana no se pone encima de las demas ni se activa, y el raton del
//! usuario no le llega. Servidores solo en 127.0.0.1.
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

fn server(page: &'static str) -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                while let Some(path) = read_path(&mut s) {
                    let body = if path == "/otra" { "<!doctype html><title>otra</title>" } else { page };
                    let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n", body.len());
                    if s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

struct Out {
    titles: Vec<String>,
    floating: Vec<String>,
    log: String,
    /// Capturas de la ventana flotante: (nombre, ancho, alto, RGBA).
    shots: Vec<(String, u32, u32, Vec<u8>)>,
}

impl Out {
    fn color(&self, name: &str, x: u32, y: u32) -> [u8; 3] {
        let (_, w, _, px) = self.shots.iter().find(|s| s.0 == name).unwrap_or_else(|| panic!("falta la captura {name}\n{}", self.log));
        let at = (y * w + x) as usize * 4;
        [px[at], px[at + 1], px[at + 2]]
    }
}

fn run(tag: &str, url: String, script: &str, offered: bool) -> Out {
    let dir = std::env::temp_dir().join(format!("sillar-documento-flotante-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        scale: Some(1.0),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        document_pip: offered,
        urls: vec![url],
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let lines = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default().lines().map(str::to_string).collect::<Vec<_>>();
    let (titles, floating) = (lines("titulos.txt"), lines("flotante.txt"));
    assert_eq!(code, 0, "{log}\n{titles:?}\n{floating:?}");
    assert!(!log.contains("plazo agotado"), "{log}\n{titles:?}\n{floating:?}");
    let mut shots = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with(".png") {
            let img = sillar_image::decode(&std::fs::read(e.path()).unwrap(), &Default::default()).unwrap();
            shots.push((name, img.width, img.height, img.rgba));
        }
    }
    let out = Out { titles, floating, log, shots };
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// El boton de la pagina pide la ventana y la llena; el titulo va diciendo lo que pasa.
const PAGE: &str = r#"<!doctype html><title>cargando</title>
<style>body{margin:0} #b{display:block;width:300px;height:100px}</style>
<button id=b>flotar</button><div id=move>contenido</div><iframe id=f></iframe>
<script>
const say = t => document.title = t;
const dpip = documentPictureInPicture;
const name = p => p.then(() => 'abierta', e => e.name);
// Fuera del documento ya no responde por su `id`.
const box = move;
let pip, entered = [], options = {width: 400, height: 300};
dpip.onenter = e => entered.push(e.type, e.window === dpip.window, e.isTrusted, e instanceof DocumentPictureInPictureEvent);
b.onclick = async () => {
  try {
    const before = [await name(dpip.requestWindow({width: 100})), await name(f.contentWindow.documentPictureInPicture.requestWindow())];
    const asked = dpip.requestWindow(options);
    const again = name(dpip.requestWindow(options));
    pip = await asked;
    const d = pip.document;
    d.head.innerHTML = '<style>body{margin:0;background:rgb(0,128,0)} button{display:block;width:200px;height:100px;border:0;background:rgb(0,0,255)}</style>';
    const inner = d.createElement('button');
    inner.onclick = async () => {
      const act = [navigator.userActivation.isActive, pip.navigator.userActivation.isActive];
      const nested = await name(pip.documentPictureInPicture.requestWindow());
      const x = pip.screenX;
      pip.moveTo(700, 500);
      pip.resizeTo(500, 432);
      let spent = 'no';
      try { pip.resizeBy(10, 10); } catch (e) { spent = e.name; }
      pip.onresize = () => say(['clic', ...act, nested, spent, x === pip.screenX, pip.innerWidth, pip.innerHeight].join());
    };
    d.body.append(inner, box);
    pip.onpagehide = () => {
      document.body.append(box);
      setTimeout(() => say(['cerrada', pip.closed, dpip.window, box.ownerDocument === document].join()), 100);
    };
    let locked = 'no';
    try { pip.resizeTo(300, 300); } catch (e) { locked = e.name; }
    const moved = box.ownerDocument === d;
    setTimeout(async () => say(['abierta', ...before, await again, locked, moved, pip.innerWidth, pip.innerHeight,
      pip.matchMedia('(display-mode: picture-in-picture)').matches, matchMedia('(display-mode: picture-in-picture)').matches,
      dpip.window === pip, pip.opener === window, pip.location.href, d.compatMode, ...entered].join()), 100);
  } catch (e) { say('rechazo ' + e.name + ' ' + e.message); }
};
say('listo');
</script>"#;

const NOTE: &str = "titulo titulos.txt\ndocumento_flotante flotante.txt\n";

#[test]
fn a_gesture_opens_a_blank_window_that_the_page_fills_and_closes() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server(PAGE);
    let origin = format!("http://127.0.0.1:{port}");
    let script = format!(
        "esperar_titulo listo 120\n\
         js name(dpip.requestWindow()).then(n => say('sin_gesto ' + n))\nesperar_titulo sin_gesto 60\n{NOTE}\
         clic 100 130\nesperar_titulo abierta 60\n{NOTE}\
         esperar 700\ndocumento_flotante_capturar abierta.png\n\
         documento_flotante_clic 50 50\nesperar_titulo clic 60\n{NOTE}\
         documento_flotante_clic cerrar\nesperar_titulo cerrada 60\n{NOTE}\
         js options = {{disallowReturnToOpener: true}}; say('otra_vez')\nesperar_titulo otra_vez 60\n\
         clic 100 130\nesperar_titulo abierta 60\n{NOTE}\
         js pip.close()\nesperar_titulo cerrada 60\n{NOTE}\
         js options = {{}}; say('tercera')\nesperar_titulo tercera 60\n\
         clic 100 130\nesperar_titulo abierta 60\n\
         tecla ctrl+t\nesperar 300\ndocumento_flotante_clic volver\nesperar_titulo cerrada 60\n{NOTE}\
         clic 100 130\nesperar_titulo abierta 60\n\
         js pip.location = '/otra'\nesperar_titulo cerrada 60\n{NOTE}\
         clic 100 130\nesperar_titulo abierta 60\n\
         navegar {origin}/otra\nesperar_titulo otra 60\n{NOTE}salir\n"
    );
    let o = run("flujo", format!("{origin}/"), &script, true);
    let titles: Vec<&str> = o.titles.iter().map(String::as_str).collect();
    let open = |size: &str| {
        format!(
            "abierta,TypeError,NotAllowedError,NotAllowedError,NotAllowedError,true,{size},true,false,true,true,about:blank,CSS1Compat,enter,true,true,true"
        )
    };
    // `requestWindow({width})` sin `height` es un `RangeError` y no gasta el gesto.
    let first = open("400,300").replacen("TypeError", "RangeError", 1);
    assert_eq!(titles[0], "sin_gesto NotAllowedError", "{}", o.log);
    assert_eq!(titles[1], first, "{}", o.log);
    assert_eq!(titles[2], "clic,true,true,NotAllowedError,NotAllowedError,true,500,400", "{}", o.log);
    assert_eq!(titles[3], "cerrada,true,,true", "{}", o.log);
    assert!(titles[4].starts_with("abierta,RangeError,"), "{titles:?}");
    assert_eq!(&titles[5..], ["cerrada,true,,true", "cerrada,true,,true", "cerrada,true,,true", "otra"], "{}", o.log);
    let shown = |line: &str| line.replace(&origin, "ORIGEN");
    let floating: Vec<String> = o.floating.iter().map(|l| shown(l)).collect();
    assert_eq!(
        floating,
        [
            "sin_flotante_documento",
            "flotante_documento 400x300 origen ORIGEN con_volver con_pagina a_la_vista",
            "flotante_documento 500x400 origen ORIGEN con_volver con_pagina a_la_vista",
            "sin_flotante_documento",
            "flotante_documento 360x270 origen ORIGEN sin_volver con_pagina a_la_vista",
            "sin_flotante_documento",
            "sin_flotante_documento",
            "sin_flotante_documento",
            "sin_flotante_documento",
        ],
        "{}",
        o.log
    );
    // La barra del origen arriba; debajo, lo que la pagina puso: su boton azul sobre verde.
    assert_eq!(o.color("abierta.png", 150, 16), [0x20, 0x21, 0x24], "{}", o.log);
    assert_eq!(o.color("abierta.png", 50, 80), [0, 0, 255], "{}", o.log);
    assert_eq!(o.color("abierta.png", 350, 250), [0, 128, 0], "{}", o.log);
}

#[test]
fn it_does_not_exist_unless_asked_for() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server(
        "<!doctype html><title>x</title><script>document.title = 'hay ' + [typeof window.documentPictureInPicture, 'DocumentPictureInPictureEvent' in window, 'DocumentPictureInPicture' in window].join()</script>",
    );
    let o = run("apagada", format!("http://127.0.0.1:{port}/"), "esperar_titulo hay 120\ntitulo titulos.txt\nsalir\n", false);
    assert_eq!(o.titles, ["hay undefined,false,false"], "{}", o.log);
}
