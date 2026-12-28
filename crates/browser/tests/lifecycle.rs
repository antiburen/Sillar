//! Eventos de salida de extremo a extremo: el navegador entero, con el renderer real en su sandbox
//! y dos sitios (127.0.0.1 y 127.0.0.2). Cada documento anota en orden lo que recibe y lo envia
//! con `sendBeacon` desde `unload`: las pruebas esperan a que lleguen esas balizas (no a un
//! plazo) y comparan su contenido.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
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

/// Cabecera (y cuerpo, que se descarta) de una peticion.
fn read_request(s: &mut TcpStream) -> Option<String> {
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
    let len = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok()));
    if let Some(n) = len {
        let mut body = vec![0u8; n.min(1 << 20)];
        s.read_exact(&mut body).ok()?;
    }
    Some(head)
}

/// Lo que anota cada documento y envia al irse. `hostil`: un oyente de `pagehide` que no termina.
const RECORDER: &str = r#"<script>
const who = new URLSearchParams(location.search).get('who') || 'top';
const s = [];
const note = e => s.push(e.type + '-' + e.persisted + '-' + document.visibilityState);
addEventListener('pagehide', note);
addEventListener('beforeunload', note);
document.addEventListener('visibilitychange', note);
addEventListener('pageshow', e => { if (e.persisted) document.title = 'vuelta ' + s.join(','); });
</script>"#;

const UNLOAD: &str = r#"<script>
addEventListener('unload', e => { note(e); navigator.sendBeacon('/log?who=' + who + '&seq=' + s.join(','), 'x'); });
</script>"#;

/// Anota en `sessionStorage` lo que cada documento del origen sabe al irse y al mostrarse, y
/// pone en el titulo su nombre y las veces que se ha mostrado.
const SWAPS: &str = r#"<script>
const p = new URLSearchParams(location.search).get('p');
const log = s => sessionStorage.l = (sessionStorage.l || '') + p + ' ' + s + ';';
const q = e => e === null ? '-' : new URL(e.url).search.slice(3);
let n = 0;
addEventListener('pageswap', e => { const a = e.activation; log(`swap ${a ? `${a.navigationType} ${q(a.entry)} ${a.from === navigation.currentEntry}` : 'null'}`); });
addEventListener('pagereveal', () => { const a = navigation.activation; log(`reveal ${a.navigationType} ${q(a.from)} ${a.entry === navigation.currentEntry}`); document.title = p + ++n; });
</script>"#;

/// Dos servidores (uno por sitio) con un registro comun de las balizas, en orden de llegada.
struct Sites {
    a: u16,
    b: u16,
    log: Arc<Mutex<Vec<String>>>,
}

fn sites() -> Sites {
    let log = Arc::new(Mutex::new(Vec::new()));
    let la = TcpListener::bind("127.0.0.1:0").unwrap();
    let lb = TcpListener::bind("127.0.0.2:0").unwrap();
    let (a, b) = (la.local_addr().unwrap().port(), lb.local_addr().unwrap().port());
    for l in [la, lb] {
        let log = log.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let log = log.clone();
                std::thread::spawn(move || serve(&mut s, b, &log));
            }
        });
    }
    Sites { a, b, log }
}

/// Cada documento anota en `sessionStorage` cada cosa que le pasa, detras de lo que haya. Pone en
/// el titulo su nombre y las veces que se ha mostrado; al volver de la cache, ya en `pagereveal`.
const SESSION: &str = r#"<script>
const p = new URLSearchParams(location.search).get('p');
const add = s => sessionStorage.t = (sessionStorage.t || '') + p + ':' + s + ' ';
let n = 0, back = false;
add('load');
onpageswap = () => add('swap');
onpagehide = () => add('hide');
onpageshow = e => { back = e.persisted; add(back ? 'back' : 'show'); if (!back) document.title = p + ++n; };
onpagereveal = () => { if (back) { add('reveal'); document.title = p + ++n; } };
</script>"#;

