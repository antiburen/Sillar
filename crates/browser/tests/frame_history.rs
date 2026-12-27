//! El historial de la pestana cuenta lo que los marcos hacen, dentro de su documento (`pushState`,
//! `replaceState`, fragmentos) o cargando otro: el navegador entero, con el renderer real en su
//! sandbox.
//!
//! Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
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

/// Un documento de marco que dice quien es (`?a`), cuantas entradas hay y como se llego a el.
const PAG: &str = "<!doctype html><title>pag</title><body><script>\
    var n = location.search.slice(1);\
    function di(how) { parent.postMessage([how, n, history.length, performance.getEntriesByType('navigation')[0].type].join('_'), '*') }\
    function cuantas() { parent.postMessage(['ve', n, navigation.entries().length].join('_'), '*') }\
    onmessage = function (e) { (0, eval)(e.data) };\
    onload = function () { di('en') };\
    </script>";

/// Cien documentos seguidos en el marco, cada uno tras cargar el anterior y sin gesto de nadie.
const CHAIN: &str = "<!doctype html><title>cadena</title><body><script>\
    var n = +location.search.slice(1);\
    onload = function () { setTimeout(function () {\
        parent.postMessage(n < 100 ? 'paso_' + n : 'fin_' + history.length, '*');\
        if (n < 100) location.href = '/cadena?' + (n + 1) }, 0) };\
    </script>";

/// La pagina de arriba con el marco en lo que diga su consulta, contando sus `load`.
const HOLDER: &str = "<!doctype html><title>fuera</title><iframe style='width:600px;height:400px'></iframe><script>\
    var loads = 0; addEventListener('load', function () { loads++ });\
    onmessage = function (e) { document.title = e.data };\
    document.querySelector('iframe').src = '/' + location.search.slice(1);\
    </script>";

/// Un marco que empieza con lo que la pagina le escribe.
const WRITTEN: &str = "<!doctype html><title>fuera</title><iframe style='width:600px;height:400px'></iframe><script>\
    onmessage = function (e) { document.title = e.data };\
    document.querySelector('iframe').srcdoc = \"<script>parent.postMessage('escrito_' + history.length, '*')<\\/script>\";\
    </script>";

/// Un marco aislado (sin `allow-top-navigation`) y un hermano suyo.
const SANDBOXED: &str = "<!doctype html><title>fuera</title><iframe sandbox='allow-scripts' src='/pag?a'></iframe><iframe></iframe><script>\
    var sibling = false;\
    onmessage = function (e) { document.title = e.data;\
        if (!sibling && e.data.indexOf('en_a') === 0) { sibling = true; frames[1].location = '/pag?s' } };\
    </script>";

/// Un marco escrito en el HTML, que lee el analizador; con `?otro`, de otro sitio.
fn fixed(query: &str, port: u16) -> String {
    let at = if query == "otro" { format!("http://localhost:{port}") } else { String::new() };
    format!(
        "<!doctype html><title>fuera</title><script>onmessage = function (e) {{ document.title = e.data }};</script>\
         <iframe src='{at}/pag?a' style='width:600px;height:400px'></iframe>"
    )
}

/// El mismo marco, pero lo inserta un script.
const SCRIPTED: &str = "<!doctype html><title>fuera</title><body><script>\
    onmessage = function (e) { document.title = e.data };\
    var f = document.createElement('iframe'); f.src = '/pag?a'; f.style = 'width:600px;height:400px';\
    document.body.appendChild(f);\
    </script>";

/// Dos niveles de marcos escritos en el HTML; el de en medio pasa lo que dice el de dentro.
const NESTED: &str = "<!doctype html><title>fuera</title><script>onmessage = function (e) { document.title = e.data };</script>\
    <iframe src='/medio' style='width:700px;height:500px'></iframe>";
const MIDDLE: &str = "<!doctype html><title>medio</title><script>onmessage = function (e) { parent.postMessage(e.data, '*') };</script>\
    <iframe src='/pag?a' style='width:600px;height:400px'></iframe>";

