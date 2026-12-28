//! La autenticacion HTTP `Basic` de extremo a extremo: el dialogo del navegador en una
//! navegacion, lo que recibe el servidor en cada peticion y cuando no se pregunta.
//!
//! Servidores solo en 127.0.0.1 y 127.0.0.2, con usuarios y contrasenas inventados.
#![forbid(unsafe_code)]

mod llave;

use sillar::app::{ChildLaunch, Options};
use sillar::passwords::{Offer, PasswordStore};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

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

fn read_head(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => buf.push(b[0]),
            _ => return None,
        }
        if buf.len() > 65536 {
            return None;
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let body = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)));
    s.read_exact(&mut vec![0; body.unwrap_or(0).min(65536)]).ok()?;
    Some(head)
}

/// `u:clave` y `v:otra` en base 64.
const FIRST: &str = "Basic dTpjbGF2ZQ==";
/// `u:otra`, `u:` y `:` en base 64.
const CHANGED: &str = "Basic dTpvdHJh";
const NO_PASSWORD: &str = "Basic dTo=";
const NOTHING: &str = "Basic Og==";

struct Sites {
    port: u16,
    /// `MARCA RUTA CLAVE`: la marca es el host pedido y la clave, el `Authorization` o `-`.
    log: Arc<Mutex<Vec<String>>>,
    /// `RUTA Sec-Fetch-Site`, en el mismo orden.
    from: Arc<Mutex<Vec<String>>>,
}

impl Sites {
    /// Lo pedido a `path` (sin consulta), con su host y su clave.
    fn asked(&self, path: &str) -> Vec<String> {
        self.log.lock().unwrap().iter().filter(|l| l.split_whitespace().nth(1).is_some_and(|p| p.split('?').next() == Some(path))).cloned().collect()
    }
}

/// Lo que la pagina de un marco cuenta a la de arriba.
fn tells(what: &str) -> String {
    format!("<script>parent !== window && parent.postMessage('{what}', '*')</script>")
}

/// Como `tells`, con el documento ya cargado: navegar antes el marco lo sustituiria sin entrada.
fn tells_loaded(what: &str) -> String {
    format!("<script>onload = () => setTimeout(() => parent.postMessage('{what}', '*'))</script>")
}

/// Todo lo de `/p/` pide `Basic` (realm "casa", y "otra" lo de `/p/b/`; la clave `valid`). El
/// titulo dice si se entro, y la consulta. `/p/dir/niega` no entra con ninguna, y `/p/sinreto/`
/// rechaza una clave mala sin volver a pedirla.
fn answer_to(path: &str, auth: &str, valid: &str, cookie: bool, port: u16) -> (String, String) {
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    if route.starts_with("/p/sinreto/") && auth != "-" && auth != valid {
        return ("401 Unauthorized".into(), "no".into());
    }
    if route.starts_with("/p/") && (auth != valid || route == "/p/dir/niega") {
        let realm = if route.starts_with("/p/b/") { "otra" } else { "casa" };
        let says = if query == "vuelta" { tells_loaded } else { tells };
        let body = format!("<!doctype html><title>sin-clave-{query}</title>no{}", says(&format!("sin-clave-{query}")));
        let session = if route == "/p/galleta" { "\r\nSet-Cookie: paso=1" } else { "" };
        return (format!("401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"{realm}\"{session}"), body);
    }
    let body = match route {
        "/salta" => return (format!("302 Found\r\nLocation: http://127.0.0.1:{port}/p/dir/pagina?saltada"), String::new()),
        "/p/dir/pagina" => format!(
            "<!doctype html><title>dentro-{query}</title><link rel=stylesheet href=estilo.css><img src=foto.png>dentro{}",
            tells(&format!("dentro-{query}"))
        ),
        "/ajena" => format!(
            "<!doctype html><title>cargando</title><script>\
             const u = 'http://127.0.0.1:{port}/p/dir/';\
             const img = new Promise(r => {{ const i = new Image(); i.onload = i.onerror = r; i.src = u + 'ajena.png'; }});\
             const dato = fetch(u + 'ajena', {{ credentials: 'include', mode: 'no-cors' }});\
             Promise.allSettled([img, dato]).then(() => document.title = 'listo-ajena');</script>"
        ),
        "/p/galleta" => format!("<!doctype html><title>galleta-{}</title>", if cookie { "si" } else { "no" }),
        // Lo que una pagina de otro sitio mete de uno protegido: imagen, marco y `fetch`.
        "/embebe" => format!(
            "<!doctype html><title>cargando</title><script>\
             const u = 'http://127.0.0.1:{port}/p/dir/';\
             const img = new Promise(r => {{ const i = new Image(); i.onload = i.onerror = r; i.src = u + 'embebida.png'; }});\
             const marco = new Promise(r => {{ const f = document.createElement('iframe'); f.onload = r; f.src = u + 'embebido'; document.documentElement.append(f); }});\
             const dato = fetch(u + 'embebido-dato', {{ credentials: 'include', mode: 'no-cors' }});\
             Promise.allSettled([img, marco, dato]).then(() => document.title = 'listo-embebe');</script>"
        ),
        // Se queda con la pantalla y con el raton al pulsarla.
        "/trampa" => "<!doctype html><title>cargando</title><style>#c{position:fixed;left:0;top:0;width:100%;height:100%}</style>\
            <canvas id=c></canvas><script>\
            document.onfullscreenchange = () => { if (document.fullscreenElement) document.title = 'entera'; };\
            document.onpointerlockchange = () => { if (document.pointerLockElement) document.title = 'atrapada'; };\
            c.onclick = () => document.fullscreenElement ? c.requestPointerLock() : c.requestFullscreen();\
            document.title = 'lista';</script>"
            .to_string(),
        "/muchas" => "<!doctype html><title>cargando</title><script>\
            let n = 0, ok = 0;\
            const done = r => { n++; if (r === 200) ok++; if (n === 22) document.title = 'todas-' + ok; };\
            for (let i = 0; i < 20; i++) fetch('/p/dir/dato?' + i).then(r => done(r.status));\
            const img = new Image(); img.onload = img.onerror = () => done(200); img.src = '/p/dir/foto.png';\
            const css = document.createElement('link'); css.rel = 'stylesheet'; css.href = '/p/dir/estilo.css';\
            css.onload = css.onerror = () => done(200); document.head.append(css);\
            fetch('/libre').then(() => document.title = 'libre-' + n);\
            </script>"
            .to_string(),
        // Un marco del mismo origen, otro de otro sitio y uno aislado.
        "/marcos" => format!(
            "<!doctype html><title>cargando</title><script>\
             const seen = [];\
             onmessage = e => {{ seen.push(e.data); document.title = 'marcos-' + seen.sort().join('.'); }};\
             const add = (src, box) => {{ const f = document.createElement('iframe'); if (box !== undefined) f.sandbox = box; f.src = src; document.documentElement.append(f); }};\
             add('http://127.0.0.2:{port}/p/dir/pagina?ajeno');\
             add('/p/dir/pagina?aislado', 'allow-scripts');\
             add('/p/dir/pagina?propio');</script>"
        ),
        // Un marco que otro sitio manda a una pagina protegida, y una hoja donde llevarlo despues.
        "/historia" => format!(
            "<!doctype html><title>cargando</title><script>\
             let n = 0; onmessage = e => document.title = 'historia-' + ++n + '-' + e.data;\
             const f = document.createElement('iframe'); f.src = 'http://127.0.0.2:{port}/manda';\
             document.documentElement.append(f);</script>"
        ),
        "/manda" => format!("<!doctype html><script>location.href = 'http://127.0.0.1:{port}/p/dir/pagina?vuelta'</script>"),
        "/hoja" => format!("<!doctype html><title>hoja</title>{}", tells_loaded("hoja")),
        // Un formulario de entrada con el campo de usuario arriba, donde se puede pulsar.
        "/form" => "<!doctype html><title>cargando</title><body style='margin:0'><form>\
            <input name=u autocomplete=username style='position:fixed;left:0;top:0;width:100%;height:40%'>\
            <input name=p type=password autocomplete=current-password style='position:fixed;left:0;top:50%;width:100%;height:40%'>\
            </form><script>document.title = 'listo-form'</script>"
            .to_string(),
        "/xhr" => "<!doctype html><title>cargando</title><script>\
            const go = (p, u, w) => new Promise(r => { const x = new XMLHttpRequest(); x.open('GET', p, true, u, w);\
              x.onload = () => r(x.status + (x.responseURL.includes('@') ? 'x' : '')); x.send(); });\
            go('/p/dir/uno?mala', 'u', 'mala').then(a => go('/p/dir/uno?buena', 'u', 'clave').then(b =>\
              go('/p/dir/uno?sin').then(c => document.title = 'xhr-' + a + '-' + b + '-' + c)));\
            </script>"
            .to_string(),
        // Pide con `XMLHttpRequest` sincrono la ruta de su consulta.
        "/sinc" => "<!doctype html><title>cargando</title><script>\
            const x = new XMLHttpRequest(); x.open('GET', location.search.slice(1), false); x.send();\
            document.title = 'sinc-' + x.status;</script>"
            .to_string(),
        // Un solo marco protegido, del mismo origen.
        "/marco" => "<!doctype html><title>cargando</title><script>\
            onmessage = e => document.title = 'marco-' + e.data;\
            const f = document.createElement('iframe'); f.src = '/p/dir/pagina?propio';\
            document.documentElement.append(f);</script>"
            .to_string(),
        "/sinreto" => "<!doctype html><title>cargando</title><script>\
            fetch('/p/sinreto/x').then(r => document.title = 's-' + r.status);</script>"
            .to_string(),
        "/ambitos" => "<!doctype html><title>cargando</title><script>\
            window.a = new AbortController(); fetch('/p/a', { signal: a.signal }).catch(() => {});</script>"
            .to_string(),
        // Contestado el dialogo, se acaba en otro origen.
        "/p/fuera" => return (format!("302 Found\r\nLocation: http://127.0.0.2:{port}/?fin"), String::new()),
        "/p/dir/archivo" => return ("200 OK\r\nContent-Disposition: attachment; filename=\"nota.txt\"".into(), "nota".into()),
        "/p/dir/nada" => return ("204 No Content".into(), String::new()),
        "/borra" => return ("200 OK\r\nClear-Site-Data: \"cookies\"".into(), "<!doctype html><title>borrado</title>".into()),
        r if r.starts_with("/p/") => format!("<!doctype html><title>dentro-{query}</title>dentro{}", tells(&format!("dentro-{query}"))),
        _ => format!("<!doctype html><title>listo-{query}</title>"),
    };
    ("200 OK".into(), body)
}