/// Como [`SWAPS`] para un documento que puede no tener almacenamiento: lo cuenta al servidor.
const BOXED: &str = r#"<!doctype html><script>
const p = new URLSearchParams(location.search).get('p');
const tell = s => navigator.sendBeacon('/log?who=' + p + '&seq=' + s);
let n = 0;
onpagereveal = () => { const a = navigation.activation; tell('reveal_' + (a === null ? 'nada' : a.from === null ? '-' : 'de')); document.title = p + ++n; };
onpageswap = e => tell(e.activation ? 'swap_destino' : 'swap_null');
</script><p>x</p>"#;

/// Pide transiciones entre documentos y anota en `sessionStorage` si `pageswap` lleva una y si
/// corre lo que entonces pide para el siguiente fotograma.
const MOVING: &str = r#"<style>@view-transition { navigation: auto }</style><script>
const p = new URLSearchParams(location.search).get('p');
const add = s => sessionStorage.t = (sessionStorage.t || '') + p + ':' + s + ' ';
let n = 0;
onpageswap = e => { add(e.viewTransition ? 'vt' : 'sin'); if (e.viewTransition) requestAnimationFrame(() => add('raf')); };
onpagehide = () => add('hide');
onpageshow = () => document.title = p + ++n;
</script><p>x</p>"#;

/// Una pagina de un solo color (`c`) que opta, con la transicion parada en su primer fotograma
/// mientras no se salte: la vieja entera encima y la nueva sin verse. El titulo se pone en
/// `pagereveal`: `p`, las veces que se ha ensenado este documento y si trae transicion.
const COLOURED: &str = r#"<style>@view-transition { navigation: auto }
::view-transition-group(root) { animation: espera 600s }
::view-transition-old(root) { animation: none }
::view-transition-new(root) { animation: none; opacity: 0 }
@keyframes espera { to { opacity: 1 } }</style><script>
const q = new URLSearchParams(location.search);
document.documentElement.style.background = '#' + q.get('c');
let n = 0, vt = null;
onpagereveal = e => { vt = e.viewTransition; document.title = q.get('p') + ++n + (vt ? 'vt' : 'sin'); };
</script>"#;

/// `p=x` tarda en su `pagehide`, y con el la respuesta a la orden de congelarse. `p=r`, al volver
/// de la cache, va adelante en el acto.
const SLOW: &str = r#"<!doctype html><script>
const p = new URLSearchParams(location.search).get('p');
let n = 0;
onpagehide = () => { if (p !== 'x') return; const end = Date.now() + 1500; while (Date.now() < end); };
onpageshow = e => { document.title = p + ++n; if (p === 'r' && e.persisted) history.forward(); };
</script><p>x</p>"#;

