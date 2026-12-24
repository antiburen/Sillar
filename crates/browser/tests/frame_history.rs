//! El historial de la pestana cuenta lo que los marcos hacen dentro de su documento (`pushState`,
//! `replaceState`, fragmentos): el navegador entero, con el renderer real en su sandbox.
//!
//! Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use rsm_sys::sandbox;
use rsmium::app::{ChildLaunch, Options};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Instant;

#[test]
fn engine_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::renderer::child_main(rsmium::renderer::ENGINE);
    }
}

#[test]
fn media_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::media::child_entry();
    }
}

#[test]
fn gpu_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::gpu::child_entry();
    }
}

fn args(entry: &str) -> Vec<std::ffi::OsString> {
    [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()
}

/// La pagina de arriba: un marco (del mismo origen, o de otro sitio con `?otro`) y en el titulo lo
/// ultimo que diga.
const OUTER: &str = "<!doctype html><title>fuera</title><iframe name=m style='width:600px;height:400px'></iframe><script>\
    onmessage = function (e) { document.title = e.data };\
    document.querySelector('iframe').src = (location.search ? 'http://localhost:' + location.port : '') + '/dentro';\
    </script>";

/// El marco obedece lo que le manda la de arriba y le cuenta donde esta: como se entero, su
/// fragmento, `history.state.n`, `history.length` y sus entradas de `navigation`.
const INNER: &str = "<!doctype html><title>dentro</title><script>\
    function di(how) { parent.postMessage([how, location.hash.slice(1) || '-', history.state ? history.state.n : '-', \
    history.length, navigation.entries().length].join('_'), '*') }\
    onpopstate = function () { di('pop') };\
    onmessage = function (e) { (0, eval)(e.data) };\
    di('lista');\
    </script>";

const BEFORE: &str = "<!doctype html><title>antes</title>";

fn serve(mut s: TcpStream) {
    let mut buf = Vec::new();
    let mut b = [0u8; 4096];
    loop {
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut b) {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&b[..n]),
            }
        }
        let end = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(0) + 4;
        let head = String::from_utf8_lossy(&buf[..end]).into_owned();
        buf.drain(..end);
        let target = head.split(' ').nth(1).unwrap_or("/");
        let path = target.split(['?', '#']).next().unwrap_or("/");
        let body = match path {
            "/antes" => BEFORE,
            "/fuera" => OUTER,
            "/dentro" => INNER,
            _ => "",
        };
        let status = if body.is_empty() { "404 Not Found" } else { "200 OK" };
        let answer = format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: max-age=600\r\n\r\n{body}", body.len());
        if s.write_all(answer.as_bytes()).is_err() {
            return;
        }
    }
}

struct Browser {
    dir: PathBuf,
    port: u16,
}

impl Browser {
    fn new(tag: &str) -> Browser {
        let dir = std::env::temp_dir().join(format!("rsmium-marcos-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(s) = s else { continue };
                std::thread::spawn(move || serve(s));
            }
        });
        Browser { dir, port }
    }

    /// Carga `/antes` y despues `/fuera` y ejecuta `script`, cuyas esperas de titulo son lo que se
    /// comprueba: el titulo lo pone la pagina, con lo que le dice su marco.
    fn run(&self, query: &str, script: &str) {
        let port = self.port;
        let start = format!(
            "navegar http://127.0.0.1:{port}/antes\nesperar_carga\nesperar_titulo antes 180\n\
             navegar http://127.0.0.1:{port}/fuera{query}\nesperar_titulo lista_-_-_ 180\n"
        );
        std::fs::write(self.dir.join("guion.txt"), format!("{start}{script}salir\n")).unwrap();
        let options = Options {
            profile_dir: Some(self.dir.join("perfil")),
            custom_profile: true,
            test_script: Some(self.dir.join("guion.txt")),
            window_size: Some((900, 600)),
            child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
            no_gpu: true,
            lang: rsm_strings::Lang::parse("es"),
            ..Options::default()
        };
        assert_eq!(rsmium::app::run(options, Instant::now()), 0);
        let log = std::fs::read_to_string(self.dir.join("prueba.log")).unwrap_or_default();
        assert!(log.is_empty(), "{log}");
    }

    fn remove(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Una orden para el marco (sin comillas dobles), y el titulo que se espera despues.
fn inner(code: &str, want: &str) -> String {
    format!("js frames[0].postMessage(\"{code}\", '*')\nesperar_titulo {want} 60\n")
}

/// Una tecla y el titulo que se espera despues.
fn key(keys: &str, want: &str) -> String {
    format!("tecla {keys}\nesperar_titulo {want} 60\n")
}

/// Un gesto del usuario sobre el marco.
const CLICK: &str = "clic 200 300\n";

/// El marco del mismo origen y el de otro sitio, en otro proceso.
const FRAMES: [(&str, &str); 2] = [("mismo", ""), ("otro", "?otro")];

/// `history.back()` en un marco que hizo `pushState` vuelve dentro del marco: antes se llevaba la
/// pestana a la pagina anterior.
#[test]
fn back_in_a_frame_after_push_state_stays_on_the_page() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    for (kind, query) in FRAMES {
        let b = Browser::new(&format!("volver-{kind}"));
        // Pestana nueva, `/antes`, `/fuera` y la del marco.
        b.run(query, &inner("history.pushState({ n: 2 }, '', '#dos'); history.back()", "pop_-_-_4_2"));
        b.remove();
    }
}