/// Los envios que ha recibido el servidor, y las veces que se le pidio `/cab?red`.
static POSTS: AtomicUsize = AtomicUsize::new(0);
static FAR: AtomicUsize = AtomicUsize::new(0);

/// Un documento que cuenta con que cabeceras se le pidio: el anfitrion del `Referer`,
/// `Sec-Fetch-Site`, si llego la cookie `SameSite=Strict`, cuantas entradas hay y si se llego
/// recorriendo el historial.
fn report(head: &str) -> String {
    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
    let from = header("referer").map_or("-".into(), |r| r.split('/').nth(2).unwrap_or("").split(':').next().unwrap_or("").to_string());
    let site = header("sec-fetch-site").unwrap_or_else(|| "-".into());
    let strict = if header("cookie").is_some_and(|c| c.contains("s=1")) { "s" } else { "-" };
    format!(
        "<!doctype html><title>cab</title><body><script>onmessage = function (e) {{ (0, eval)(e.data) }};\
         onload = function () {{ parent.postMessage(['cab', '{from}', '{site}', '{strict}', history.length, \
         performance.getEntriesByType('navigation')[0].type == 'back_forward' ? 'back' : 'new'].join('_'), '*') }};</script>"
    )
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
        if head.starts_with("POST ") {
            POSTS.fetch_add(1, Ordering::SeqCst);
            let length = head.lines().filter_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:")?.trim().parse::<usize>().ok()).next();
            while buf.len() < length.unwrap_or(0) {
                match s.read(&mut b) {
                    Ok(0) | Err(_) => return,
                    Ok(n) => buf.extend_from_slice(&b[..n]),
                }
            }
            buf.drain(..length.unwrap_or(0));
        }
        let target = head.split(' ').nth(1).unwrap_or("/");
        let path = target.split(['?', '#']).next().unwrap_or("/");
        if target == "/cab?red" {
            FAR.fetch_add(1, Ordering::SeqCst);
        }
        // Su puerto vuelve a ser de este equipo (ver `sillar_net::test_local_port`).
        if path == "/local" {
            sillar_net::test_local_port(s.local_addr().map_or(0, |a| a.port()));
        }
        let reported;
        let own;
        let body = match path {
            "/fijo" => {
                own = fixed(target.split_once('?').map_or("", |q| q.1), s.local_addr().map_or(0, |a| a.port()));
                own.as_str()
            }
            "/guion" => SCRIPTED,
            "/anidado" => NESTED,
            "/medio" => MIDDLE,
            "/cab" => {
                reported = report(&head);
                reported.as_str()
            }
            "/local" => "ok",
            "/antes" => BEFORE,
            "/fuera" => OUTER,
            "/dentro" => INNER,
            "/pag" => PAG,
            "/cadena" => CHAIN,
            "/marco" => HOLDER,
            "/escrito" => WRITTEN,
            "/aislado" => SANDBOXED,
            _ => "",
        };
        let status = if body.is_empty() { "404 Not Found" } else { "200 OK" };
        // Lo que cuenta sus cabeceras se pide siempre; la de arriba deja una cookie solo de su sitio.
        let cache = if path == "/cab" { "no-store" } else { "max-age=600" };
        let cookie = if path == "/marco" { "Set-Cookie: s=1; SameSite=Strict; Path=/\r\n" } else { "" };
        let answer = format!("HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nCache-Control: {cache}\r\n{cookie}\r\n{body}", body.len());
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

struct Browser {
    dir: PathBuf,
    port: u16,
}

impl Browser {
    fn new(tag: &str) -> Browser {
        let dir = std::env::temp_dir().join(format!("sillar-marcos-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Browser { dir, port: listen() }
    }

    /// Carga `/antes` y despues `/fuera` y ejecuta `script`, cuyas esperas de titulo son lo que se
    /// comprueba: el titulo lo pone la pagina, con lo que le dice su marco.
    fn run(&self, query: &str, script: &str) {
        self.open(&format!("fuera{query}"), "lista_-_-_", script);
    }

    /// Carga `/antes` y despues `/page`, espera el titulo `first` y sigue con `script`.
    fn open(&self, page: &str, first: &str, script: &str) {
        let port = self.port;
        let start = format!(
            "navegar http://127.0.0.1:{port}/antes\nesperar_carga\nesperar_titulo antes 180\n\
             navegar http://127.0.0.1:{port}/{page}\nesperar_titulo {first} 180\n"
        );
        self.launch(&format!("{start}{script}"));
    }

    /// Arranca con el perfil (con «continuar», restaura la sesion), ejecuta `script` y sale.
    fn launch(&self, script: &str) {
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

/// Una orden en la pagina de arriba y el titulo que se espera despues.
fn top(code: &str, want: &str) -> String {
    format!("js {code}\nesperar_titulo {want} 60\n")
}

/// Que el marco, que no tiene guion, termino de cargar en blanco.
const BLANKED: &str = "var f = document.querySelector('iframe'); f.onload = function () { f.onload = null; document.title = 'vacio' };";

/// Cargar otro documento en un marco anade una entrada; atras y adelante lo vuelven a cargar en el
/// marco, sin tocar la pagina de arriba ni su `load`. Las direcciones de otro origen no se ven.
#[test]
fn a_frame_that_loads_another_document_adds_an_entry_and_goes_back_to_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("documentos");
    let other = format!("http://localhost:{}/pag?c", b.port);
    let script = [
        CLICK.into(),
        inner("location.href = '/pag?b'", "en_b_4_navigate"),
        inner("cuantas()", "ve_b_2"),
        key("alt+left", "en_a_4_back_forward"),
        inner("cuantas()", "ve_a_2"),
        key("alt+right", "en_b_4_back_forward"),
        inner("history.back()", "en_a_4_back_forward"),
        top("history.forward()", "en_b_4_back_forward"),
        // De otro origen no se entera de lo de antes, ni el de antes de el.
        inner(&format!("location.href = '{other}'"), "en_c_5_navigate"),
        inner("cuantas()", "ve_c_1"),
        inner("history.back()", "en_b_5_back_forward"),
        inner("cuantas()", "ve_b_2"),
        top("document.title = ['arriba', history.length, navigation.entries().length, loads].join('_')", "arriba_5_2_1"),
        // Con los botones: a lo que habia al hacer el gesto, y de ahi fuera de la pagina.
        key("alt+left", "en_a_5_back_forward"),
        key("alt+left", "antes"),
    ];
    b.open("marco?pag?a", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Cien cambios de documento de un marco sin gesto del usuario no le atrapan.
#[test]
fn a_hundred_documents_in_a_frame_leave_one_back_to_get_out() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("cadena");
    let port = b.port;
    // Cada documento dice por donde va, y el plazo es de cada navegacion, no de las cien juntas.
    b.launch(&format!(
        "navegar http://127.0.0.1:{port}/antes\nesperar_carga\nesperar_titulo antes 180\n\
         navegar http://127.0.0.1:{port}/marco?cadena?0\nesperar_titulo fin_50 60 avance\n{}",
        key("alt+left", "antes")
    ));
    b.remove();
}

/// `location.replace` no anade; `about:blank` si, y se vuelve a el y de el.
#[test]
fn a_frame_replaces_without_an_entry_and_goes_back_from_and_to_a_blank_document() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("vacio");
    let script = [
        inner("location.replace('/pag?b')", "en_b_3_navigate"),
        CLICK.into(),
        top(&format!("{BLANKED} frames[0].location = 'about:blank'"), "vacio"),
        top("history.back()", "en_b_4_back_forward"),
        top(&format!("{BLANKED} history.forward()"), "vacio"),
        key("alt+left", "en_b_4_back_forward"),
    ];
    b.open("marco?pag?a", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Un `srcdoc` y un `blob:` se vuelven a poner con lo que se guardo, aunque la pagina ya no los
/// tenga.
#[test]
fn written_documents_come_back_from_what_was_kept() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("escrito");
    let script = [
        CLICK.into(),
        top("frames[0].location = '/pag?b'", "en_b_4_navigate"),
        top(&format!("{BLANKED} document.querySelector('iframe').removeAttribute('srcdoc')"), "vacio"),
        top("history.go(-2)", "escrito_5"),
    ];
    b.open("escrito", "escrito_3", &script.concat());
    b.remove();
    let b = Browser::new("blob");
    let make = "var u = URL.createObjectURL(new Blob(['<script>parent.postMessage(\\'blob_\\' + history.length, \\'*\\')<\\/script>'], { type: 'text/html' }));\
        document.querySelector('iframe').src = u";
    let script = [
        CLICK.into(),
        top(make, "blob_4"),
        CLICK.into(),
        top("URL.revokeObjectURL(u); frames[0].location = '/pag?b'", "en_b_5_navigate"),
        top("history.back()", "blob_5"),
    ];
    b.open("marco?pag?a", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Volver a lo que llego de un envio no lo reenvia: el marco se queda sin nada que mostrar.
#[test]
fn going_back_to_a_form_answer_in_a_frame_never_sends_it_again() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("envio");
    let send = "var f = document.createElement('form'); f.method = 'post'; f.action = '/pag?p'; document.body.appendChild(f); f.submit()";
    let script = [
        CLICK.into(),
        inner(send, "en_p_4_navigate"),
        CLICK.into(),
        inner("location.href = '/pag?b'", "en_b_5_navigate"),
        top(&format!("{BLANKED} history.back()"), "vacio"),
        top("history.forward()", "en_b_5_back_forward"),
    ];
    b.open("marco?pag?a", "en_a_3_navigate", &script.concat());
    assert_eq!(POSTS.load(Ordering::SeqCst), 1);
    b.remove();
}

/// Un marco aislado sin `allow-top-navigation` no recorre lo que moveria la pagina o a un hermano;
/// lo suyo si.
#[test]
fn a_sandboxed_frame_only_traverses_what_is_its_own() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("aislado");
    let script = [
        top("history.pushState(null, '', '#arriba'); document.title = 'puso_' + history.length", "puso_4"),
        inner("history.back(); di('pidio')", "pidio_a_4_navigate"),
        top("document.title = 'arriba_' + location.hash.slice(1)", "arriba_arriba"),
        top("frames[1].location = '/pag?t'", "en_t_5_navigate"),
        inner("history.back(); di('pidio')", "pidio_a_5_navigate"),
        top("frames[1].postMessage(\"di('sigue')\", '*')", "sigue_t_5_navigate"),
        inner("location.href = '/pag?b'", "en_b_6_navigate"),
        inner("history.back()", "en_a_6_back_forward"),
    ];
    b.open("aislado", "en_s_3_navigate", &script.concat());
    b.remove();
}

/// Volver a lo que un marco de otro sitio pidio lo pide como la primera vez: sin ser del mismo
/// origen ni llevar la cookie `Strict`, aunque lo recorra quien lo contiene.
#[test]
fn a_frame_entry_is_requested_again_as_whoever_first_asked_for_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("iniciador");
    let port = b.port;
    let script = [
        CLICK.into(),
        inner(&format!("location.href = 'http://localhost:{port}/pag?l'"), "en_l_4_navigate"),
        CLICK.into(),
        inner(&format!("location.href = 'http://127.0.0.1:{port}/cab'"), "cab_localhost_cross-site_-_5_new"),
        CLICK.into(),
        top("frames[0].location = '/pag?b'", "en_b_6_navigate"),
        top("history.back()", "cab_localhost_cross-site_-_6_back"),
        // Al recargarlo lo pide el mismo, y eso es lo que se repite despues.
        inner("location.reload()", "cab_127.0.0.1_same-origin_s_6_new"),
        CLICK.into(),
        top("frames[0].location = '/pag?c'", "en_c_6_navigate"),
        top("history.back()", "cab_127.0.0.1_same-origin_s_6_back"),
    ];
    b.open("marco?pag?a", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Lo que pidio un documento de la red publica sigue sin alcanzar la red local al volver a ello,
/// tambien si su direccion lleva ahora dentro.
#[test]
fn a_frame_entry_asked_from_the_public_network_does_not_reach_the_local_one_later() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("red");
    let far = listen();
    sillar_net::test_public_port(far);
    let script = [
        CLICK.into(),
        inner(&format!("location.href = 'http://127.0.0.1:{far}/pag?p'"), "en_p_4_navigate"),
        CLICK.into(),
        inner(&format!("location.href = 'http://127.0.0.1:{far}/cab?red'"), "cab_127.0.0.1_same-origin_s_5_new"),
        CLICK.into(),
        top("frames[0].location = '/pag?b'", "en_b_6_navigate"),
        top(&format!("fetch('http://127.0.0.1:{far}/local', {{ mode: 'no-cors' }}).then(function () {{ document.title = 'dentro' }})"), "dentro"),
        top(&format!("{BLANKED} history.back()"), "vacio"),
    ];
    b.open("marco?pag?a", "en_a_3_navigate", &script.concat());
    assert_eq!(FAR.load(Ordering::SeqCst), 1);
    b.remove();
}

/// Deja la pagina de los marcos por otra.
fn leave(b: &Browser) -> String {
    format!("navegar http://127.0.0.1:{}/antes?x\nesperar_carga\nesperar_titulo antes 60\n", b.port)
}

/// Al volver a una pagina que se cargo otra vez, cada marco escrito en su HTML vuelve a lo que
/// tenia, como en Chrome, y lo que anadio se sigue recorriendo sin recargar la de arriba.
#[test]
fn a_frame_comes_back_to_what_it_showed_when_the_tab_returns_to_the_page() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    for (kind, query) in FRAMES {
        let b = Browser::new(&format!("vuelta-{kind}"));
        let script = [
            CLICK.into(),
            inner("location.href = '/pag?b'", "en_b_4_navigate"),
            leave(&b),
            key("alt+left", "en_b_5_back_forward"),
            top("window.marca = 1; document.title = 'marcada'", "marcada"),
            key("alt+left", "en_a_5_back_forward"),
            top("document.title = ['marca', window.marca].join('_')", "marca_1"),
            key("alt+right", "en_b_5_back_forward"),
            key("alt+left", "en_a_5_back_forward"),
            key("alt+left", "antes"),
            // Adelante llega por la entrada en la que el marco estaba como al principio.
            key("alt+right", "en_a_5_back_forward"),
            key("alt+right", "en_b_5_back_forward"),
        ];
        b.open(&format!("fijo{query}"), "en_a_3_navigate", &script.concat());
        b.remove();
    }
}

/// Lo que el marco vuelve a pedir lo pide quien lo pidio la primera vez.
#[test]
fn a_frame_that_comes_back_is_requested_again_as_whoever_first_asked() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("vuelta-iniciador");
    let port = b.port;
    let script = [
        CLICK.into(),
        inner(&format!("location.href = 'http://localhost:{port}/pag?l'"), "en_l_4_navigate"),
        CLICK.into(),
        inner(&format!("location.href = 'http://127.0.0.1:{port}/cab'"), "cab_localhost_cross-site_-_5_new"),
        leave(&b),
        key("alt+left", "cab_localhost_cross-site_-_6_back"),
    ];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Recargar carga en cada marco lo que declara, y un marco que inserta un script tambien al volver.
#[test]
fn a_reload_and_a_frame_made_by_a_script_load_what_they_declare() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("vuelta-declarado");
    let shows = "document.title = 'marco_' + frames[0].location.search.slice(1)";
    let script = [CLICK.into(), inner("location.href = '/pag?b'", "en_b_4_navigate"), key("f5", "en_a"), top(shows, "marco_a")];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    b.remove();
    let b = Browser::new("vuelta-guion");
    let script = [
        CLICK.into(),
        inner("location.href = '/pag?b'", "en_b_4_navigate"),
        leave(&b),
        key("alt+left", "en_a"),
        top(shows, "marco_a"),
        // Las entradas que solo cambiaban en el siguen, como en Chrome, sin nada que ensenar.
        "tecla alt+left\n".into(),
        key("alt+left", "antes"),
    ];
    b.open("guion", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Una pestana duplicada o reabierta lleva sus marcos como estaban y lo que anadieron, sin mover
/// los de la original.
#[test]
fn a_duplicated_and_a_reopened_tab_bring_their_frames() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("vuelta-copia");
    let shows = "document.title = 'marco_' + frames[0].location.search.slice(1)";
    let script = [
        CLICK.into(),
        inner("location.href = '/pag?b'", "en_b_4_navigate"),
        // El titulo entero: la copia nace con el del original (`..._navigate`), antes de cargar.
        "orden duplicar\nesperar_titulo en_b_4_back_forward 60\n".into(),
        key("alt+left", "en_a_4_back_forward"),
        // Cerrar espera a que la pagina cuente sus formularios: hasta que no se va la copia, el
        // guion sigue en ella.
        "tecla ctrl+w\nesperar_titulo en_b_4_navigate 60\n".into(),
        top(shows, "marco_b"),
        // Con otra pestana abierta, para que cerrar esta no cierre el navegador.
        "tecla ctrl+t\ntecla ctrl+1\ntecla ctrl+w\nesperar_titulo Nueva 60\n".into(),
        "tecla ctrl+shift+t\nesperar_titulo en_b_4_back_forward 60\n".into(),
        key("alt+left", "en_a_4_back_forward"),
        key("alt+left", "antes"),
    ];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Tambien los marcos de dentro de un marco.
#[test]
fn a_frame_inside_a_frame_comes_back_too() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("vuelta-anidado");
    let script = [
        CLICK.into(),
        "js frames[0].frames[0].postMessage(\"location.href = '/pag?b'\", '*')\nesperar_titulo en_b_4_navigate 60\n".into(),
        leave(&b),
        key("alt+left", "en_b_5_back_forward"),
        key("alt+left", "en_a_5_back_forward"),
    ];
    b.open("anidado", "en_a_3_navigate", &script.concat());
    b.remove();
}

/// Tras salir y volver a abrir, con «continuar donde lo dejaste», el marco esta como estaba, atras
/// solo le mueve a el y cada cosa la pide quien la pidio.
#[test]
fn a_restored_session_brings_back_what_the_frames_added() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("sesion");
    let port = b.port;
    let script = [
        "orden inicio_continuar\n".into(),
        CLICK.into(),
        inner(&format!("location.href = 'http://localhost:{port}/pag?l'"), "en_l_4_navigate"),
        CLICK.into(),
        inner(&format!("location.href = 'http://127.0.0.1:{port}/cab'"), "cab_localhost_cross-site_-_5_new"),
    ];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    let script = [
        // El titulo entero: la pestana restaurada ensena el guardado (`..._new`) antes de que el
        // marco cargue.
        "esperar_titulo cab_localhost_cross-site_-_5_back 180\n".into(),
        top("window.marca = 1; document.title = 'marcada'", "marcada"),
        key("alt+left", "en_l"),
        key("alt+left", "en_a"),
        top("document.title = ['marca', window.marca].join('_')", "marca_1"),
        key("alt+right", "en_l"),
    ];
    b.launch(&script.concat());
    b.remove();
}

/// Las direcciones que hay en el disco de lo que mostraron los marcos, y quien pidio cada una.
fn frames_on_disk(b: &Browser) -> Vec<(String, Option<String>)> {
    let (_, frames) = sillar::profile::Profile::open(&b.dir.join("perfil")).read_session_history();
    frames.into_iter().flat_map(|f| f.steps).flatten().map(|f| (f.url, f.asked.initiator)).collect()
}

/// Lo de una ventana de incognito no llega al disco, tampoco las direcciones de sus marcos; y al
/// borrar los datos de un sitio se van sus marcos, esten dentro de la pagina que esten.
#[test]
fn private_frames_and_those_of_a_deleted_site_are_not_on_disk() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("borrado");
    let port = b.port;
    let other = format!("http://localhost:{port}");
    let script = [
        "orden inicio_continuar\n".into(),
        CLICK.into(),
        inner(&format!("location.href = '{other}/pag?l'"), "en_l_4_navigate"),
        "orden nueva_incognito\nventana 1\n".into(),
        format!("navegar http://127.0.0.1:{port}/fijo\nesperar_titulo en_a 180\n"),
        CLICK.into(),
        inner("location.href = '/pag?privado'", "en_privado"),
    ];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    let saved = frames_on_disk(&b);
    assert!(saved.iter().any(|f| f.0 == format!("{other}/pag?l")), "{saved:?}");
    assert!(saved.iter().all(|f| !f.0.contains("privado")), "{saved:?}");
    let (back, _) = sillar::profile::Profile::open(&b.dir.join("perfil")).read_session_history();
    assert!(back.iter().flat_map(|t| &t.entries).all(|e| !e.url.contains("privado")));
    // Otra pestana, del otro sitio, borra sus datos.
    let script = ["esperar_titulo en_l 180\n".into(), format!("tecla ctrl+t\nnavegar {other}/antes\nesperar_titulo antes 180\norden borrar_sitio\n")];
    b.launch(&script.concat());
    let saved = frames_on_disk(&b);
    assert!(saved.iter().any(|f| f.0.ends_with("/pag?a")), "{saved:?}");
    assert!(saved.iter().all(|f| !f.0.contains("localhost")), "{saved:?}");
    b.remove();
}

/// De un sitio que se borra al salir no queda ni el marco que lo mostraba ni su nombre como quien
/// pidio otra cosa.
#[test]
fn frames_of_a_site_cleared_on_exit_are_not_on_disk() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("al-salir");
    let port = b.port;
    let other = format!("http://localhost:{port}");
    let script = [
        "orden inicio_continuar\n".into(),
        format!("navegar {other}/antes\nesperar_carga\norden borrar_al_salir_sitio\n"),
        format!("navegar http://127.0.0.1:{port}/fijo\nesperar_titulo en_a 180\n"),
        CLICK.into(),
        inner(&format!("location.href = '{other}/pag?l'"), "en_l"),
        CLICK.into(),
        inner(&format!("location.href = 'http://127.0.0.1:{port}/pag?v'"), "en_v"),
    ];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    let saved = frames_on_disk(&b);
    let back = saved.iter().find(|f| f.0.ends_with("/pag?v"));
    assert_eq!(back.map(|f| f.1.as_deref()), Some(Some("null")), "{saved:?}");
    assert!(saved.iter().all(|f| !f.0.contains("localhost")), "{saved:?}");
    b.remove();
}

/// Tras borrar la ultima hora de historial no queda en el disco nada de lo que el marco visito en
/// ella, tampoco lo que sigue a la vista.
#[test]
fn deleting_the_last_hour_leaves_no_frame_address_on_disk() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let b = Browser::new("ultima-hora");
    let script =
        ["orden inicio_continuar\n".into(), CLICK.into(), inner("location.href = '/pag?l'", "en_l_4_navigate"), "orden borrar_historial_hora\n".into()];
    b.open("fijo", "en_a_3_navigate", &script.concat());
    let saved = frames_on_disk(&b);
    assert!(saved.is_empty(), "{saved:?}");
    let (back, _) = sillar::profile::Profile::open(&b.dir.join("perfil")).read_session_history();
    assert_eq!(back.iter().map(|t| t.entries.len()).collect::<Vec<_>>(), [1], "{back:?}");
    b.remove();
}