fn serve(s: &mut TcpStream, b: u16, log: &Mutex<Vec<String>>) {
    while let Some(head) = read_request(s) {
        let path = head.split(' ').nth(1).unwrap_or("/").to_string();
        let (route, query) = path.split_once('?').unwrap_or((&path, ""));
        let param = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
        // Una redireccion que pasa por el otro sitio y vuelve a `v`.
        if let Some(hop) = route.strip_prefix("/salta") {
            let to = match hop {
                "1" => format!("http://127.0.0.2:{b}/salta2?v={}", param("v")),
                _ => format!("http://127.0.0.1:{}/s?p=c", param("v")),
            };
            if s.write_all(format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\n\r\n").as_bytes()).is_err() {
                return;
            }
            continue;
        }
        // La pagina de `SWAPS` con otra politica de apertura.
        if route == "/coop" {
            let body = format!("<!doctype html>{SWAPS}<p>x</p>");
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCross-Origin-Opener-Policy: same-origin\r\nCache-Control: no-store\r\n";
            if s.write_all(format!("{head}Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).is_err() {
                return;
            }
            continue;
        }
        // Sin su origen, o con el (`mismo=1`), por la `Content-Security-Policy`.
        if route == "/caja" {
            let same = if param("mismo") == "1" { " allow-same-origin" } else { "" };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Security-Policy: sandbox allow-scripts{same}\r\n");
            if s.write_all(format!("{head}Content-Length: {}\r\n\r\n{BOXED}", BOXED.len()).as_bytes()).is_err() {
                return;
            }
            continue;
        }
        // Sin `no-store=1` se queda en la cache de ida y vuelta.
        if route == "/color" {
            let cache = if param("no-store") == "1" { "Cache-Control: no-store\r\n" } else { "" };
            let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{cache}");
            if s.write_all(format!("{head}Content-Length: {}\r\n\r\n{COLOURED}", COLOURED.len()).as_bytes()).is_err() {
                return;
            }
            continue;
        }
        let body = match route {
            // `marco=1`: con un marco del mismo origen, que hace lo mismo como `f`.
            "/ses" if param("marco") == "1" => format!("<!doctype html>{SESSION}<iframe src='/ses?p=f'></iframe>"),
            "/ses" => format!("<!doctype html>{SESSION}<p>x</p>"),
            "/vt" if param("marco") == "1" => format!("<!doctype html>{MOVING}<iframe src='/vt?p=f'></iframe>"),
            "/vt" => format!("<!doctype html>{MOVING}"),
            "/s" => format!("<!doctype html>{SWAPS}<p>x</p>"),
            "/lenta" => SLOW.to_string(),
            "/log" => {
                log.lock().unwrap().push(format!("{} {}", param("who"), param("seq")));
                String::new()
            }
            "/cuenta" => log.lock().unwrap().len().to_string(),
            // `marcos=1`: uno del mismo sitio y otro del otro; `hostil=1`: `pagehide` no termina.
            "/top" => {
                let frames = if param("marcos") == "1" {
                    format!("<iframe src='/hijo?who=mismo'></iframe><iframe src='http://127.0.0.2:{b}/hijo?who=otro'></iframe>")
                } else {
                    String::new()
                };
                let hostile = if param("hostil") == "1" { "<script>addEventListener('pagehide', () => { for (;;) {} });</script>" } else { "" };
                let unload = if param("unload") == "0" { "" } else { UNLOAD };
                format!("<!doctype html><title>cargando</title>{RECORDER}{unload}{hostile}{frames}<script>onload = () => document.title = 'listo';</script>")
            }
            // Al dejar de verse arma un temporizador.
            "/oculta" => "<!doctype html><script>document.addEventListener('visibilitychange', () => { if (document.hidden) setTimeout(() => fetch('/log?who=oculta&seq=temporizador'), 0); }); onload = () => document.title = 'listo';</script>".into(),
            "/tema" => "<!doctype html><script>matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => setTimeout(() => document.title = 'oscura', 0)); onload = () => document.title = 'listo';</script>".into(),
            "/hijo" => format!("<!doctype html>{RECORDER}{UNLOAD}"),
            // Espera a que lleguen `n` balizas en total.
            "/fin" => format!(
                "<!doctype html><title>fin</title><script>(async () => {{ for (;;) {{ const n = await (await fetch('/cuenta')).text(); if (+n >= {}) break; await new Promise(r => setTimeout(r, 20)); }} document.title = 'hecho'; }})();</script>",
                param("n").parse::<u32>().unwrap_or(0)
            ),
            _ => String::new(),
        };
        let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        if s.write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

/// Ejecuta el guion en un perfil nuevo y devuelve los titulos que anoto.
fn run(name: &str, script: &str) -> Vec<String> {
    let (code, titles, log) = run_to_the_end(name, script);
    assert_eq!(code, 0, "{log}");
    titles
}

/// Como [`run`], pero devuelve tambien con lo que sale la aplicacion y su `prueba.log`.
fn run_to_the_end(name: &str, script: &str) -> (i32, Vec<String>, String) {
    let dir: PathBuf = std::env::temp_dir().join(format!("sillar-ciclo-{name}-{}", std::process::id()));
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
    let titles = std::fs::read_to_string(dir.join("titulos.txt")).unwrap_or_default().lines().map(str::to_string).collect();
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    (code, titles, log)
}

/// Un paso del guion que agota su espera es un fallo y no se ejecuta nada de lo que viene
/// despues; con `quiza` delante se anota y se sigue.
#[test]
fn an_exhausted_wait_fails_the_script_unless_it_was_expected() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    // Nadie abre un dialogo ni pone ese titulo: las esperas se agotan con cualquier carga.
    for wait in ["esperar_dialogo 1", "esperar_titulo nunca 1", "esperar_descargas 1 1"] {
        let (code, titles, log) = run_to_the_end("agotada", &format!("{wait}\ntitulo titulos.txt\nsalir\n"));
        assert_eq!(code, sillar::testmode::EXIT_WAIT_EXHAUSTED, "{wait}: {log}");
        assert!(titles.is_empty(), "{wait}: el guion siguio: {titles:?}");
        assert!(log.starts_with(&format!("plazo agotado: {wait}: ")), "{log}");
        let (code, titles, log) = run_to_the_end("esperada", &format!("quiza {wait}\ntitulo titulos.txt\nsalir\n"));
        assert_eq!(code, 0, "{wait}: {log}");
        assert_eq!(titles.len(), 1, "{wait}: el guion no siguio: {log}");
        assert!(log.starts_with(&format!("plazo agotado (esperado): quiza {wait}: ")), "{log}");
    }
}

/// Una navegacion que deja la pagina y sus marcos: cada documento recibe `beforeunload` (sin
/// dialogo, porque no hubo activacion; como Chrome, que lo envia a todo documento con oyente),
/// `pagehide` (sin `persisted`), `visibilitychange` a `hidden` y `unload`, en ese orden. Sus balizas de `unload` llegan aunque su renderer ya no tenga
/// paginas. `cross`: el destino es del otro sitio (otro proceso para el documento de arriba).
fn leave_with_frames(cross: bool) {
    let s = sites();
    let (a, b) = (s.a, s.b);
    let dest = if cross { format!("http://127.0.0.2:{b}/fin?n=3") } else { format!("http://127.0.0.1:{a}/fin?n=3") };
    // Los plazos solo son topes contra cuelgues de la prueba.
    let script = format!(
        "navegar http://127.0.0.1:{a}/top?marcos=1\nesperar_carga\nesperar_titulo listo 120\n\
         navegar {dest}\nesperar_carga\nesperar_titulo hecho 120\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run(if cross { "otro" } else { "mismo" }, &script);
    assert_eq!(titles, ["hecho"], "balizas: {:?}", s.log.lock().unwrap());
    let mut log = s.log.lock().unwrap().clone();
    log.sort();
    let seq = "beforeunload-undefined-visible,pagehide-false-visible,visibilitychange-undefined-hidden,unload-undefined-hidden";
    assert_eq!(log, [format!("mismo {seq}"), format!("otro {seq}"), format!("top {seq}")]);
}

#[test]
fn leaving_for_another_site_unloads_the_page_and_its_frames_in_order() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    leave_with_frames(true);
}

#[test]
fn leaving_within_the_site_unloads_the_page_and_its_frames_in_order() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    leave_with_frames(false);
}

/// Cache de ida y vuelta: `beforeunload`, `pagehide` con `persisted` y despues `visibilitychange`; al volver,
/// el mismo documento (con lo que anoto) vuelve a ser visible y recibe `pageshow` con
/// `persisted`.
#[test]
fn back_forward_cache_hides_in_order() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let (a, b) = (s.a, s.b);
    let script = format!(
        "navegar http://127.0.0.1:{a}/top?unload=0\nesperar_carga\nesperar_titulo listo 120\n\
         navegar http://127.0.0.2:{b}/fin?n=0\nesperar_carga\nesperar_titulo hecho 120\nesperar_cache 1 120\n\
         orden volver\nesperar_titulo vuelta 120\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run("cache", &script);
    assert_eq!(titles, ["vuelta beforeunload-undefined-visible,pagehide-true-visible,visibilitychange-undefined-hidden,visibilitychange-undefined-visible"]);
}

/// `pageswap` y `pagereveal` entre documentos: el que se deja sabe adonde va solo si es del
/// mismo origen y no se pasa por otro, y `navigation.activation` se rehace al volver de la cache
/// de ida y vuelta.
#[test]
fn pages_of_the_tab_are_told_where_they_go_and_where_they_come_from() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let (a, b) = (s.a, s.b);
    let here = format!("http://127.0.0.1:{a}/s?p=");
    let script = format!(
        "navegar {here}a\nesperar_titulo a1 120\nesperar_carga\nnavegar {here}b\nesperar_titulo b1 120\nesperar_carga\nesperar_cache 1 120\n\
         orden volver\nesperar_titulo a2 120\norden recargar\nesperar_titulo a1 120\nesperar_carga\n\
         navegar http://127.0.0.1:{a}/salta1?v={a}\nesperar_titulo c1 120\nesperar_carga\n\
         navegar http://127.0.0.2:{b}/s?p=x\nesperar_titulo x1 120\nesperar_carga\nesperar_cache 1 120\n\
         orden volver\nesperar_titulo c2 120\nesperar_carga\nnavegar http://127.0.0.1:{a}/coop?p=k\nesperar_titulo k1 120\nesperar_carga\n\
         js document.title = sessionStorage.l\nesperar_titulo a 120\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run("intercambio", &script);
    let told: Vec<&str> = titles.first().map_or_else(Vec::new, |t| t.split_terminator(';').collect());
    assert_eq!(
        told,
        [
            "a reveal push - true",
            "a swap push b true",
            "b reveal push a true",
            "b swap traverse a true",
            "a reveal traverse b true",
            "a swap reload a true",
            "a reveal reload a true",
            "a swap null",
            "c reveal push a true",
            "c swap null",
            "c reveal traverse - true",
            // Del mismo origen, pero con otra `Cross-Origin-Opener-Policy`.
            "c swap null",
            // `navigation.activation` del que llega si es la de la norma: mismo origen.
            "k reveal push c true",
        ]
    );
}

/// Un oyente de salida que no termina no retiene al usuario: la pagina siguiente (del mismo
/// sitio, asi que del mismo renderer) carga, y los marcos reciben lo suyo.
#[test]
fn an_endless_unload_handler_does_not_hold_the_navigation() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/top?marcos=1&hostil=1\nesperar_carga\nesperar_titulo listo 120\n\
         navegar http://127.0.0.1:{a}/fin?n=2\nesperar_carga\nesperar_titulo hecho 120\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run("hostil", &script);
    assert_eq!(titles, ["hecho"]);
    let mut log = s.log.lock().unwrap().clone();
    log.sort();
    let seq = "beforeunload-undefined-visible,pagehide-false-visible,visibilitychange-undefined-hidden,unload-undefined-hidden";
    assert_eq!(log, [format!("mismo {seq}"), format!("otro {seq}")]);
}