/// Con gestos, atras y adelante recorren lo que el marco anadio (`pushState`, un fragmento, con
/// `replaceState` en medio), tambien desde su `navigation`; la pagina cuenta las entradas y sigue
/// con las suyas.
#[test]
fn the_tab_goes_back_and_forward_through_what_a_frame_added() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    for (kind, query) in FRAMES {
        let b = Browser::new(&format!("recorrer-{kind}"));
        let script = [
            CLICK.into(),
            inner("history.pushState({ n: 1 }, '', '#uno'); di('puso')", "puso_uno_1_4_2"),
            CLICK.into(),
            inner("history.replaceState({ n: 2 }, '', '#dos'); di('cambio')", "cambio_dos_2_4_2"),
            CLICK.into(),
            inner("location.hash = 'tres'; di('frag')", "frag_tres_-_5_3"),
            key("alt+left", "pop_dos_2_5_3"),
            key("alt+left", "pop_-_-_5_3"),
            key("alt+right", "pop_dos_2_5_3"),
            inner("navigation.back()", "pop_-_-_5_3"),
            inner("navigation.forward()", "pop_dos_2_5_3"),
            inner("history.go(-1)", "pop_-_-_5_3"),
            // La pagina: las entradas de la pestana y, de su origen, `/antes` y ella.
            "js document.title = ['arriba', history.length, navigation.entries().length].join('_')\nesperar_titulo arriba_5_2 60\n".into(),
            key("alt+left", "antes"),
        ];
        b.run(query, &script.concat());
        b.remove();
    }
}

/// La pagina tambien recorre lo que anadio su marco, llamando al `history` y al `navigation` de el
/// (mismo origen).
#[test]
fn the_page_can_traverse_what_its_frame_added() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("desde-arriba");
    let child = |code: &str, want: &str| format!("js document.querySelector('iframe').contentWindow.{code}\nesperar_titulo {want} 60\n");
    let script = [
        CLICK.into(),
        inner("history.pushState({ n: 1 }, '', '#uno'); di('puso')", "puso_uno_1_4_2"),
        child("history.back()", "pop_-_-_4_2"),
        child("history.forward()", "pop_uno_1_4_2"),
        child("navigation.back()", "pop_-_-_4_2"),
        child("navigation.forward()", "pop_uno_1_4_2"),
        child("navigation.navigate('#dos')", "pop_dos_-_5_3"),
        "js var w = document.querySelector('iframe').contentWindow; w.onpopstate = null; w.navigation.back({ info: 'x' }).finished.then(function () { document.title = 'fin' })\nesperar_titulo fin 60\n".to_string(),
    ];
    b.run("", &script.concat());
    b.remove();
}

/// Con la pestana llena el navegador no anade lo del marco: le manda la lista que queda, y el
/// recorrido que pidio a la entrada que ya no tiene se rechaza en vez de quedarse sin contestar.
#[test]
fn a_traversal_to_an_entry_the_tab_does_not_keep_is_refused() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("tope-marco");
    let script = [
        "tope_historial 3\n".to_string(),
        inner(
            "var k = navigation.currentEntry.key; history.pushState({ n: 1 }, '', '#uno'); \
             navigation.traverseTo(k).finished.catch(function (e) { di(e.name) })",
            "InvalidStateError_uno_1_3_1",
        ),
    ];
    b.run("?otro", &script.concat());
    // La pagina de arriba: lo mas antiguo se olvida y ella aun lo tiene en su lista.
    let top = "tope_historial 3\n\
        js window.k = navigation.entries()[0].key; history.pushState(null, '', '#1'); history.pushState(null, '', '#2'); \
        navigation.traverseTo(k).finished.catch(function (e) { document.title = e.name + '_' + navigation.entries().length })\n\
        esperar_titulo InvalidStateError_3 60\n";
    b.run("", top);
    b.remove();
}

/// Quitar el marco abandona el recorrido que habia pedido.
#[test]
fn removing_the_frame_aborts_its_pending_traversal() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("quitar");
    let remove = "js var f = document.querySelector('iframe'); var r = f.contentWindow.navigation.back(); r.committed.catch(function () {}); \
        r.finished.catch(function (e) { document.title = e.name }); f.remove()\nesperar_titulo AbortError 60\n";
    let script = [CLICK.to_string(), inner("history.pushState({ n: 1 }, '', '#uno'); di('puso')", "puso_uno_1_4_2"), remove.to_string()];
    b.run("", &script.concat());
    b.remove();
}

/// Lo que un marco anade sin ningun gesto del usuario no le atrapa: atras sale de la pagina.
#[test]
fn what_a_frame_adds_without_a_gesture_does_not_hold_the_user() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("sin-gesto");
    let script = [inner("for (var n = 1; n < 4; n++) history.pushState({ n: n }, '', '#' + n); di('puso')", "puso_3_3_6_4"), key("alt+left", "antes")];
    b.run("?otro", &script.concat());
    b.remove();
}
