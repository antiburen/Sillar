//! El teclado de extremo a extremo: lo que se escribe con AltGr llega a la pagina y no dispara
//! atajos del navegador.
//!
//! Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::TcpListener;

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

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>Teclas</title><textarea style='width:100vw;height:100vh'></textarea>\
    <script>var n = 0; var z = devicePixelRatio; addEventListener('keydown', e => { if (e.ctrlKey && e.altKey) n++;\
    if (location.search && (e.ctrlKey && (e.key === 'l' || e.key === 'w') || e.key === 'F5')) e.preventDefault(); });</script>";

fn serve() -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in server.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut head = [0u8; 4096];
                if s.read(&mut head).unwrap_or(0) == 0 {
                    return;
                }
                let out =
                    format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{PAGE}", PAGE.len());
                let _ = s.write_all(out.as_bytes());
            });
        }
    });
    port
}

/// El guion en una ventana con la pagina de prueba; si no acaba bien, se ensena lo que dijo.
fn run(name: &str, script: &str) {
    let port = serve();
    let dir = std::env::temp_dir().join(format!("sillar-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), script.replace("PAGINA", &format!("http://127.0.0.1:{port}/"))).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec![format!("http://127.0.0.1:{port}/")],
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}");
}

#[test]
fn the_page_sees_shortcuts_first() {
    let value = "js document.title='X['+document.querySelector('textarea').value+']'";
    let check = |mark: &str, text: &str| format!("{}\nesperar_titulo {mark}[{text}] 60\n", value.replace('X', mark));
    // Sin anularla, Ctrl+L va a la barra y lo que se escribe detras tambien, sin colarse en la pagina.
    let mut script = String::from("esperar_titulo Teclas 120\nclic 300 300\ntecla ctrl+l\nteclear barra\n");
    script += &check("a", "");
    // Anulados: Ctrl+L deja el foco en la pagina y F5 no la recarga; cerrar la pestana no se anula.
    script += "tecla ctrl+t\nnavegar PAGINA?anular\nesperar_carga\nesperar_titulo Teclas 120\nclic 300 300\ntecla ctrl+l\nteclear si\n";
    script += &check("b", "si");
    script += "tecla f5\nesperar_carga\n";
    script += &check("c", "si");
    script += "tecla ctrl+w\nesperar_titulo a[] 60\nsalir\n";
    run("atajos", &script);
}

#[test]
fn altgr_types_into_the_page() {
    // Dos pestanas, y en la segunda las teclas de la distribucion espanola: | @ # € ] y la ą de la
    // polaca (con los atajos de antes: cambiar de pestana, abrir la barra, ampliar y seleccionar todo).
    let typed: String = [("1", "|"), ("2", "@"), ("3", "#"), ("e", "€"), ("plus", "]"), ("a", "ą")]
        .iter()
        .map(|(key, text)| format!("tecla ctrl+alt+{key}\nteclear {text}\n"))
        .collect();
    let script = format!(
        "esperar_titulo Teclas 120\ntecla ctrl+t\nnavegar PAGINA\nesperar_carga\nesperar_titulo Teclas 120\n\
         clic 300 300\n{typed}\
         js document.title='v:'+document.querySelector('textarea').value+'/'+(devicePixelRatio===z)+'/'+n\n\
         esperar_titulo v:|@#€]ą/true/6 60\nsalir\n"
    );
    run("altgr", &script);
}

#[test]
fn a_held_key_repeats_in_the_page() {
    let script = "esperar_titulo Teclas 120\nclic 300 300\n\
         js window.R=[]; addEventListener('keydown', e => R.push(e.key+':'+e.repeat)); document.title='listo'\n\
         esperar_titulo listo 60\ntecla a\ntecla a repetida\n\
         js document.title='R['+R.join()+']'\n\
         esperar_titulo R[a:false,a:true] 60\nsalir\n";
    run("repetida", script);
}