/// Un temporizador que pide un suceso que llega sin mas compania (la pagina deja de verse,
/// cambia el tema) se cumple: el renderer no se queda dormido
/// hasta que le llegue otra cosa.
#[test]
fn a_hidden_page_runs_the_timer_its_visibility_listener_sets() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let (a, b) = (s.a, s.b);
    // La pagina que espera la baliza es del otro sitio: otro proceso, que no despierta a este.
    let script = format!(
        "navegar http://127.0.0.1:{a}/oculta\nesperar_carga\nesperar_titulo listo 120\n\
         tecla ctrl+t\nnavegar http://127.0.0.2:{b}/fin?n=1\nesperar_carga\nesperar_titulo hecho 60\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run("oculta", &script);
    assert_eq!(titles, ["hecho"]);
    assert_eq!(*s.log.lock().unwrap(), ["oculta temporizador"]);
}

#[test]
fn a_theme_change_runs_the_timer_its_listener_sets() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "tema claro\nnavegar http://127.0.0.1:{a}/tema\nesperar_carga\nesperar_titulo listo 120\n\
         tema oscuro\nesperar_titulo oscura 60\ntitulo titulos.txt\nsalir\n"
    );
    assert_eq!(run("tema", &script), ["oscura"]);
}

/// El `sessionStorage` es de la pestana: lo que escribe el documento que se va (`pageswap`,
/// `pagehide`, tambien los de sus marcos) ya esta cuando el que llega o el que vuelve de la cache
/// corre, en los dos sentidos, y nadie tapa lo ajeno con su copia vieja. El de otro origen, aparte.
#[test]
fn what_a_document_writes_on_leaving_is_there_for_the_one_shown_next() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let (here, there) = (format!("http://127.0.0.1:{}/ses?p=", s.a), format!("http://127.0.0.2:{}/ses?p=", s.b));
    let read = |p| format!("js document.title = sessionStorage.t\nesperar_titulo {p}:load 120\ntitulo titulos.txt\n");
    let (of_a, of_x) = (read("a"), read("x"));
    let script = format!(
        "navegar {here}a\nesperar_titulo a1 120\nesperar_carga\nnavegar {here}b\nesperar_titulo b1 120\nesperar_carga\nesperar_cache 1 120\n\
         orden volver\nesperar_titulo a2 120\norden avanzar\nesperar_titulo b2 120\norden volver\nesperar_titulo a3 120\n\
         navegar {here}c&marco=1\nesperar_titulo c1 120\nesperar_carga\norden volver\nesperar_titulo a4 120\n{of_a}\
         navegar {there}x\nesperar_titulo x1 120\nesperar_carga\nesperar_cache 1 120\norden volver\nesperar_titulo a5 120\n{of_a}\
         orden avanzar\nesperar_titulo x2 120\n{of_x}salir\n"
    );
    let titles = run("sesion", &script);
    let trail = |i: usize| titles.get(i).map_or_else(Vec::new, |t| t.split_whitespace().collect::<Vec<_>>());
    let first = [
        "a:load", "a:show", "a:swap", "a:hide", "b:load", "b:show", // a -> b
        "b:swap", "b:hide", "a:back", "a:reveal", // b -> a, de la cache
        "a:swap", "a:hide", "b:back", "b:reveal", // a -> b, de la cache
        "b:swap", "b:hide", "a:back", "a:reveal", // y otra vez atras
        "a:swap", "a:hide", "c:load", "f:load", "f:show", "c:show", // c, con un marco
        "f:hide", "c:swap", "c:hide", "a:back", "a:reveal", // primero sus marcos, como dice HTML
    ];
    assert_eq!(trail(0), first);
    // A otro origen y vuelta: lo suyo no se ve aqui.
    let second: Vec<&str> = first.iter().copied().chain(["a:swap", "a:hide", "a:back", "a:reveal"]).collect();
    assert_eq!(trail(1), second);
    assert_eq!(trail(2), ["x:load", "x:show", "x:swap", "x:hide", "x:back", "x:reveal"]);
}