/// El mismo contenido en 127.0.0.1 y 127.0.0.2 (dos sitios), en el mismo puerto.
fn sites() -> Sites {
    let first = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = first.local_addr().unwrap().port();
    let second = TcpListener::bind(("127.0.0.2", port)).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let from = Arc::new(Mutex::new(Vec::new()));
    // Tras pedir `/cambia`, la clave buena es `CHANGED` en vez de `FIRST`.
    let changed = Arc::new(AtomicBool::new(false));
    // Lo de `/p/dir/lento`, ya con su clave, no se contesta hasta que se pide `/suelta`.
    let free = Arc::new((Mutex::new(false), Condvar::new()));
    for (mark, l) in [("A", first), ("B", second)] {
        let (log, from, changed, free) = (log.clone(), from.clone(), changed.clone(), free.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let (log, from, changed, free) = (log.clone(), from.clone(), changed.clone(), free.clone());
                std::thread::spawn(move || {
                    while let Some(head) = read_head(&mut s) {
                        let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                        let auth = head
                            .lines()
                            .find_map(|l| l.split_once(':').filter(|h| h.0.eq_ignore_ascii_case("authorization")).map(|h| h.1.trim().to_string()))
                            .unwrap_or_else(|| "-".into());
                        log.lock().unwrap().push(format!("{mark} {path} {auth}"));
                        let site = head.lines().find_map(|l| l.split_once(':').filter(|h| h.0.eq_ignore_ascii_case("sec-fetch-site")).map(|h| h.1.trim()));
                        from.lock().unwrap().push(format!("{path} {}", site.unwrap_or("-")));
                        let cookie = head.lines().any(|l| l.to_ascii_lowercase().starts_with("cookie:") && l.contains("paso=1"));
                        if path.starts_with("/cambia") {
                            changed.store(true, Ordering::SeqCst);
                        }
                        let valid = if changed.load(Ordering::SeqCst) { CHANGED } else { FIRST };
                        if path == "/suelta" {
                            *free.0.lock().unwrap() = true;
                            free.1.notify_all();
                        }
                        if path.starts_with("/p/dir/lento") && auth == valid {
                            drop(free.1.wait_while(free.0.lock().unwrap(), |f| !*f).unwrap());
                        }
                        let (status, page) = answer_to(&path, &auth, valid, cookie, port);
                        let out = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n",
                            page.len()
                        );
                        if s.write_all(out.as_bytes()).and_then(|_| s.write_all(page.as_bytes())).is_err() {
                            return;
                        }
                    }
                });
            }
        });
    }
    Sites { port, log, from }
}

/// Ejecuta el navegador con `script`; devuelve, por cada linea de la pestana activa anotada con
/// `informe`, lo que dice de su dialogo (vacio sin el).
fn run(tag: &str, script: &str) -> (Vec<String>, String) {
    run_with(tag, |_| {}, script)
}

