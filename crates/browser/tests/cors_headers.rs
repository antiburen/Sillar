//! Lo que una pagina y sus workers ven de las cabeceras de una respuesta CORS (Fetch,
//! «CORS filtered response»), con el navegador entero y el renderer real en su sandbox: `fetch`,
//! `XMLHttpRequest`, Cache Storage y service worker. Servidores solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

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

/// Ruta y origen de una peticion.
fn read(s: &mut TcpStream) -> Option<(String, String)> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let path = head.split_whitespace().nth(1)?.to_string();
    let origin = head.lines().find_map(|l| l.strip_prefix("origin: ").or_else(|| l.strip_prefix("Origin: "))).unwrap_or("").to_string();
    Some((path, origin))
}

/// Cabeceras de mas de `/cors/*`, con las que un script de otro origen no puede leer.
const SECRET: &str = "X-Secreto: 1\r\nX-Publico: 2\r\nETag: \"v\"\r\nLink: </nada>; rel=help\r\nContent-Language: es\r\nSet-Cookie: s=1\r\n\
    Vary: X-A\r\n";

fn server() -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                while let Some((path, origin)) = read(&mut s) {
                    let (headers, body) = answer(&path, &origin);
                    let out = format!("HTTP/1.1 200 OK\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

fn answer(path: &str, origin: &str) -> (String, String) {
    let route = path.split('?').next().unwrap_or(path);
    let js = |body: String| ("Content-Type: text/javascript\r\nCache-Control: no-store\r\n".to_string(), body);
    let cors = |extra: &str| {
        let headers = format!("Content-Type: text/plain\r\nCache-Control: no-store\r\n{SECRET}{extra}");
        (headers, "dato".to_string())
    };
    let any = "Access-Control-Allow-Origin: *\r\n";
    match route {
        "/cors/plain" => cors(any),
        "/cors/expose" => cors(&format!("{any}Access-Control-Expose-Headers: X-Publico, Set-Cookie\r\n")),
        "/cors/star" => {
            cors(&format!("Access-Control-Allow-Origin: {origin}\r\nAccess-Control-Allow-Credentials: true\r\nAccess-Control-Expose-Headers: *\r\n"))
        }
        "/cors/vary-star" => (format!("Content-Type: text/plain\r\nVary: *\r\n{any}"), "dato".into()),
        "/page" => ("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n".into(), PAGE.into()),
        "/worker.js" => js(format!("{PROBES}{WORKER}")),
        "/sw.js" => js(SW.into()),
        "/sw-page" => ("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n".into(), SW_PAGE.into()),
        _ => ("Content-Type: text/plain\r\n".into(), String::new()),
    }
}

/// Lo que se mide igual en la pagina y en un worker. Las cuatro cabeceras de la lista segura que
/// mandan todas se abrevian como `S`: el titulo tiene un largo maximo.
const PROBES: &str = r#"
const short = s => s.replace('cache-control,content-language,content-length,content-type', 'S');
const names = h => short([...h.keys()].join(','));
const xhrNames = x => short(x.getAllResponseHeaders().trim().split('\r\n').map(l => l.split(':')[0]).sort().join(','));
const viaFetch = async (url, o) => names((await fetch(url, o)).headers);
const viaXhr = (url, sync, creds) => new Promise(done => {
  const x = new XMLHttpRequest();
  x.open('GET', url, !sync);
  x.withCredentials = !!creds;
  const read = () => done(xhrNames(x) + ' ' + x.getResponseHeader('x-secreto') + ' ' + x.getResponseHeader('vary'));
  x.onload = read;
  x.onerror = () => done('error');
  x.send();
  if (sync) read();
});
"#;

const WORKER: &str = r#"
const run = async other => [
  await viaFetch(other + '/cors/plain'),
  await viaXhr(other + '/cors/plain', false),
  await viaXhr(other + '/cors/plain', true),
];
onmessage = async e => postMessage(await run(e.data));
onconnect = e => { const port = e.ports[0]; port.onmessage = async m => port.postMessage(await run(m.data)); };
"#;

const PAGE: &str = r#"<script>
const short = s => s.replace('cache-control,content-language,content-length,content-type', 'S');
const names = h => short([...h.keys()].join(','));
const xhrNames = x => short(x.getAllResponseHeaders().trim().split('\r\n').map(l => l.split(':')[0]).sort().join(','));
const viaFetch = async (url, o) => names((await fetch(url, o)).headers);
const viaXhr = (url, creds) => new Promise(done => {
  const x = new XMLHttpRequest();
  x.open('GET', url);
  x.withCredentials = !!creds;
  x.onload = () => done(xhrNames(x) + ' ' + x.getResponseHeader('x-secreto') + ' ' + x.getResponseHeader('vary'));
  x.onerror = () => done('error');
  x.send();
});
(async () => {
  const other = 'http://127.0.0.1:' + new URLSearchParams(location.search).get('otro');
  const out = [];
  const say = (k, v) => out.push(k + '=' + v);
  say('plain', await viaFetch(other + '/cors/plain'));
  say('expose', await viaFetch(other + '/cors/expose'));
  say('star', await viaFetch(other + '/cors/star'));
  say('credentials', await viaFetch(other + '/cors/star', {credentials: 'include'}));
  say('same', await viaFetch('/cors/plain'));
  say('opaque', '[' + await viaFetch(other + '/cors/plain', {mode: 'no-cors'}) + ']');
  say('xhr', await viaXhr(other + '/cors/plain'));
  say('xhr-credentials', await viaXhr(other + '/cors/star', true));
  const w = new Worker('/worker.js');
  say('worker', await new Promise(done => { w.onmessage = e => done(e.data.join(' ')); w.postMessage(other); }));
  const s = new SharedWorker('/worker.js');
  say('shared', await new Promise(done => { s.port.onmessage = e => done(e.data.join(' ')); s.port.postMessage(other); }));
  // Cache Storage aun hace caso del `Vary` que la pagina no ve, tambien el de una copia.
  const cache = await caches.open('c');
  const url = other + '/cors/plain?cache';
  const request = v => new Request(url, {headers: {'X-A': v}});
  const response = await fetch(url);
  await cache.put(request('1'), response.clone());
  const hit = await cache.match(request('1'));
  say('cache', names(hit.headers) + ' ' + !!(await cache.match(request('2'))) + ' ' + !!(await cache.match(request('2'), {ignoreVary: true})));
  const again = await caches.open('d');
  await again.put(request('1'), hit.clone());
  say('copy', !!(await again.match(request('1'))) + ' ' + !!(await again.match(request('2'))));
  say('vary-star', await cache.put(other + '/cors/vary-star', await fetch(other + '/cors/vary-star')).then(() => 'stored', e => e.name));
  await cache.add(other + '/cors/expose?add');
  say('add', names((await cache.match(other + '/cors/expose?add')).headers));
  document.title = 'fin;' + out.join(';');
})().catch(e => { document.title = 'fin;' + e; });
</script>"#;

const SW: &str = r#"
const short = s => s.replace('cache-control,content-language,content-length,content-type', 'S');
onactivate = e => e.waitUntil(clients.claim());
let seen = '';
onfetch = e => {
  const path = new URL(e.request.url).pathname;
  if (path === '/seen') e.respondWith(new Response(seen));
  else if (path.startsWith('/cors/')) e.respondWith(fetch(e.request).then(async r => {
    seen = short([...r.headers.keys()].join(','));
    const cache = await caches.open('sw');
    await cache.put(e.request, r.clone());
    return path === '/cors/plain' ? cache.match(e.request) : r;
  }));
};
"#;

const SW_PAGE: &str = r#"<script>
const names = h => [...h.keys()].join(',').replace('cache-control,content-language,content-length,content-type', 'S');
(async () => {
  const other = 'http://127.0.0.1:' + new URLSearchParams(location.search).get('otro');
  const claimed = new Promise(done => navigator.serviceWorker.oncontrollerchange = done);
  await navigator.serviceWorker.register('/sw.js');
  await claimed;
  const out = [];
  for (const path of ['/cors/plain', '/cors/expose']) {
    const page = names((await fetch(other + path)).headers);
    out.push(page + ' ' + await (await fetch('/seen')).text());
  }
  document.title = 'sw;' + out.join(';');
})().catch(e => { document.title = 'sw;' + e; });
</script>"#;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sillar-cors-headers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_cors_response_only_shows_what_it_exposes() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, b) = (server(), server());
    let visit = |path: &str, title: &str| format!("navegar http://127.0.0.1:{a}{path}?otro={b}\nesperar_titulo {title} 120\ntitulo titulos.txt\n");
    let script = [visit("/page", "fin"), visit("/sw-page", "sw"), "salir\n".into()].concat();
    let dir = folder();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        service_workers: true,
        urls: vec!["sillar://ajustes/".into()],
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (titles, log) = (read("titulos.txt"), read("prueba.log"));
    assert_eq!(code, 0, "{log}");
    let _ = std::fs::remove_dir_all(&dir);
    let got: Vec<Vec<&str>> = titles.lines().map(|t| t.split(';').skip(1).collect()).collect();
    // `S`: `cache-control`, `content-language`, `content-length` y `content-type`.
    let same = "access-control-allow-origin,S,etag,link,vary,x-publico,x-secreto";
    let expected = [
        "plain=S",
        "expose=S,x-publico",
        "star=access-control-allow-credentials,access-control-allow-origin,access-control-expose-headers,S,etag,link,vary,x-publico,x-secreto",
        "credentials=S",
        &format!("same={same}"),
        "opaque=[]",
        "xhr=S null null",
        "xhr-credentials=S null null",
        "worker=S S null null S null null",
        "shared=S S null null S null null",
        "cache=S false true",
        "copy=true false",
        "vary-star=TypeError",
        "add=S,x-publico",
    ];
    assert_eq!(got.first().map(Vec::as_slice).unwrap_or_default(), expected, "{titles} {log}");
    // El hilo ve lo mismo que veria la pagina, y entrega eso.
    let through = ["S S", "S,x-publico S,x-publico"];
    assert_eq!(got.get(1).map(Vec::as_slice).unwrap_or_default(), through, "{titles} {log}");
}