/// Recorrer hacia un documento que aun no ha contestado si se congelo no lo descarta: el
/// recorrido espera la respuesta y vuelve a el desde la cache. Otra navegacion entretanto gana.
#[test]
fn a_traversal_waits_for_the_page_that_is_still_being_frozen() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let (here, there) = (format!("http://127.0.0.1:{}", s.a), format!("http://127.0.0.2:{}/lenta?p=x", s.b));
    let out = format!("navegar {there}\nesperar_titulo x1 120\nesperar_carga\nesperar_cache 1 120\n");
    let script = format!(
        "navegar {here}/lenta?p=a\nesperar_titulo a1 120\nesperar_carga\n{out}\
         orden volver\nesperar_titulo a2 120\norden avanzar\nnavegar {here}/fin?n=0\nesperar_titulo hecho 120\nesperar_carga\ntitulo titulos.txt\n\
         navegar {here}/lenta?p=r\nesperar_titulo r1 120\nesperar_carga\n{out}\
         js history.back()\nesperar_titulo x2 120\ntitulo titulos.txt\nsalir\n"
    );
    assert_eq!(run("lenta", &script), ["hecho", "x2"]);
}

/// Hacia un documento sin su origen y desde el, `pageswap` no dice nada ni `navigation.activation`
/// de donde se viene; con `allow-same-origin`, si. Una ventana de incognito tiene lo suyo y no sabe
/// nada de la normal.
#[test]
fn documents_without_their_origin_and_incognito_windows_are_told_nothing_of_the_others() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = format!("http://127.0.0.1:{}", s.a);
    let script = format!(
        "navegar {a}/s?p=a\nesperar_titulo a1 120\nesperar_carga\nnavegar {a}/caja?p=k\nesperar_titulo k1 120\nesperar_carga\n\
         navegar {a}/s?p=b\nesperar_titulo b1 120\nesperar_carga\nnavegar {a}/caja?p=m&mismo=1\nesperar_titulo m1 120\nesperar_carga\n\
         navegar {a}/s?p=c\nesperar_titulo c1 120\nesperar_carga\njs document.title = sessionStorage.l\nesperar_titulo a 120\ntitulo titulos.txt\n\
         orden nueva_incognito\nventana 1\nnavegar {a}/s?p=i\nesperar_titulo i1 120\nesperar_carga\nnavegar {a}/s?p=j\nesperar_titulo j1 120\nesperar_carga\n\
         js document.title = sessionStorage.l\nesperar_titulo i 120\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run("sin-origen", &script);
    let told = |i: usize| titles.get(i).map_or_else(Vec::new, |t| t.split_terminator(';').collect::<Vec<_>>());
    assert_eq!(told(0), ["a reveal push - true", "a swap null", "b reveal push - true", "b swap push m&mismo=1 true", "c reveal push m&mismo=1 true"]);
    assert_eq!(told(1), ["i reveal push - true", "i swap push j true", "j reveal push i true"]);
    let mut boxed = s.log.lock().unwrap().clone();
    boxed.sort();
    assert_eq!(boxed, ["k reveal_nada", "k swap_null", "m reveal_de", "m swap_destino"]);
}