/// Como `run`, con `setup` preparando antes la carpeta del guion (y la del perfil, `perfil`).
fn run_with(tag: &str, setup: impl FnOnce(&Path), script: &str) -> (Vec<String>, String) {
    let dir = std::env::temp_dir().join(format!("sillar-auth-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // `setup` guarda contrasenas antes de abrir el perfil.
    llave::give(&dir.join("perfil"));
    setup(&dir);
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
    let report = std::fs::read_to_string(dir.join("informe.txt")).unwrap_or_default();
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    for missing in ["no aparecio", "no hay pregunta", "no llego"] {
        assert!(!log.contains(missing), "{log}\n{report}");
    }
    let said = report
        .lines()
        .filter(|l| l.starts_with("pestana 0:"))
        .filter_map(|l| l.split_once("frase=\"")?.1.split_once("\" enlace=").map(|x| x.0.to_string()))
        .collect();
    (said, format!("{report}{log}"))
}

fn go(port: u16, path: &str) -> String {
    format!("navegar http://127.0.0.1:{port}{path}\n")
}

fn title(t: &str) -> String {
    format!("esperar_titulo {t} 120\n")
}

/// Espera al dialogo, deja pasar su plazo y manda `order`.
fn on_dialog(order: &str) -> String {
    format!("esperar_dialogo 120\nreloj 500\n{order}\n")
}

fn sign_in(user: &str, password: &str) -> String {
    on_dialog(&format!("teclear {user}\ntecla tab\nteclear {password}\ntecla enter"))
}

/// El dialogo dice a quien se le da la contrasena; con ella la pagina entra, sus recursos la llevan
/// sin preguntar y otra ruta del mismo ambito contesta sola. Otro sitio no la hace mandar.
#[test]
fn a_protected_page_asks_once_and_keeps_the_login_to_itself() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/salta"),
        "esperar_dialogo 120\ninforme informe.txt\n".into(),
        sign_in("u", "clave"),
        title("dentro-saltada"),
        "esperar_carga\n".into(),
        go(s.port, "/p/otra?dos"),
        title("dentro-dos"),
        go(s.port, "/p/dir/pagina?tres"),
        title("dentro-tres"),
        "tecla ctrl+r\nesperar_carga\n".into(),
        format!("navegar http://127.0.0.2:{}/ajena\n", s.port),
        title("listo-ajena"),
        "salir\n".into(),
    ]
    .concat();
    let (said, log) = run("entra", &script);
    let origin = format!("http://127.0.0.1:{}", s.port);
    assert!(said.iter().any(|d| d.contains(&origin)), "{log}");
    // Tras saltar, se sigue desde la que pregunto: la redireccion no se repite.
    assert_eq!(s.asked("/salta"), ["A /salta -"], "{log}");
    assert_eq!(s.asked("/p/dir/estilo.css")[0], format!("A /p/dir/estilo.css {FIRST}"), "{log}");
    // Fuera del directorio donde valio: primero sin ella, y el 401 se contesta solo.
    assert_eq!(s.asked("/p/otra"), ["A /p/otra?dos -".to_string(), format!("A /p/otra?dos {FIRST}")], "{log}");
    for path in ["/p/dir/ajena.png", "/p/dir/ajena"] {
        let got = s.asked(path);
        assert!(!got.is_empty() && got.iter().all(|l| l.ends_with(" -")), "{got:?}\n{log}");
    }
}

/// Con el hilo de la pagina parado no se pregunta: el `XMLHttpRequest` sincrono recibe el 401, y
/// con lo ya contestado entra como cualquier otra peticion.
#[test]
fn a_synchronous_request_does_not_ask_and_uses_what_was_answered() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/sinc?/p/dir/antes"),
        title("sinc-401"),
        "informe informe.txt\n".into(),
        go(s.port, "/p/dir/pagina?entra"),
        sign_in("u", "clave"),
        title("dentro-entra"),
        "esperar_carga\n".into(),
        // Fuera del directorio donde valio: primero sin ella, y el 401 se contesta solo.
        go(s.port, "/sinc?/p/despues"),
        title("sinc-200"),
        "informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("sincrono", &script);
    assert_eq!(said, ["", ""], "{log}");
    assert_eq!(s.asked("/p/dir/antes"), ["A /p/dir/antes -"], "{log}");
    assert_eq!(s.asked("/p/despues"), ["A /p/despues -".to_string(), format!("A /p/despues {FIRST}")], "{log}");
}

/// Cancelar ensena el 401 del servidor. Lo que navegue la pagina despues no vuelve a preguntar; lo
/// que pide el usuario, si. El dialogo es de su pestana y espera mientras se mira otra.
#[test]
fn cancel_shows_the_refusal_and_a_script_cannot_ask_again() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/p/dir/pagina?uno"),
        "esperar_dialogo 120\ntecla ctrl+t\n".into(),
        go(s.port, "/?otra"),
        title("listo-otra"),
        "tecla ctrl+w\ninforme informe.txt\n".into(),
        on_dialog("tecla escape"),
        title("sin-clave-uno"),
        "js location.href = '?dos'\n".into(),
        title("sin-clave-dos"),
        "informe informe.txt\njs location.reload(); document.title = 'recargando'\n".into(),
        title("sin-clave-dos"),
        "informe informe.txt\n".into(),
        go(s.port, "/p/dir/pagina?tres"),
        sign_in("u", "clave"),
        title("dentro-tres"),
        "salir\n".into(),
    ]
    .concat();
    let (said, log) = run("cancela", &script);
    let asked: Vec<bool> = said.iter().map(|d| !d.is_empty()).collect();
    assert_eq!(asked, [true, false, false], "{log}");
}

/// Tras tres contrasenas que el servidor no acepta se ensena el 401, tambien a lo que navegue la
/// pagina, hasta que el usuario vuelve a pedirla.
#[test]
fn three_refused_passwords_end_the_questions() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/p/dir/pagina?uno"),
        sign_in("u", "mala1"),
        sign_in("u", "mala2"),
        sign_in("u", "mala3"),
        title("sin-clave-uno"),
        "informe informe.txt\njs location.href = '?dos'\n".into(),
        title("sin-clave-dos"),
        "informe informe.txt\n".into(),
        // Pasar por una pagina publica del origen tampoco pone la cuenta a cero.
        "js location.href = '/'\n".into(),
        title("listo"),
        "js location.href = '/p/dir/pagina?cuatro'\n".into(),
        title("sin-clave-cuatro"),
        "informe informe.txt\n".into(),
        go(s.port, "/p/dir/pagina?tres"),
        sign_in("u", "clave"),
        title("dentro-tres"),
        "salir\n".into(),
    ]
    .concat();
    let (said, log) = run("fallos", &script);
    assert_eq!(said, ["", "", ""], "{log}");
    // Cada respuesta se manda una vez.
    let sent = s.asked("/p/dir/pagina").iter().filter(|l| l.contains("uno") && !l.ends_with(" -")).count();
    assert_eq!(sent, 3, "{log}");
}

