//! El `XMLHttpRequest` sincrono de la ventana con el navegador entero y el renderer real en su
//! sandbox: la pagina espera sin ejecutar nada suyo, con las comprobaciones de una peticion normal,
//! la politica `sync-xhr`, la salida del documento, el service worker y lo que pasa si se cierra,
//! navega o no contesta. Servidores solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

/// Linea de peticion, cabeceras (en minusculas) y cuerpo.
struct Asked {
    method: String,
    path: String,
    head: String,
    body: usize,
}

impl Asked {
    fn header(&self, name: &str) -> String {
        self.head.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix(": ")).unwrap_or("").to_string()
    }
}

fn read(s: &mut TcpStream) -> Option<Asked> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&buf).to_ascii_lowercase();
    let mut first = std::str::from_utf8(&buf).ok()?.split_whitespace();
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let mut asked = Asked { method, path, head, body: 0 };
    asked.body = asked.header("content-length").parse().unwrap_or(0);
    s.read_exact(&mut vec![0; asked.body.min(8 << 20)]).ok()?;
    Some(asked)
}

struct Server {
    port: u16,
    /// `METODO RUTA` de cada peticion.
    log: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn asked(&self, what: &str) -> usize {
        self.log.lock().unwrap().iter().filter(|l| l.as_str() == what).count()
    }
}