/// Al dejar un documento con marcos por otro, en el mismo renderer, los marcos se descargan antes y
/// despues el padre recibe `pageswap` y `pagehide` («unload a document and its descendants»).
/// Que navegaciones llevan transicion (css-view-transitions-2, «can navigation trigger a
/// cross-document view-transition?»): las que pide la pagina y los recorridos, no las de la barra,
/// las recargas ni las que pasan por otro origen. Con ella, lo que se pide en `pageswap` para el
/// siguiente fotograma corre antes de irse, y los marcos se descargan despues.
#[test]
fn the_navigations_of_the_page_and_traversals_get_a_view_transition() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let here = format!("http://127.0.0.1:{}", s.a);
    let go = |p: &str| format!("js location.href = '{here}/vt?p={p}'\nesperar_titulo {p} 120\nesperar_carga\n");
    let script = format!(
        "navegar {here}/vt?p=a\nesperar_titulo a1 120\nesperar_carga\n{}navegar {here}/vt?p=c\nesperar_titulo c1 120\nesperar_carga\n\
         orden volver\nesperar_titulo b2 120\nesperar_carga\njs location.reload()\nesperar_titulo b1 120\nesperar_carga\n\
         js location.href = '{here}/salta1?v={}'\nesperar_titulo c1 120\nesperar_carga\n\
         navegar {here}/vt?p=m&marco=1\nesperar_titulo m1 120\nesperar_carga\n{}js document.title = sessionStorage.t\nesperar_titulo a:vt 120\ntitulo titulos.txt\nsalir\n",
        go("b"),
        s.a,
        go("d"),
    );
    let titles = run("transiciones", &script);
    let trail: Vec<&str> = titles.first().map_or_else(Vec::new, |t| t.split_whitespace().collect());
    let want = [
        // La pidio la pagina.
        "a:vt", "a:raf", "a:hide", //
        // La barra de direcciones.
        "b:sin", "b:hide", //
        // Atras, desde la interfaz: un recorrido si.
        "c:vt", "c:raf", "c:hide", //
        // Recargar, y una redireccion que pasa por otro origen.
        "b:sin", "b:hide", "b:sin", "b:hide", //
        // Con un marco: el padre antes.
        "m:vt", "m:raf", "f:hide", "m:hide",
    ];
    assert_eq!(trail, want, "{titles:?}");
}