/// Incognito no usa lo del perfil ni al reves, y al cerrar su ultima ventana se olvida.
#[test]
fn incognito_asks_for_itself_and_forgets() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let private = |query: &str, inside: bool| {
        let then = if inside { title(&format!("dentro-{query}")) } else { sign_in("u", "clave") + &title(&format!("dentro-{query}")) };
        go(s.port, &format!("/p/dir/pagina?{query}")) + &then
    };
    let script = [
        go(s.port, "/"),
        title("listo"),
        private("perfil", false),
        "tecla ctrl+shift+n\nventana 1\n".into(),
        private("privada", false),
        private("otra_vez", true),
        "cerrar_ventana\nventana 0\ntecla ctrl+shift+n\nventana 1\n".into(),
        private("nueva", false),
        "cerrar_ventana\nventana 0\n".into(),
        private("sigue", true),
        "salir\n".into(),
    ]
    .concat();
    run("incognito", &script);
    assert_eq!(s.asked("/p/dir/pagina").iter().filter(|l| l.ends_with(" -")).count(), 3);
}

/// Mientras pregunta no queda nada de la pagina anterior que pueda hacerse pasar por quien
/// pregunta: ni la pantalla completa, ni el raton, ni su contenido, ni su direccion o su titulo.
#[test]
fn the_page_that_leads_to_the_question_cannot_pass_for_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let port = s.port;
    let look = "pantalla informe.txt\nbarra informe.txt\ntitulo informe.txt\n";
    let script = [
        format!("navegar http://127.0.0.2:{port}/trampa\nesperar_carga\n"),
        title("lista"),
        "clic 450 300\n".into(),
        title("entera"),
        "clic 450 300\n".into(),
        title("atrapada"),
        look.into(),
        format!("js location.href = 'http://127.0.0.1:{port}/p/dir/pagina?trampa'\nesperar_dialogo 120\n"),
        look.into(),
        "reloj 500\ntecla escape\n".into(),
        title("sin-clave-trampa"),
        look.into(),
        // Las cookies del 401 van con lo contestado.
        go(port, "/p/galleta"),
        sign_in("u", "clave"),
        title("galleta-si"),
        "salir\n".into(),
    ]
    .concat();
    let (_, log) = run("trampa", &script);
    // Cada vistazo: pantalla, barra y titulo.
    let seen: Vec<&str> = log.lines().take_while(|l| !l.starts_with("[")).filter(|l| !l.is_empty()).collect();
    assert!(seen.len() >= 9, "{log}");
    assert!(seen[0].starts_with("pagina ") && seen[0].contains("sin_barras raton "), "{log}");
    assert_eq!(seen[1], format!("http://127.0.0.2:{port}/trampa contenido=si"), "{log}");
    assert_eq!(seen[3], "normal con_barras", "{log}");
    assert_eq!(seen[4], format!("http://127.0.0.1:{port}/p/dir/pagina?trampa contenido=no"), "{log}");
    assert!(seen[5].contains("127.0.0.1:") && seen[5].ends_with("/p/dir/pagina?trampa"), "{log}");
    assert_eq!(seen[7], format!("http://127.0.0.1:{port}/p/dir/pagina?trampa contenido=si"), "{log}");
    assert_eq!(seen[8], "sin-clave-trampa", "{log}");
}

/// Los subrecursos del propio origen preguntan una sola vez para todos, y mientras tanto no
/// ocupan las conexiones del origen ni las de las demas webs.
#[test]
fn many_requests_wait_for_one_answer_without_holding_connections() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let port = s.port;
    let script = [
        go(port, "/muchas"),
        // Lo que no pide clave llega con las veintidos aun esperando.
        title("libre-0"),
        "esperar_dialogo 120\ninforme informe.txt\ntecla ctrl+t\n".into(),
        format!("navegar http://127.0.0.2:{port}/\n"),
        title("listo"),
        "tecla ctrl+w\n".into(),
        sign_in("u", "clave"),
        title("todas-22"),
        "informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("muchas", &script);
    assert!(said.len() == 2 && said[0].ends_with(&format!("http://127.0.0.1:{port}")) && said[1].is_empty(), "{said:?}\n{log}");
}

/// Cancelar entrega el 401 a todos y no se vuelve a preguntar por los que vengan despues.
#[test]
fn cancel_hands_the_refusal_to_every_waiting_request() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/muchas"),
        // Antes de cancelar: si `/libre` contestara despues, su titulo taparia el de las veintidos.
        title("libre-0"),
        on_dialog("tecla escape"),
        title("todas-2"),
        "js fetch('/p/dir/dato?mas').then(r => document.title = 'despues-' + r.status)\n".into(),
        title("despues-401"),
        "informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("cancela-muchas", &script);
    assert_eq!(said, [""], "{log}");
}

/// Un marco del mismo origen que el de arriba pregunta; uno de otro sitio o aislado ensena el 401.
#[test]
fn only_a_frame_of_the_top_origin_asks() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/marcos"),
        title("marcos-sin-clave-aislado.sin-clave-ajeno"),
        sign_in("u", "clave"),
        title("marcos-dentro-propio.sin-clave-aislado.sin-clave-ajeno"),
        "salir\n".into(),
    ]
    .concat();
    let (_, log) = run("marcos", &script);
    // Los otros dos se piden una vez y nada les manda la clave.
    for (mark, query) in [("B", "?ajeno"), ("A", "?aislado")] {
        let asked: Vec<String> = s.asked("/p/dir/pagina").into_iter().filter(|l| l.contains(query)).collect();
        assert!(asked.len() == 1 && asked[0].starts_with(mark) && asked[0].ends_with(" -"), "{asked:?}\n{log}");
    }
}

/// Al volver atras en un marco cuenta quien lo pidio la primera vez, no quien recorre el historial:
/// lo que mando pedir otro sitio sigue sin preguntar.
#[test]
fn a_frame_that_goes_back_asks_as_who_requested_it_first() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/historia"),
        title("historia-1-sin-clave-vuelta"),
        "js document.querySelector('iframe').src = '/hoja'\n".into(),
        title("historia-2-hoja"),
        "js history.back()\n".into(),
        title("historia-3-sin-clave-vuelta"),
        "informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("historia", &script);
    assert_eq!(said, [""], "{log}");
    assert_eq!(s.asked("/p/dir/pagina"), ["A /p/dir/pagina?vuelta -"; 2], "{log}");
}