/// `/hold` contesta cuando exista `release`; sin el, nunca.
fn server(release: Option<PathBuf>) -> Server {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = log.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (seen, release) = (seen.clone(), release.clone());
            std::thread::spawn(move || {
                while let Some(asked) = read(&mut s) {
                    seen.lock().unwrap().push(format!("{} {}", asked.method, asked.path));
                    let (status, headers, body) = answer(&asked, release.as_deref());
                    let out = format!("HTTP/1.1 {status}\r\n{headers}Cache-Control: no-store\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    Server { port, log }
}

fn answer(asked: &Asked, release: Option<&std::path::Path>) -> (&'static str, String, String) {
    let (route, query) = asked.path.split_once('?').unwrap_or((&asked.path, ""));
    let text = |body: String| ("200 OK", "Content-Type: text/plain\r\n".to_string(), body);
    let page = |headers: &str, body: &str| ("200 OK", format!("Content-Type: text/html; charset=utf-8\r\n{headers}"), format!("{COMMON}{body}"));
    match route {
        "/echo" => text(format!("{} cookie[{}] referer[{}] len={}", asked.method, asked.header("cookie"), asked.header("referer"), asked.body)),
        "/setcookie" => ("200 OK", "Set-Cookie: srv=1; Path=/\r\n".into(), "puesta".into()),
        "/slow" => {
            std::thread::sleep(Duration::from_millis(600));
            text("lenta".into())
        }
        "/hold" => {
            while !release.is_some_and(std::path::Path::exists) {
                std::thread::sleep(Duration::from_millis(50));
            }
            text("suelta".into())
        }
        // Con `?cerrado`, sin CORS.
        "/open" if query == "cerrado" => text("no".into()),
        "/open" => ("200 OK", "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: x-a\r\n".into(), "abierta".into()),
        "/redir" => ("302 Found", format!("Location: http://127.0.0.1:{query}/open\r\n"), String::new()),
        "/from-sw" => ("404 Not Found", "Content-Type: text/plain\r\n".into(), "red".into()),
        "/sw.js" => ("200 OK", "Content-Type: text/javascript\r\n".into(), SW.into()),
        "/csp" => page("Content-Security-Policy: connect-src 'self'\r\n", CSP),
        "/nopolicy" => page("Permissions-Policy: sync-xhr=()\r\n", POLICY),
        "/frames" => page("", FRAMES),
        "/frame" => page("", FRAME),
        "/main" => page("", MAIN),
        "/leave" => page("", LEAVE),
        "/after" => page("", AFTER),
        "/sw" => page("", SW_PAGE),
        "/holding" => page("", HOLDING),
        "/looping" => page("", LOOPING),
        "/click" => page("", CLICK),
        _ => ("404 Not Found", String::new(), String::new()),
    }
}

const COMMON: &str = r#"<!doctype html><title>cargando</title><body><script>
const sync = (method, url, o = {}) => {
  const x = new XMLHttpRequest();
  x.open(method, url, false);
  for (const [k, v] of Object.entries(o.headers || {})) x.setRequestHeader(k, v);
  x.send(o.body);
  return x;
};
const tried = f => { try { return f(); } catch (e) { return e.name; } };
const other = new URLSearchParams(location.search).get('otro');
</script>"#;

const MAIN: &str = r#"<script>
(async () => {
  const out = [], log = [];
  const told = new Promise(done => addEventListener('message', done, {once: true}));
  postMessage(1, '*');
  setTimeout(() => log.push('timer'), 0);
  Promise.resolve().then(() => log.push('micro'));
  const x = new XMLHttpRequest();
  x.onreadystatechange = () => log.push('rsc' + x.readyState);
  for (const t of ['loadstart', 'progress', 'load', 'loadend', 'error']) x['on' + t] = () => log.push(t);
  x.open('GET', '/slow', false);
  x.send();
  log.push('returned');
  await told;
  await new Promise(done => setTimeout(done, 0));
  out.push('order ' + log.join(' ') + ' ' + x.status + ' ' + x.responseText);

  out.push('setters ' + [
    tried(() => { const y = new XMLHttpRequest(); y.open('GET', '/echo', false); y.timeout = 0; }),
    tried(() => { const y = new XMLHttpRequest(); y.open('GET', '/echo', false); y.responseType = ''; }),
    tried(() => { const y = new XMLHttpRequest(); y.timeout = 5; y.open('GET', '/echo', false); }),
    tried(() => { const y = new XMLHttpRequest(); y.responseType = 'text'; y.open('GET', '/echo', false); }),
  ].join(' '));

  sync('GET', '/setcookie');
  out.push('set ' + document.cookie.includes('srv=1'));
  // Mas escrituras de las que caben en el cupo: la ultima tiene que ir delante de la peticion.
  for (let i = 0; i < 1500; i++) document.cookie = 'n=' + i;
  document.cookie = 'last=1';
  const sent = sync('GET', '/echo').responseText;
  out.push('cookie ' + sent.includes('last=1') + ' ' + sent.includes('srv=1') + ' ' + sent.includes('n=1499'));

  history.pushState(null, '', '/pushed');
  out.push('referer ' + sync('GET', '/echo').responseText.includes('/pushed]'));
  history.replaceState(null, '', location.href.replace('/pushed', '/main'));

  const there = 'http://127.0.0.1:' + other + '/open';
  out.push('cors ' + [
    tried(() => sync('GET', there).responseText),
    tried(() => sync('GET', there + '?cerrado').responseText),
    tried(() => sync('GET', there, {headers: {'x-a': '1'}}).responseText),
  ].join(' '));

  const blob = URL.createObjectURL(new Blob(['blob!']));
  out.push('local ' + sync('GET', 'data:,hola').responseText + ' ' + sync('GET', blob).responseText);
  out.push('big ' + sync('POST', '/echo', {body: 'a'.repeat(3 << 20)}).responseText.split(' ').pop());

  sync('GET', '/echo?perf');
  const e = performance.getEntriesByName(location.origin + '/echo?perf');
  out.push('perf ' + e.length + ' ' + e[0]?.initiatorType + ' ' + e[0]?.responseStatus + ' ' + (e[0]?.responseEnd >= e[0]?.startTime));
  document.title = out.join(';');
})();
</script>"#;

const CSP: &str = r#"<script>
(async () => {
  const seen = [];
  const both = new Promise(done => addEventListener('securitypolicyviolation', e => { seen.push(e.effectiveDirective); if (seen.length === 2) done(); }));
  const direct = tried(() => sync('GET', 'http://127.0.0.1:' + other + '/open').responseText);
  const redirected = tried(() => sync('GET', '/redir?' + other).responseText);
  await both;
  document.title = 'csp ' + [direct, redirected, ...seen].join(' ');
})();
</script>"#;

const POLICY: &str = r#"<script>
const x = new XMLHttpRequest();
x.open('GET', '/echo?never', false);
const first = tried(() => x.send()) + ' ' + x.readyState + ' ' + x.status;
fetch('/echo?async').then(r => document.title = 'policy ' + first + ' ' + r.status);
</script>"#;

const FRAME: &str = r#"<script>
parent.postMessage(tried(() => sync('GET', '/echo?frame').status), '*');
</script>"#;

const FRAMES: &str = r#"<script>
const frame = (src, allow) => new Promise(done => {
  const f = document.createElement('iframe');
  if (allow) f.allow = allow;
  addEventListener('message', e => { if (e.source === f.contentWindow) done(e.data); });
  f.src = src;
  document.body.appendChild(f);
});
(async () => {
  const there = 'http://127.0.0.1:' + other + '/frame';
  document.title = 'frames ' + [await frame('/frame', "sync-xhr 'none'"), await frame(there), await frame(there, "sync-xhr 'none'")].join(' ');
})();
</script>"#;

const LEAVE: &str = r#"<script>
for (const type of ['beforeunload', 'pagehide', 'unload']) {
  addEventListener(type, () => sessionStorage.setItem(type, tried(() => 'status ' + sync('GET', '/echo?' + type).status)));
}
document.title = 'leaving ' + sync('GET', '/echo?before').status;
location.href = '/after';
</script>"#;

const AFTER: &str = r#"<script>
const said = k => sessionStorage.getItem(k);
document.title = 'after ' + said('beforeunload') + ' ' + said('pagehide') + ' ' + said('unload');
</script>"#;

const SW: &str = "
oninstall = () => skipWaiting();
onactivate = e => e.waitUntil(clients.claim());
onfetch = e => { if (e.request.url.includes('/from-sw')) e.respondWith(new Response('del sw')); };
";

const SW_PAGE: &str = r#"<script>
(async () => {
  const claimed = new Promise(done => navigator.serviceWorker.oncontrollerchange = done);
  await navigator.serviceWorker.register('/sw.js');
  if (!navigator.serviceWorker.controller) await claimed;
  const later = await (await fetch('/from-sw')).text();
  const now = sync('GET', '/from-sw');
  document.title = 'sw ' + later + ', ' + now.status + ' ' + now.responseText;
})();
</script>"#;

const HOLDING: &str = r#"<script>
setTimeout(() => {
  // Sale antes que la peticion: el guion de prueba sabe que la pagina ya espera.
  sessionStorage.setItem('s', 'waiting');
  sync('GET', '/hold');
  document.title = 'released';
}, 0);
</script>"#;

const LOOPING: &str = r#"<script>
setTimeout(() => {
  sessionStorage.setItem('s', 'waiting');
  for (;;) tried(() => sync('GET', '/echo?loop'));
}, 0);
</script>"#;

const CLICK: &str = r#"<script>
onclick = () => { document.title = 'got ' + sync('GET', '/hold').responseText; };
document.title = 'listo';
</script>"#;

fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sillar-xhr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Ejecuta el navegador con `script` en `dir`, que borra; devuelve los titulos anotados, el informe
/// y el registro.
fn run(dir: PathBuf, script: &str, tweak: impl FnOnce(&mut Options)) -> (Vec<String>, String, String) {
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let mut opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec!["sillar://ajustes/".into()],
        ..Options::default()
    };
    tweak(&mut opts);
    let code = sillar::app::run(opts, std::time::Instant::now());
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    assert_eq!(code, 0, "{}", read("prueba.log"));
    let titles = read("titulos.txt").lines().map(str::to_string).collect();
    let (report, log) = (read("informe.txt"), read("prueba.log"));
    let _ = std::fs::remove_dir_all(&dir);
    (titles, report, log)
}

/// Navega y anota el titulo que empiece por `title`.
fn visit(port: u16, path: &str, title: &str) -> String {
    format!("navegar http://127.0.0.1:{port}{path}\nesperar_titulo {title} 120\ntitulo titulos.txt\n")
}

#[test]
fn the_page_waits_for_its_answer_with_the_checks_of_any_request() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, b) = (server(None), server(None));
    let other = b.port;
    let script = [
        visit(a.port, &format!("/main?otro={other}"), "order"),
        visit(a.port, &format!("/csp?otro={other}"), "csp"),
        visit(a.port, "/nopolicy", "policy"),
        visit(a.port, &format!("/frames?otro={other}"), "frames"),
        visit(a.port, "/leave", "after"),
        "salir\n".into(),
    ]
    .concat();
    let (titles, _, log) = run(folder("checks"), &script, |_| {});
    let main: Vec<&str> = titles.first().map_or(Vec::new(), |t| t.split(';').collect());
    let expected = [
        "order rsc1 rsc4 load loadend returned micro timer 200 lenta",
        "setters InvalidAccessError InvalidAccessError InvalidAccessError InvalidAccessError",
        "set true",
        "cookie true true true",
        "referer true",
        "cors abierta NetworkError abierta",
        "local hola blob!",
        "big len=3145728",
        "perf 1 xmlhttprequest 200 true",
    ];
    assert_eq!(main, expected, "{titles:?} {log}");
    assert_eq!(b.asked("OPTIONS /open"), 1);
    assert_eq!(
        &titles[1..],
        [
            "csp NetworkError NetworkError connect-src connect-src",
            "policy NetworkError 4 0 200",
            "frames NetworkError 200 NetworkError",
            "after NetworkError NetworkError NetworkError"
        ],
        "{log}"
    );
    assert_eq!((a.asked("GET /echo?never"), a.asked("GET /echo?frame"), b.asked("GET /echo?frame")), (0, 0, 1));
    assert_eq!(a.asked("GET /echo?before"), 1);
    for left in ["beforeunload", "pagehide", "unload"] {
        assert_eq!(a.asked(&format!("GET /echo?{left}")), 0, "{left}");
    }
}

#[test]
fn the_service_worker_does_not_see_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let a = server(None);
    let script = [visit(a.port, "/sw", "sw "), "salir\n".into()].concat();
    let (titles, _, log) = run(folder("sw"), &script, |o| o.service_workers = true);
    assert_eq!(titles, ["sw del sw, 404 red"], "{log}");
    assert_eq!(a.asked("GET /from-sw"), 1);
}

