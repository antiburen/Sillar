//! Un cuerpo leido a trozos llega entero (Fetch, «read a body») tambien con el monton del worker o
//! del service worker casi lleno, con el navegador entero y el renderer real en su sandbox. Las
//! combinaciones se comprueban por longitud y suma. Servidores solo en 127.0.0.1.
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

const SIZE: usize = 4_173_036;
/// El trozo que pide el caso de `Range`.
const PART: std::ops::Range<usize> = 100_000..3_000_000;

fn byte(k: usize) -> u8 {
    ((k * 7 + k / 251) % 256) as u8
}

/// Longitud y suma, como la calcula la pagina.
fn sum(part: std::ops::Range<usize>) -> String {
    let n = part.len();
    let h = part.fold(0u32, |h, k| h.wrapping_mul(31).wrapping_add(u32::from(byte(k))));
    format!("{n} {h}")
}

/// Metodo, ruta y `Range` de una peticion.
type Request = (String, String, Option<(usize, usize)>);

fn read(s: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&buf).to_ascii_lowercase();
    let mut first = head.split_whitespace();
    let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
    let range = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).and_then(|r| {
        let (a, b) = r.split_once('-')?;
        Some((a.parse().ok()?, b.parse().ok()?))
    });
    Some((method, path, range))
}

/// `/s/…` es el cuerpo, escrito a trozos; lo demas, las paginas y scripts de la prueba.
fn answer(s: &mut TcpStream, method: &str, path: &str, range: Option<(usize, usize)>, other: u16) -> std::io::Result<()> {
    const CORS: &str = "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: x-mia, range\r\n";
    if path.starts_with("/s/") && method != "options" {
        let (status, from, to) = match range {
            Some((a, b)) => (format!("206 Partial Content\r\nContent-Range: bytes {a}-{b}/{SIZE}"), a, b + 1),
            None => ("200 OK".into(), 0, SIZE),
        };
        let data: Vec<u8> = (from..to).map(byte).collect();
        write!(s, "HTTP/1.1 {status}\r\n{CORS}Content-Type: video/mp2t\r\nCache-Control: max-age=3600\r\nContent-Length: {}\r\n\r\n", data.len())?;
        return data.chunks(8192).try_for_each(|c| s.write_all(c));
    }
    let (ct, text) = match path.split('?').next().unwrap_or(path) {
        "/" => ("text/html", PAGE),
        "/w.js" => ("text/javascript", WORKER),
        "/sw.js" => ("text/javascript", SW),
        _ => ("text/plain", ""),
    };
    let text = text.replace("@B@", &format!("http://127.0.0.1:{other}")).replace("@FILL@", FILL);
    write!(s, "HTTP/1.1 200 OK\r\n{CORS}Content-Type: {ct}\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n{text}", text.len())
}

fn server(listener: TcpListener, other: u16) {
    std::thread::spawn(move || {
        for s in listener.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                while let Some((method, path, range)) = read(&mut s) {
                    if answer(&mut s, &method, &path, range, other).is_err() {
                        return;
                    }
                }
            });
        }
    });
}

/// Casi todo el monton de un worker (64 MiB), retenido.
const FILL: &str = "const keep = []; try { for (let i = 0; i < 990; i++) keep.push(new ArrayBuffer(65536)) } catch (e) {}";