/// Volver a una pagina con contrasena a la que llevo otro sitio, olvidada la clave: se pide otra
/// vez como de ese otro sitio, se pregunta, y la clave no sale antes de contestar.
#[test]
fn going_back_to_a_page_another_site_led_to_asks_again_and_keeps_the_password() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        format!("navegar http://127.0.0.2:{}/?otro\n", s.port),
        title("listo-otro"),
        format!("js location.href = 'http://127.0.0.1:{}/p/dir/pagina?llegada'\n", s.port),
        sign_in("u", "clave"),
        title("dentro-llegada"),
        go(s.port, "/?fin"),
        title("listo-fin"),
        "orden borrar_sitio\norden volver\nesperar_dialogo 120\ninforme informe.txt\n".into(),
        sign_in("u", "clave"),
        title("dentro-llegada"),
        "salir\n".into(),
    ]
    .concat();
    let (said, log) = run("vuelta", &script);
    assert_eq!(said.len(), 1, "{log}");
    assert!(said[0].contains("127.0.0.1"), "{said:?}\n{log}");
    let (without, with) = ("A /p/dir/pagina?llegada -".to_string(), format!("A /p/dir/pagina?llegada {FIRST}"));
    assert_eq!(s.asked("/p/dir/pagina"), [without.clone(), with.clone(), without, with], "{log}");
    let from: Vec<String> = s.from.lock().unwrap().iter().filter(|l| l.starts_with("/p/dir/pagina?")).cloned().collect();
    assert_eq!(from, ["/p/dir/pagina?llegada cross-site"; 4], "{log}");
}

/// El usuario y la contrasena de `XMLHttpRequest.open` se usan sin preguntar, y no salen en la
/// direccion.
#[test]
fn xhr_uses_the_login_it_was_given_without_asking() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [go(s.port, "/xhr"), title("xhr-401-200-200"), "informe informe.txt\nsalir\n".into()].concat();
    let (said, log) = run("xhr", &script);
    assert_eq!(said, [""], "{log}");
}

/// `usuario:clave@` en una direccion escrita entra sin preguntar y no queda en la barra; si otra
/// web la pone, no cuenta. Borrar los datos del sitio, o que lo pida el servidor, olvida la clave.
#[test]
fn a_login_in_the_address_and_forgetting_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let port = s.port;
    let with = |login: &str, query: &str| format!("http://{login}@127.0.0.1:{port}/p/dir/pagina?{query}");
    let script = [
        format!("navegar {}\n", with("u:clave", "escrita")),
        title("dentro-escrita"),
        "barra informe.txt\n".into(),
        go(port, "/borra"),
        title("borrado"),
        format!("navegar http://127.0.0.2:{port}/\n"),
        title("listo"),
        format!("js location.href = '{}'\n", with("u:clave", "ajena")),
        "esperar_dialogo 120\ninforme informe.txt\n".into(),
        "reloj 500\ntecla escape\n".into(),
        title("sin-clave-ajena"),
        format!("navegar {}\n", with("u:mala", "mala")),
        title("sin-clave-mala"),
        "informe informe.txt\n".into(),
        go(port, "/p/dir/pagina?otra"),
        sign_in("u", "clave"),
        title("dentro-otra"),
        "orden borrar_sitio\n".into(),
        go(port, "/p/dir/pagina?borrada"),
        "esperar_dialogo 120\ninforme informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("direccion", &script);
    let asks = format!("http://127.0.0.1:{port}");
    assert!(said.len() == 3 && said[0].ends_with(&asks) && said[1].is_empty() && said[2].ends_with(&asks), "{said:?}\n{log}");
    assert!(log.lines().any(|l| l == format!("http://127.0.0.1:{port}/p/dir/pagina?escrita contenido=si")), "{log}");
}

/// Entra con `u:clave` en la navegacion y la guarda desde la burbuja; despues olvida lo que la red
/// recuerda, para que vuelva a preguntar.
fn keep_login(port: u16) -> String {
    [
        go(port, "/"),
        title("listo"),
        go(port, "/p/dir/pagina?uno"),
        sign_in("u", "clave"),
        title("dentro-uno"),
        "esperar_carga\ncontrasenas informe informe.txt\ncontrasenas burbuja guardar\ncontrasenas informe informe.txt\n".into(),
        go(port, "/borra"),
        title("borrado"),
    ]
    .concat()
}

/// Cuantas lineas del informe son `line`.
fn lines(log: &str, line: &str) -> usize {
    log.lines().filter(|l| *l == line).count()
}

fn kept(port: u16, password: usize) -> String {
    format!("credencial-http http://127.0.0.1:{port} casa u longitud={password}")
}

/// Se ofrece guardar cuando el servidor acepta, y lo guardado rellena el dialogo: nada se manda
/// hasta que el usuario lo acepta, y lo ya guardado no se vuelve a ofrecer.
#[test]
fn a_saved_login_fills_the_dialog_and_waits_for_the_user() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        keep_login(s.port),
        go(s.port, "/p/dir/pagina?dos"),
        "esperar_dialogo 120\nreloj 5000\ninforme informe.txt\ntecla enter\n".into(),
        title("dentro-dos"),
        "esperar_carga\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("guarda", &script);
    assert!(said.iter().all(|d| !d.is_empty()) && said.len() == 1, "{said:?}\n{log}");
    assert_eq!(lines(&log, "burbuja guardar"), 1, "{log}");
    assert_eq!(lines(&log, &kept(s.port, 5)), 2, "{log}");
    assert_eq!(s.asked("/p/dir/pagina").iter().filter(|l| l.contains("dos")).count(), 2, "{log}");
}

/// Con lo guardado en un dialogo al que llevo otro sitio, el foco empieza en «Cancelar» y un Intro
/// suelto no manda nada; recargando, o desde el propio sitio, Intro lo manda.
#[test]
fn a_filled_dialog_another_site_led_to_does_not_send_on_a_bare_enter() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let port = s.port;
    let script = [
        keep_login(port),
        format!("navegar http://127.0.0.2:{port}/?x\n"),
        title("listo-x"),
        format!("js location.href = 'http://127.0.0.1:{port}/p/dir/pagina?ajena'\n"),
        "esperar_dialogo 120\nreloj 5000\ninforme informe.txt\ntecla enter\n".into(),
        title("sin-clave-ajena"),
        "tecla ctrl+r\n".into(),
        on_dialog("tecla enter"),
        title("dentro-ajena"),
        "esperar_carga\n".into(),
        go(port, "/borra"),
        title("borrado"),
        "js location.href = '/p/dir/pagina?propia'\n".into(),
        on_dialog("tecla enter"),
        title("dentro-propia"),
        "salir\n".into(),
    ]
    .concat();
    let (said, log) = run("llevada", &script);
    assert!(said.len() == 1 && !said[0].is_empty(), "{said:?}\n{log}");
    let tried = |query: &str| -> Vec<String> { s.asked("/p/dir/pagina").into_iter().filter(|l| l.contains(query)).collect() };
    assert_eq!(tried("ajena"), ["-", "-", FIRST].map(|k| format!("A /p/dir/pagina?ajena {k}")), "{log}");
    assert_eq!(tried("propia"), ["-", FIRST].map(|k| format!("A /p/dir/pagina?propia {k}")), "{log}");
}

