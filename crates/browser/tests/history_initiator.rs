//! Volver a pedir una entrada del historial la pide como la primera vez: quien la pidio, su
//! `Referer`, sus cookies `SameSite` y lo que puede alcanzar de la red local son los de entonces,
//! no los de una navegacion del navegador. Si no, otro sitio navega a una direccion, sale y vuelve
//! atras, y la peticion lleva las cookies `Strict` (CSRF).
//!
//! Servidor solo en 127.0.0.1; `localhost` hace de otro sitio.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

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

/// Lo que se pidio de `/v`: la consulta, `Sec-Fetch-Site`, las cookies `SameSite` que llegaron
/// (`s`: `Strict`; `l`: `Lax`) y el anfitrion del `Referer`.
static SEEN: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// Los servidores cuya siguiente peticion de `/v` recibe algo que no es HTTP. Por puerto: las
/// pruebas corren a la vez y lo que rompe una no es para otra.
static BREAK: Mutex<Vec<u16>> = Mutex::new(Vec::new());

/// Abre `/v` en una ventana emergente al hacer clic.
const OPENER: &str =
    "<!doctype html><title>otro</title><body style='height:2000px' onclick=\"window.open('http://127.0.0.1:' + location.port + '/v' + location.search)\">";

/// Si tocaba romper la respuesta de este servidor; solo una vez.
fn broke(port: u16) -> bool {
    let mut broken = BREAK.lock().unwrap();
    broken.iter().position(|p| *p == port).map(|i| broken.remove(i)).is_some()
}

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
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
        let port = s.local_addr().map_or(0, |a| a.port());
        let mut cookie = String::new();
        let body = match path {
            // Deja una cookie de cada clase.
            "/pon" => {
                cookie = "Set-Cookie: s=1; SameSite=Strict; Path=/\r\nSet-Cookie: l=1; SameSite=Lax; Path=/\r\n".into();
                "<!doctype html><title>puesto</title>".to_string()
            }
            "/v" => {
                if broke(port) {
                    let _ = s.write_all(b"esto no es HTTP\r\n\r\n");
                    return;
                }
                let site = header("sec-fetch-site").unwrap_or_else(|| "-".into());
                let cookies = header("cookie").unwrap_or_default();
                let has = |c: &str, name: &'static str| if cookies.contains(c) { name } else { "" };
                let from = header("referer").map_or("-".into(), |r| r.split('/').nth(2).unwrap_or("").split(':').next().unwrap_or("").to_string());
                let mut seen = SEEN.lock().unwrap();
                seen.push((query.to_string(), format!("{site} {}{} {from}", has("s=1", "s"), has("l=1", "l"))));
                let tag = query.split('&').next().unwrap_or("");
                let n = seen.iter().filter(|(q, _)| q.split('&').next() == Some(tag)).count();
                format!("<!doctype html><title>{tag}{n}.</title><body style='height:2000px'>v")
            }
            "/fin" => "<!doctype html><title>fin</title><body style='height:2000px'>fin".to_string(),
            "/otro" => OPENER.to_string(),
            "/romper" => {
                BREAK.lock().unwrap().push(port);
                "ok".to_string()
            }
            // Su puerto vuelve a ser de este equipo (ver `sillar_net::test_local_port`).
            "/dentro" => {
                sillar_net::test_local_port(port);
                String::new()
            }
            _ => String::new(),
        };
        let status = if body.is_empty() && path != "/dentro" { "404 Not Found" } else { "200 OK" };
        let answer = format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{cookie}\r\n{body}", body.len());
        if s.write_all(answer.as_bytes()).is_err() {
            return;
        }
    }
}

/// Un servidor en 127.0.0.1; devuelve su puerto.
fn listen() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(s) = s else { continue };
            std::thread::spawn(move || serve(s));
        }
    });
    port
}