/// Lo que se ve en la ventana: el documento que llega se ensena con el que se deja encima, por
/// cualquiera de los caminos por los que se llega a el.
#[test]
fn the_page_that_follows_is_first_shown_with_the_one_left_on_top() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let here = format!("http://127.0.0.1:{}/color", s.a);
    // Medio segundo antes de mirar: el fotograma del que se deja ya no esta en la ventana.
    let seen = |colour: &str| format!("esperar 500\nesperar_color {colour} 100000 60\n");
    let skip = |own: &str| format!("js vt.skipTransition()\n{}", seen(own));
    let go = |how: &str, page: &str, colour: &str, more: &str, title: &str| {
        format!("js location.{how}('{here}?p={page}&c={colour}{more}')\nesperar_titulo {title} 120\nesperar_carga\n")
    };
    let script = [
        format!("navegar {here}?p=a&c=008000\nesperar_titulo a1sin 120\nesperar_carga\n"),
        seen("008000"),
        // Ida: se ve el verde de `a` sobre el azul de `b`.
        go("assign", "b", "0000ff", "", "b1vt"),
        seen("008000"),
        skip("0000ff"),
        // Atras, desde la cache: el azul de `b` sobre el verde de `a`.
        "js history.back()\nesperar_titulo a2vt 120\n".to_string(),
        seen("0000ff"),
        skip("008000"),
        // Con `replace`.
        go("replace", "c", "ff0000", "", "c1vt"),
        seen("008000"),
        skip("ff0000"),
        // Otra navegacion mientras anima: la siguiente ensena lo que habia, no el arbol.
        go("assign", "d", "0000ff", "&no-store=1", "d1vt"),
        seen("ff0000"),
        go("assign", "e", "008000", "", "e1vt"),
        seen("0000ff"),
        skip("008000"),
        // Atras sin cache: `d` se vuelve a cargar y recibe la de `e`.
        "js history.back()\nesperar_titulo d1vt 120\nesperar_carga\n".to_string(),
        seen("008000"),
        skip("0000ff"),
        "titulo titulos.txt\nsalir\n".to_string(),
    ]
    .concat();
    let titles = run("transiciones-vistas", &script);
    assert_eq!(titles, ["d1vt"]);
}

#[test]
fn frames_are_unloaded_before_their_parent_is_swapped() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let here = format!("http://127.0.0.1:{}/ses?p=", s.a);
    let script = format!(
        "navegar {here}c&marco=1\nesperar_titulo c1 120\nesperar_carga\nnavegar {here}d\nesperar_titulo d1 120\nesperar_carga\n\
         js document.title = sessionStorage.t\nesperar_titulo c:load 120\ntitulo titulos.txt\nsalir\n"
    );
    let titles = run("marcos-primero", &script);
    let trail: Vec<&str> = titles.first().map_or_else(Vec::new, |t| t.split_whitespace().collect());
    assert_eq!(trail, ["c:load", "f:load", "f:show", "c:show", "f:hide", "c:swap", "c:hide", "d:load", "d:show"]);
}