const WORKER: &str = r#"
const B = '@B@';
@FILL@
const tally = () => { const t = { n: 0, h: 0, add(v) { t.n += v.length; for (let i = 0; i < v.length; i++) t.h = (t.h * 31 + v[i]) | 0 }, end: () => t.n + ' ' + (t.h >>> 0) }; return t };
const whole = b => { const t = tally(); t.add(new Uint8Array(b)); return t.end() };
const drain = async (r, step) => { const g = r.body.getReader(), t = tally(); for (;;) { const x = await g.read(); if (x.done) return t.end(); t.add(x.value); if (step) await step() } };
const get = (name, init) => fetch(B + '/s/' + name, init);
const cases = {
  lector: async () => drain(await get('lector')),
  consulta: async () => drain(await get('consulta', { headers: { 'x-mia': '1' } })),
  rango: async () => drain(await get('rango', { headers: { Range: 'bytes=100000-2999999' } })),
  aborta: async () => { const a = new AbortController(); get('otra', { signal: a.signal }).catch(() => {}); return drain(await get('aborta'), async () => a.abort()) },
  cancela: async () => { const o = await get('sobra'); return drain(await get('cancela'), async () => { if (!o.body.locked) await o.body.cancel() }) },
  despacio: async () => drain(await get('despacio'), () => new Promise(go => setTimeout(go, 15))),
  ocupado: async () => drain(await get('ocupado'), async () => { const t = performance.now(); while (performance.now() - t < 10); }),
  suelta: async () => { const r = await get('suelta'), t = tally(); for (;;) { const g = r.body.getReader(), x = await g.read(); g.releaseLock(); if (x.done) return t.end(); t.add(x.value) } },
  dos: async () => { const g = (await get('dos')).body.getReader(), t = tally(); for (;;) { const [a, b] = await Promise.all([g.read(), g.read()]); if (a.done) return t.end(); t.add(a.value); if (b.done) return t.end(); t.add(b.value) } },
  byob: async () => { const g = (await get('byob')).body.getReader({ mode: 'byob' }), t = tally(); let b = new ArrayBuffer(65536); for (;;) { const x = await g.read(new Uint8Array(b)); if (x.done) return t.end(); t.add(x.value); b = x.value.buffer } },
  misma: async () => { const [a, b] = await Promise.all([get('misma').then(r => drain(r)), get('misma').then(r => drain(r))]); return a === b ? a : a + ' != ' + b },
  xhr: () => new Promise((ok, no) => { const x = new XMLHttpRequest(); x.open('GET', B + '/s/xhr'); x.responseType = 'arraybuffer'; x.onload = () => ok(whole(x.response)); x.onerror = () => no('red'); x.send() }),
  cache: async () => { const c = await caches.open('c'), u = B + '/s/cache', r = await get('cache'); r.body; await c.put(u, r); return whole(await (await c.match(u)).arrayBuffer()) },
};
(async () => {
  for (const [name, run] of Object.entries(cases)) {
    try { postMessage(name + ' ' + await run()) } catch (e) { postMessage(name + ' ' + e) }
  }
  postMessage('fin');
})();
"#;

const PAGE: &str = r#"<!doctype html><script>
(async () => {
  const w = new Worker('/w.js');
  await new Promise(go => { w.onmessage = e => { if (e.data === 'fin') go(); else console.log('MED ' + e.data) }; w.onerror = e => { console.log('MED ' + e.message); go() } });
  const claimed = new Promise(done => navigator.serviceWorker.oncontrollerchange = done);
  await navigator.serviceWorker.register('/sw.js');
  await claimed;
  const b = new Uint8Array(await (await fetch('@B@/s/servicio')).arrayBuffer());
  let h = 0;
  for (let i = 0; i < b.length; i++) h = (h * 31 + b[i]) | 0;
  console.log('MED servicio ' + b.length + ' ' + (h >>> 0));
  document.title = 'fin';
})().catch(e => { console.log('MED ' + e); document.title = 'fin' });
</script>"#;

/// Reenvia la respuesta leyendola a trozos en su monton, tambien casi lleno.
const SW: &str = r#"
@FILL@
oninstall = () => skipWaiting();
onactivate = e => e.waitUntil(clients.claim());
onfetch = e => { if (e.request.url.includes('/s/')) e.respondWith(fetch(e.request.url)) };
"#;

#[test]
fn a_body_read_in_pieces_arrives_whole_with_a_nearly_full_heap() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let bind = || TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let (page, other) = (bind(), bind());
    let (a, b) = (page.local_addr().unwrap().port(), other.local_addr().unwrap().port());
    server(page, b);
    server(other, b);
    let dir = std::env::temp_dir().join(format!("sillar-body-chunks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), format!("navegar http://127.0.0.1:{a}/\nesperar_titulo fin 120\nconsola c.txt\nsalir\n")).unwrap();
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
    let (console, log) = (read("c.txt"), read("prueba.log"));
    assert_eq!(code, 0, "{log}");
    let got: Vec<&str> = console.lines().filter_map(|l| l.find("MED ").map(|at| &l[at + 4..])).collect();
    let cases = ["lector", "consulta", "rango", "aborta", "cancela", "despacio", "ocupado", "suelta", "dos", "byob", "misma", "xhr", "cache", "servicio"];
    let expected: Vec<String> = cases.iter().map(|c| format!("{c} {}", sum(if *c == "rango" { PART } else { 0..SIZE }))).collect();
    assert_eq!(got, expected, "{console} {log}");
    let _ = std::fs::remove_dir_all(&dir);
}