/// Una guardada que ya no vale se manda una vez, a peticion del usuario: despues queda el usuario
/// y no la contrasena. La nueva se ofrece actualizar.
#[test]
fn a_saved_login_that_fails_is_not_offered_again() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        keep_login(s.port),
        go(s.port, "/cambia?x"),
        title("listo-x"),
        go(s.port, "/p/dir/pagina?mal"),
        on_dialog("tecla enter"),
        on_dialog("tecla enter"),
        on_dialog("contrasenas informe informe.txt\ntecla tab\nteclear otra\ntecla enter"),
        title("dentro-mal"),
        "esperar_carga\ncontrasenas informe informe.txt\ncontrasenas burbuja actualizar\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("falla", &script);
    let tried: Vec<String> = s.asked("/p/dir/pagina").into_iter().filter(|l| l.contains("mal")).collect();
    let sent = ["-", FIRST, NO_PASSWORD, CHANGED].map(|k| format!("A /p/dir/pagina?mal {k}"));
    assert_eq!(tried, sent, "{log}");
    // Con el servidor rechazando no hay burbuja; solo la de guardar, antes, y la de actualizar.
    assert_eq!((lines(&log, "burbuja guardar"), lines(&log, "burbuja actualizar")), (1, 1), "{log}");
    assert_eq!((lines(&log, &kept(s.port, 5)), lines(&log, &kept(s.port, 4))), (3, 1), "{log}");
}

/// En incognito ni se rellena con lo guardado ni se ofrece guardar.
#[test]
fn incognito_neither_fills_nor_saves_logins() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        keep_login(s.port),
        "tecla ctrl+shift+n\nventana 1\n".into(),
        go(s.port, "/p/dir/pagina?privada"),
        on_dialog("tecla enter"),
        sign_in("u", "clave"),
        title("dentro-privada"),
        "esperar_carga\ncontrasenas informe privado.txt\ncontrasenas informe informe.txt\n".into(),
        "cerrar_ventana\nventana 0\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("privado", &script);
    let tried: Vec<String> = s.asked("/p/dir/pagina").into_iter().filter(|l| l.contains("privada")).collect();
    let sent = ["-", NOTHING, FIRST].map(|k| format!("A /p/dir/pagina?privada {k}"));
    assert_eq!(tried, sent, "{log}");
    assert_eq!(lines(&log, "burbuja guardar"), 1, "{log}");
}

/// La oferta sin contestar no tapa la siguiente pregunta, y vuelve despues.
#[test]
fn an_unanswered_save_offer_does_not_cover_the_next_question() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/p/dir/pagina?uno"),
        sign_in("u", "clave"),
        title("dentro-uno"),
        "esperar_carga\n".into(),
        go(s.port, "/borra"),
        title("borrado"),
        go(s.port, "/p/dir/pagina?dos"),
        sign_in("u", "clave"),
        title("dentro-dos"),
        "esperar_carga\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("oferta", &script);
    assert_eq!(lines(&log, "burbuja guardar"), 1, "{log}");
}

/// Con la contrasena guardada, lo que una pagina de otro sitio mete de ese (imagen, marco,
/// `fetch`) no pregunta: no hay dialogo relleno que un Intro mande, y la clave no sale. Lo del
/// propio sitio si pregunta.
#[test]
fn what_another_site_embeds_never_asks_even_with_a_saved_login() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        keep_login(s.port),
        format!("navegar http://127.0.0.2:{}/embebe\n", s.port),
        title("listo-embebe"),
        "esperar_carga\nreloj 5000\ninforme informe.txt\n".into(),
        go(s.port, "/muchas"),
        "esperar_dialogo 120\ninforme informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("embebe", &script);
    assert_eq!(said.len(), 2, "{said:?}\n{log}");
    assert_eq!(said[0], "", "{log}");
    assert!(said[1].contains(&format!("http://127.0.0.1:{}", s.port)), "{said:?}\n{log}");
    for path in ["/p/dir/embebida.png", "/p/dir/embebido", "/p/dir/embebido-dato"] {
        let got = s.asked(path);
        assert!(!got.is_empty() && got.iter().all(|l| l.ends_with(" -")), "{path}: {got:?}\n{log}");
    }
}

/// Lo mismo cuando pregunta un subrecurso de la pagina.
#[test]
fn a_subresource_login_can_be_saved_and_fills_the_dialog() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/muchas"),
        sign_in("u", "clave"),
        title("todas-22"),
        "contrasenas informe informe.txt\ncontrasenas burbuja guardar\ncontrasenas informe informe.txt\n".into(),
        go(s.port, "/borra"),
        title("borrado"),
        go(s.port, "/muchas?otra"),
        on_dialog("tecla enter"),
        title("todas-22"),
        "contrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("recurso", &script);
    assert_eq!(lines(&log, "burbuja guardar"), 1, "{log}");
    assert_eq!(lines(&log, &kept(s.port, 5)), 2, "{log}");
}

/// Deja guardadas de antes las de formulario `(origen, usuario, contrasena)`.
fn saved_forms(dir: &Path, forms: &[(&str, &str, &str)]) {
    let mut store = PasswordStore::open(Some(&dir.join("perfil")));
    for (origin, user, password) in forms {
        store.accept(&Offer::Save { origin: (*origin).into(), username: (*user).into(), password: (*password).into() });
    }
    store.save();
}

fn csv(dir: &Path, name: &str, url: &str, user: &str, password: &str) {
    std::fs::write(dir.join(name), format!("name,url,username,password\nx,{url},{user},{password}\n")).unwrap();
}