/// Con la peticion sin contestar, la pestana navega y la pagina deja de esperar.
#[test]
fn navigating_away_ends_the_wait() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let a = server(None);
    let script =
        [format!("navegar http://127.0.0.1:{}/holding\nesperar_almacen waiting 120\n", a.port), visit(a.port, "/after", "after"), "salir\n".into()].concat();
    let (titles, _, log) = run(folder("navigate"), &script, |_| {});
    assert_eq!(titles, ["after null null null"], "{log}");
    assert_eq!(a.asked("GET /hold"), 1);
}

/// Una pagina que encadena esperas sin parar no impide cerrar su pestana, y al cerrarla deja de
/// pedir.
#[test]
fn a_loop_of_waits_does_not_keep_its_tab_open() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let a = server(None);
    // La pestana nueva queda delante; se vuelve a la del bucle, se cierra y en la que queda se pide
    // otra pagina del mismo sitio.
    let script = [
        format!("navegar http://127.0.0.1:{}/looping\nesperar_almacen waiting 120\ntecla ctrl+t\ntecla ctrl+1\ntecla ctrl+w\n", a.port),
        visit(a.port, "/after", "after"),
        "pestanas pestanas.txt\nsalir\n".into(),
    ]
    .concat();
    let dir = folder("loop");
    let (titles, _, log) = run(dir, &script, |_| {});
    assert_eq!(titles, ["after null null null"], "{log}");
    let asked = a.log.lock().unwrap().clone();
    let after = asked.iter().position(|l| l == "GET /after").expect("la otra pagina se pidio");
    assert!(asked[..after].iter().any(|l| l == "GET /echo?loop"), "{log}");
    // Cerrada, no pide mas: como mucho, la que ya iba en camino.
    assert!(asked[after..].iter().filter(|l| *l == "GET /echo?loop").count() <= 1, "{log}");
}

/// Una pagina que espera tras una pulsacion se avisa como la que no responde; la respuesta llega
/// igual y el aviso se quita.
#[test]
fn a_long_wait_is_a_page_that_does_not_answer() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let dir = folder("hung");
    // El servidor contesta cuando el guion ha escrito el informe, ya con la pagina avisada.
    let a = server(Some(dir.join("informe.txt")));
    let script = format!(
        "navegar http://127.0.0.1:{}/click\nesperar_carga\nesperar_titulo listo 120\nclic 400 300\nesperar_colgada\ninforme informe.txt\n\
         clic_pregunta permitir\nesperar_titulo got 120\ntitulo titulos.txt\nesperar_respuesta\ninforme informe.txt\nsalir\n",
        a.port
    );
    let (titles, report, log) = run(dir, &script, |o| o.input_hang_timeout = Some(Duration::from_secs(1)));
    let tab: Vec<&str> = report.lines().filter(|l| l.starts_with("pestana 0:")).collect();
    assert_eq!(tab.len(), 2, "{report}{log}");
    assert!(tab[0].contains("colgada=true") && tab[1].contains("colgada=false"), "{report}{log}");
    assert_eq!(titles, ["got suelta"], "{report}{log}");
}