/// Lo que se pidio de `/v?tag...`, en orden.
fn seen(tag: &str) -> Vec<String> {
    SEEN.lock().unwrap().iter().filter(|(q, _)| q.split('&').next() == Some(tag)).map(|(_, s)| s.clone()).collect()
}

struct Browser {
    dir: PathBuf,
    port: u16,
}

impl Browser {
    fn new(name: &str) -> Browser {
        let dir = std::env::temp_dir().join(format!("sillar-iniciador-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Browser { dir, port: listen() }
    }

    fn victim(&self, rest: &str) -> String {
        format!("http://127.0.0.1:{}/{rest}", self.port)
    }

    fn other(&self, rest: &str) -> String {
        format!("http://localhost:{}/{rest}", self.port)
    }

    fn run(&self, script: &str) {
        std::fs::write(self.dir.join("guion.txt"), format!("{script}salir\n")).unwrap();
        let options = Options {
            profile_dir: Some(self.dir.join("perfil")),
            custom_profile: true,
            test_script: Some(self.dir.join("guion.txt")),
            window_size: Some((900, 600)),
            child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
            no_gpu: true,
            lang: sillar_strings::Lang::parse("es"),
            ..Options::default()
        };
        assert_eq!(sillar::app::run(options, Instant::now()), 0);
        let log = std::fs::read_to_string(self.dir.join("prueba.log")).unwrap_or_default();
        assert!(log.is_empty(), "{log}");
    }

    fn remove(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Espera a que el titulo empiece por `title`.
fn wait(title: &str) -> String {
    format!("esperar_titulo {title} 60\n")
}

/// Sale de la pagina por su cuenta, con gesto (asi los botones no se la saltan).
fn leave(to: &str) -> String {
    format!("clic 200 300\njs location.href = '{to}'\n{}", wait("fin"))
}

/// Las cabeceras de la primera vez: desde `localhost`, sin la cookie `Strict`.
const ASKED: &str = "cross-site l localhost";

/// Otro sitio abre una pagina en una emergente; volver a ella por cualquier via la pide igual.
/// La recarga que pide la propia pagina es suya, y es lo que se repite despues.
#[test]
fn a_page_entry_is_requested_again_as_whoever_first_asked_for_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("vias");
    let steps = [
        format!("navegar {}\n{}", b.victim("pon"), wait("puesto")),
        format!("navegar {}\n{}", b.other("otro?vias"), wait("otro")),
        format!("clic 200 300\n{}", wait("vias1.")),
        // `history.back()`.
        leave("/fin"),
        format!("js history.back()\n{}", wait("vias2.")),
        // El boton.
        leave("/fin"),
        format!("orden volver\n{}", wait("vias3.")),
        format!("orden recargar\n{}", wait("vias4.")),
        leave("/fin"),
        format!("js navigation.traverseTo(navigation.entries()[navigation.currentEntry.index - 1].key)\n{}", wait("vias5.")),
        format!("orden duplicar\n{}", wait("vias6.")),
        // Cerrar y reabrir.
        format!("tecla ctrl+w\ntecla ctrl+shift+t\n{}", wait("vias7.")),
        // Descartar y volver a activar (la emergente es la segunda).
        format!("tecla ctrl+1\ndescartar 1\ntecla ctrl+2\n{}", wait("vias8.")),
        // Reintentar tras una pagina de error.
        leave("/fin"),
        format!(
            "js fetch('/romper').then(function () {{ document.title = 'roto' }})\nesperar_titulo roto 60\norden volver\nesperar_carga\norden recargar\n{}",
            wait("vias9.")
        ),
        // La recarga que pide la pagina es de su origen, como en Chrome.
        format!("js location.reload()\n{}", wait("vias10.")),
        leave("/fin"),
        format!("orden volver\n{}", wait("vias11.")),
    ];
    b.run(&steps.concat());
    let own = "same-origin sl 127.0.0.1";
    let want = [ASKED, ASKED, ASKED, ASKED, ASKED, ASKED, ASKED, ASKED, ASKED, own, own];
    assert_eq!(seen("vias"), want);
    b.remove();
}

/// La entrada que anade el propio documento es suya, con el `Referer` con el que llego, como en
/// Chrome.
#[test]
fn an_entry_the_document_adds_is_its_own() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("propia");
    let steps = [
        format!("navegar {}\n{}", b.victim("pon"), wait("puesto")),
        format!("navegar {}\n{}", b.other("otro?propia"), wait("otro")),
        // En una emergente, que no se guarda en la cache de ida y vuelta: volver la pide.
        format!("clic 200 300\n{}", wait("propia1.")),
        "js history.pushState(1, '', '?propia&p')\n".to_string(),
        leave("/fin"),
        format!("orden volver\n{}", wait("propia2.")),
    ];
    b.run(&steps.concat());
    assert_eq!(seen("propia"), [ASKED, "same-origin sl localhost"]);
    b.remove();
}

/// Lo que escribe el usuario sigue siendo suyo al volver: `none` y con la cookie `Strict`.
#[test]
fn what_the_user_typed_stays_theirs_when_going_back() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("escrita");
    let steps = [
        format!("navegar {}\n{}", b.victim("pon"), wait("puesto")),
        format!("navegar {}\n{}", b.victim("v?mia"), wait("mia1.")),
        leave("/fin"),
        format!("orden volver\n{}", wait("mia2.")),
        format!("orden recargar\n{}", wait("mia3.")),
        // La entrada que anade entonces el documento es suya, como en Chrome.
        "js history.pushState(1, '', '?mia&p')\n".to_string(),
        leave("/fin"),
        format!("orden volver\n{}", wait("mia4.")),
    ];
    b.run(&steps.concat());
    assert_eq!(seen("mia"), ["none sl -", "none sl -", "none sl -", "same-origin sl -"]);
    b.remove();
}

/// Lo que hay en disco de una sesion guarda quien pidio cada entrada.
#[test]
fn a_restored_session_asks_for_its_pages_as_they_were_asked() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("sesion");
    let first = [
        "orden inicio_continuar\n".to_string(),
        format!("navegar {}\n{}", b.victim("pon"), wait("puesto")),
        format!("navegar {}\n{}", b.victim("v?escrita"), wait("escrita1.")),
        format!("tecla ctrl+t\nnavegar {}\n{}", b.other("otro"), wait("otro")),
        format!("js location.href = '{}'\n{}", b.victim("v?ajena"), wait("ajena1.")),
    ];
    b.run(&first.concat());
    let second = [wait("ajena2."), format!("tecla ctrl+1\n{}", wait("escrita2."))];
    b.run(&second.concat());
    assert_eq!(seen("ajena"), [ASKED, ASKED]);
    assert_eq!(seen("escrita"), ["none sl -"; 2]);
    b.remove();
}

/// Lo que pidio una pagina de la red publica sigue sin alcanzar la red local al volver a ello,
/// tambien si su direccion lleva ahora dentro.
#[test]
fn a_page_entry_asked_from_the_public_network_does_not_reach_the_local_one_later() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("red");
    let far = listen();
    sillar_net::test_public_port(far);
    let at_far = |rest: &str| format!("http://127.0.0.1:{far}/{rest}");
    let steps = [
        format!("navegar {}\n{}", at_far("fin"), wait("fin")),
        format!("js location.href = '/v?red'\n{}", wait("red1.")),
        // Con la barra: la proteccion de red local no deja que se vaya solo.
        format!("navegar {}\n{}", b.victim("fin"), wait("fin")),
        format!("js fetch('{}', {{ mode: 'no-cors' }}).then(function () {{ document.title = 'hecho' }})\n{}", at_far("dentro"), wait("hecho")),
        "orden volver\nesperar_carga\n".to_string(),
    ];
    b.run(&steps.concat());
    assert_eq!(seen("red").len(), 1);
    b.remove();
}