/// Importar con una contrasena mostrada no destapa otra, y con «Editar» abierto los cambios van a
/// la que se estaba editando (antes, por puestos, a la que hubiera pasado a su fila).
#[test]
fn an_import_does_not_move_what_is_shown_or_being_edited() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        keep_login(s.port),
        "contrasenas abrir\ncontrasenas reautenticar si\ncontrasenas accion mostrar 0\ncontrasenas informe informe.txt\n".into(),
        "contrasenas importar uno.csv\ncontrasenas informe informe.txt\n".into(),
        // Por sitio: la importada y detras la HTTP.
        "contrasenas accion editar 1\ncontrasenas importar dos.csv\ncontrasenas informe informe.txt\n".into(),
        "teclear x\ncontrasenas accion guardar\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let setup = |dir: &Path| {
        csv(dir, "uno.csv", "https://example.org/", "victima", "muy-secreta");
        csv(dir, "dos.csv", "https://example.net/", "otra", "de-otra");
    };
    let (_, log) = run_with("importa", setup, &script);
    // Solo la que se pidio mostrar, tambien tras cambiarle el usuario.
    let shown = format!("visible http://127.0.0.1:{} u", s.port);
    let visible: Vec<&str> = log.lines().filter(|l| l.starts_with("visible ")).collect();
    assert_eq!(visible, [shown.clone(), shown.clone(), shown.clone(), format!("{shown}x")], "{log}");
    assert_eq!(lines(&log, &format!("editando http://127.0.0.1:{} u", s.port)), 1, "{log}");
    let renamed = format!("credencial-http http://127.0.0.1:{} casa ux longitud=5", s.port);
    assert_eq!(lines(&log, &renamed), 1, "{log}");
    assert_eq!(lines(&log, "credencial https://example.net otra longitud=7"), 2, "{log}");
    assert_eq!(lines(&log, "credencial https://example.org victima longitud=11"), 3, "{log}");
}

/// Desde otra ventana, sobre lo que se ha quedado viejo: el boton de una ya borrada no borra otra,
/// y la fila de sugerencias de una ya borrada no rellena otra (antes, la HTTP del mismo origen).
#[test]
fn a_stale_button_or_suggestion_does_not_act_on_another_entry() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let origin = format!("http://127.0.0.1:{}", s.port);
    let script = [
        keep_login(s.port),
        go(s.port, "/form"),
        title("listo-form"),
        "clic 450 180\njs document.title = 'foco'\n".into(),
        title("foco"),
        "contrasenas informe informe.txt\ntecla ctrl+n\nventana 1\ncontrasenas abrir\ncontrasenas apuntar borrar 0\n".into(),
        "tecla ctrl+n\nventana 2\ncontrasenas abrir\ncontrasenas accion borrar 0\n".into(),
        "ventana 0\nautorrelleno 0\njs const f = document.forms[0]; document.title = 'campos-' + f.u.value.length + '-' + f.p.value.length\n".into(),
        title("campos-0-0"),
        "ventana 1\ncontrasenas apuntada\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run_with("vieja", |dir| saved_forms(dir, &[(&origin, "ana", "formulario")]), &script);
    assert_eq!(lines(&log, "sugerencias Username 2"), 1, "{log}");
    // Estaba al guardar la HTTP (dos informes) y con la lista abierta; despues se borro, y el boton
    // viejo no se llevo la HTTP, que sigue en el ultimo informe.
    assert_eq!(lines(&log, &kept(s.port, 5)), 3, "{log}");
    assert_eq!(lines(&log, &format!("credencial {origin} ana longitud=10")), 3, "{log}");
}

/// Lo que se teclea en el formulario de una ventana no se guarda en lo que se edita en otra, y si
/// lo que se edita se borra, el formulario se cierra.
#[test]
fn each_window_saves_only_what_it_is_editing() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let script = [
        "contrasenas reautenticar si\ncontrasenas abrir\ncontrasenas accion editar 0\n".to_string(),
        "tecla ctrl+n\nventana 1\ncontrasenas abrir\ncontrasenas accion editar 1\n".into(),
        "ventana 0\nteclear x\ncontrasenas accion guardar\nventana 1\ncontrasenas informe informe.txt\n".into(),
        // Filas por sitio: la de `b` es la segunda.
        "ventana 0\ncontrasenas accion borrar 1\n".into(),
        "ventana 1\ncontrasenas accion guardar\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let saved = [("https://a.example", "ana", "uno"), ("https://b.example", "bea", "cuatro")];
    let (_, log) = run_with("ventanas", |dir| saved_forms(dir, &saved), &script);
    assert_eq!(lines(&log, "credencial https://a.example anax longitud=3"), 2, "{log}");
    assert_eq!(lines(&log, "credencial https://b.example bea longitud=6"), 1, "{log}");
    let editing: Vec<&str> = log.lines().filter(|l| l.starts_with("editando ")).collect();
    assert_eq!(editing, ["editando https://b.example bea"], "la ventana 1, mientras existe: {log}");
    assert!(log.contains("no hay boton guardar"), "{log}");
}

/// El foco del teclado sigue en su boton cuando aparecen filas delante: Intro no borra otra.
#[test]
fn the_keyboard_focus_stays_on_its_entry_when_rows_appear() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let script = [
        // Pintada la pagina, hacia atras desde ella: el ultimo boton, «Borrar» de la unica fila.
        "contrasenas abrir\ncontrasenas apuntar borrar 0\ntecla shift+tab\ncontrasenas importar uno.csv\n".to_string(),
        // Pintada otra vez, con la fila nueva delante.
        "contrasenas apuntar borrar 0\n".into(),
        "tecla enter\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let setup = |dir: &Path| {
        saved_forms(dir, &[("https://b.example", "bea", "cuatro")]);
        csv(dir, "uno.csv", "https://a.example/", "ana", "uno");
    };
    let (_, log) = run_with("foco", setup, &script);
    let left: Vec<&str> = log.lines().filter(|l| l.starts_with("credencial")).collect();
    assert_eq!(left, ["credencial https://a.example ana longitud=3"], "{log}");
}

/// Las direcciones, igual: el boton viejo de una ya quitada no quita la que paso a su fila.
#[test]
fn a_stale_button_does_not_remove_another_address() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let script = [
        "contrasenas direccion Ana|Calle 1|Madrid|28001\ncontrasenas direccion Eva|Calle 2|Vigo|36201\n".to_string(),
        "contrasenas direcciones\ncontrasenas apuntar quitar_direccion 0\n".into(),
        "tecla ctrl+n\nventana 1\ncontrasenas direcciones\ncontrasenas accion quitar_direccion 0\n".into(),
        "ventana 0\ncontrasenas apuntada\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("direcciones", &script);
    let left: Vec<&str> = log.lines().filter(|l| l.starts_with("direccion ")).collect();
    assert_eq!(left, ["direccion Eva"], "{log}");
}

/// En incognito, contestar lo mismo que ya recuerda la ventana normal no anota un uso de la
/// guardada.
#[test]
fn incognito_does_not_count_as_a_use() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        keep_login(s.port),
        go(s.port, "/p/dir/pagina?dos"),
        on_dialog("tecla enter"),
        title("dentro-dos"),
        "esperar_carga\ncontrasenas informe informe.txt\ntecla ctrl+shift+n\nventana 1\n".into(),
        go(s.port, "/p/dir/pagina?privada"),
        sign_in("u", "clave"),
        title("dentro-privada"),
        "esperar_carga\ncontrasenas informe informe.txt\ncerrar_ventana\nventana 0\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("privado-uso", &script);
    let uses: Vec<&str> = log.lines().filter(|l| l.starts_with("usos ")).collect();
    let once = format!("usos http://127.0.0.1:{} u 1", s.port);
    assert_eq!(uses, [once.as_str(), once.as_str()], "{log}");
}

/// Lo que el servidor rechazo no se ofrece guardar, aunque despues entre otra peticion que se
/// contesto con ello.
#[test]
fn a_refused_password_is_not_offered_when_another_request_gets_in() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        "js fetch('/p/dir/lento').then(r => document.title = 'lento-' + r.status)\n".into(),
        sign_in("u", "clave"),
        // Con la primera aun sin contestar, otra ruta rechaza la misma clave y vuelve a preguntar.
        "js fetch('/p/dir/niega')\nesperar_dialogo 120\njs fetch('/suelta')\n".into(),
        title("lento-200"),
        "js fetch('/libre').then(() => document.title = 'despues')\n".into(),
        title("despues"),
        on_dialog("tecla escape"),
        "contrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("rechazada", &script);
    assert_eq!(s.asked("/p/dir/lento").last(), Some(&format!("A /p/dir/lento {FIRST}")), "{log}");
    assert_eq!(s.asked("/p/dir/niega").last(), Some(&format!("A /p/dir/niega {FIRST}")), "{log}");
    assert!(!log.contains("burbuja") && !log.contains("credencial-http"), "{log}");
}

/// Un 401 que ya no vuelve a preguntar tambien es un rechazo en un subrecurso.
#[test]
fn a_subresource_refused_without_a_challenge_is_not_offered() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/sinreto"),
        sign_in("u", "mala"),
        title("s-401"),
        "js fetch('/libre').then(() => document.title = 'despues')\n".into(),
        title("despues"),
        "contrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("sin-reto", &script);
    assert_eq!(s.asked("/p/sinreto/x").len(), 2, "{log}");
    assert!(!log.contains("burbuja") && !log.contains("credencial-http"), "{log}");
}

#[test]
fn a_frame_login_can_be_saved() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/marco"),
        sign_in("u", "clave"),
        title("marco-dentro-propio"),
        "esperar_carga\ncontrasenas informe informe.txt\ncontrasenas burbuja guardar\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (_, log) = run("marco", &script);
    assert_eq!((lines(&log, "burbuja guardar"), lines(&log, &kept(s.port, 5))), (1, 1), "{log}");
}

/// Lo contestado a un origen no cuenta como aceptado si se acaba en otro: ahi sigue la cuenta de
/// sus rechazos.
#[test]
fn an_answer_accepted_elsewhere_does_not_clear_the_failures_of_where_it_ends() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let port = s.port;
    let script = [
        format!("navegar http://127.0.0.2:{port}/\n"),
        title("listo"),
        "js location.href = '/p/dir/pagina?mal'\n".into(),
        sign_in("u", "mala1"),
        sign_in("u", "mala2"),
        sign_in("u", "mala3"),
        title("sin-clave-mal"),
        format!("js location.href = 'http://127.0.0.1:{port}/p/fuera'\n"),
        sign_in("u", "clave"),
        title("listo-fin"),
        "js location.href = '/p/dir/pagina?otra'\n".into(),
        title("sin-clave-otra"),
        "informe informe.txt\ncontrasenas informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let (said, log) = run("otro-origen", &script);
    assert_eq!(said, [""], "{log}");
    assert!(!log.contains("burbuja"), "{log}");
}

/// Otro dialogo en el sitio del que habia empieza su plazo: un Intro que ya venia no lo contesta.
#[test]
fn a_dialog_that_replaces_another_waits_again() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        go(s.port, "/"),
        title("listo"),
        go(s.port, "/ambitos"),
        "esperar_dialogo 120\njs fetch('/p/b/x').then(r => document.title = 'b-' + r.status)\n".into(),
        "js fetch('/libre').then(() => document.title = 'pedida')\n".into(),
        title("pedida"),
        "reloj 500\njs a.abort(); document.title = 'cortada'\n".into(),
        title("cortada"),
        "js document.title = 'otra-vuelta'\n".into(),
        title("otra-vuelta"),
        "tecla enter\ninforme informe.txt\n".into(),
        on_dialog("tecla escape"),
        title("b-401"),
        "salir\n".into(),
    ]
    .concat();
    let (said, log) = run("relevo", &script);
    assert!(said.len() == 1 && !said[0].is_empty(), "{said:?}\n{log}");
    assert_eq!(s.asked("/p/b/x"), ["A /p/b/x -"], "{log}");
}

/// Aceptada tambien cuando lo que sigue no deja documento: una descarga o un 204.
#[test]
fn a_login_for_a_download_or_an_empty_answer_can_be_saved() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    for (tag, path, then) in [("descarga", "/p/dir/archivo", "esperar_descargas 1 120"), ("vacia", "/p/dir/nada", "esperar_carga")] {
        let s = sites();
        let script = [
            go(s.port, "/"),
            title("listo"),
            go(s.port, path),
            sign_in("u", "clave"),
            format!("{then}\ncontrasenas informe informe.txt\ncontrasenas burbuja guardar\ncontrasenas informe informe.txt\nsalir\n"),
        ]
        .concat();
        let (_, log) = run(tag, &script);
        assert_eq!((lines(&log, "burbuja guardar"), lines(&log, &kept(s.port, 5))), (1, 1), "{tag}: {log}");
    }
}

/// Lo guardado para un puerto o un esquema no rellena el dialogo de otro.
#[test]
fn a_saved_login_stays_with_its_port_and_scheme() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (s, other) = (sites(), sites());
    let (port, elsewhere) = (s.port, other.port);
    let secure = format!("https://127.0.0.1:{elsewhere}");
    let setup = |dir: &Path| {
        let mut store = PasswordStore::open(Some(&dir.join("perfil")));
        let (realm, username, password) = ("casa".into(), "u".into(), "clave".into());
        store.accept(&Offer::Http { origin: secure.clone(), realm, username, password, update: false });
        assert!(store.save());
    };
    let script = [
        keep_login(port),
        go(elsewhere, "/p/dir/pagina?otro"),
        on_dialog("tecla enter"),
        on_dialog("contrasenas informe informe.txt\ntecla escape"),
        title("sin-clave-otro"),
        "salir\n".into(),
    ]
    .concat();
    let (_, log) = run_with("puerto", setup, &script);
    // Las dos estan guardadas, y al otro puerto (y sin cifrar) no va ninguna.
    assert_eq!(lines(&log, &kept(port, 5)), 2, "{log}");
    assert_eq!(lines(&log, &format!("credencial-http {secure} casa u longitud=5")), 3, "{log}");
    assert_eq!(other.asked("/p/dir/pagina"), ["-", NOTHING].map(|k| format!("A /p/dir/pagina?otro {k}")), "{log}");
}
