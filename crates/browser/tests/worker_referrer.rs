//! El referente de lo que piden los workers y los modulos: la URL del script que pide, como en
//! Chrome, y no la del documento. Con el navegador entero y el renderer real en su sandbox.
//! Servidor solo en 127.0.0.1.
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

/// Ruta y `Referer` de una peticion.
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
    let referrer = head.lines().find_map(|l| l.strip_prefix("referer: ").or_else(|| l.strip_prefix("Referer: "))).unwrap_or("").to_string();
    Some((path, referrer))
}

/// Sirve en `host` (bucle local); del `Referer` de su propio origen queda `tag` mas la ruta.
fn server(host: &'static str, tag: &'static str) -> u16 {
    let l = TcpListener::bind((host, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                while let Some((path, referrer)) = read(&mut s) {
                    // Sin el origen, que lleva el puerto.
                    let referrer = referrer.replace(&format!("http://{host}:{port}"), tag);
                    let (headers, body) = answer(&path, &referrer);
                    let status = if headers.contains("Location: ") { "302 Found" } else { "200 OK" };
                    let out = format!("HTTP/1.1 {status}\r\n{headers}Cache-Control: no-store\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

fn answer(path: &str, referrer: &str) -> (String, String) {
    let route = path.split('?').next().unwrap_or(path);
    let js = |body: String| ("Content-Type: text/javascript\r\nAccess-Control-Allow-Origin: *\r\n".to_string(), body);
    match route {
        // Quien lo pide lo lee como texto o lo ejecuta: en los dos casos ve su referente.
        r if r.starts_with("/r/") => js(format!("(globalThis.R ||= []).push(\"{referrer}\");")),
        // El de la peticion de su propio script.
        "/who.js" => js(format!("const script = \"{referrer}\";{WHO}")),
        "/w.js" => js(format!("{TOOLS}{WORKER}")),
        "/policy.js" => {
            let (headers, body) = js(format!("{TOOLS}{POLICY}"));
            (format!("{headers}Referrer-Policy: origin\r\n"), body)
        }
        // Scripts de worker que se redirigen: el referente es la URL a la que llegan.
        "/moved.js" => ("Location: /w.js?moved\r\n".into(), String::new()),
        "/moved-module.js" => ("Location: /m.js?moved\r\n".into(), String::new()),
        "/w2.js" => js(OTHER_WORKER.into()),
        "/other" => ("Content-Type: text/html; charset=utf-8\r\n".into(), OTHER.into()),
        "/blob-body.js" => js(format!("{TOOLS}{BLOB}")),
        "/m.js" => js(format!("{TOOLS}{MODULE}")),
        "/m2.js" | "/p2.js" => js("import '/r/deep';".into()),
        "/p1.js" => js("import '/p2.js'; await import('/r/dynamic');".into()),
        "/page" => ("Content-Type: text/html; charset=utf-8\r\n".into(), PAGE.into()),
        "/quiet" => ("Content-Type: text/html; charset=utf-8\r\nReferrer-Policy: no-referrer\r\n".into(), QUIET.into()),
        _ => ("Content-Type: text/plain\r\n".into(), String::new()),
    }
}

const WHO: &str = r#"
onmessage = async () => postMessage([script, (await (await fetch('/r/n')).text()).split('"')[1]]);
"#;

const TOOLS: &str = r#"
const base = self.BASE || '';
const text = async (url, o) => (await (await fetch(base + url, o)).text()).split('"')[1];
const xhr = url => { const x = new XMLHttpRequest(); x.open('GET', base + url, false); x.send(); return x.responseText.split('"')[1]; };
const imported = url => { importScripts(base + url); return self.R.pop(); };
const ask = w => new Promise((done, no) => { w.onmessage = e => done(e.data); w.onerror = no; w.postMessage(0); });
"#;

const WORKER: &str = r#"
const run = async () => {
  const out = [await text('/r/f'), xhr('/r/x'), imported('/r/i'), '[' + await text('/r/none', {referrer: ''}) + ']', await text('/r/origin', {referrerPolicy: 'origin'})];
  await import('/r/d');
  out.push(self.R.pop());
  return out.join(' ');
};
onmessage = async () => postMessage(await run());
onconnect = e => { const port = e.ports[0]; port.onmessage = async () => port.postMessage([await text('/r/f'), imported('/r/i')].join(' ')); };
"#;

const POLICY: &str = r#"
onmessage = async () => postMessage([await text('/r/f'), xhr('/r/x'), imported('/r/i')].join(' '));
"#;

const BLOB: &str = r#"
onmessage = async () => postMessage(['[' + await text('/r/f') + ']', '[' + xhr('/r/x') + ']', '[' + imported('/r/i') + ']'].join(' '));
"#;

const MODULE: &str = r#"
import '/m2.js';
import '/r/static';
const at_start = self.R.join(' ');
onmessage = async () => { await import('/r/d'); postMessage([at_start, self.R.pop(), await text('/r/f')].join(' ')); };
"#;

const PAGE: &str = r#"<script type=module>
import '/p1.js';
const ask = w => new Promise((done, no) => { w.onmessage = e => done(e.data); w.onerror = () => no('error'); w.postMessage(0); });
const out = ['page=' + self.R.join(' ')];
const say = (k, v) => out.push(k + '=' + v);
try {
  say('classic', await ask(new Worker('/w.js?q=1#h')));
  say('moved', await ask(new Worker('/moved.js')));
  say('moved-module', await ask(new Worker('/moved-module.js', {type: 'module'})));
  say('policy', await ask(new Worker('/policy.js')));
  say('module', await ask(new Worker('/m.js', {type: 'module'})));
  const boot = "self.BASE='" + location.origin + "';importScripts(BASE+'/blob-body.js')";
  say('blob', await ask(new Worker(URL.createObjectURL(new Blob([boot])))));
  say('data', await ask(new Worker('data:text/javascript,' + encodeURIComponent(boot))));
  const shared = new SharedWorker('/w.js?q=2');
  say('shared', await new Promise(done => { shared.port.onmessage = e => done(e.data); shared.port.postMessage(0); }));
  const frame = document.body.appendChild(document.createElement('iframe'));
  say('blank', (await ask(new frame.contentWindow.Worker(location.origin + '/who.js'))).map(r => '[' + r + ']').join(' '));
  say('doc', (await (await fetch('/r/f')).text()).split('"')[1]);
} catch (e) { say('error', e); }
document.title = 'fin;' + out.join(';');
</script>"#;

/// Un documento que no quiere dar su URL: lo que piden sus scripts tampoco la lleva, y sus
/// workers siguen con la politica de la respuesta de su script.
const QUIET: &str = r#"<script>
const read = async r => (await r.text()).split('"')[1];
const xhr = sync => new Promise(done => {
  const x = new XMLHttpRequest();
  x.open('GET', '/r/x', !sync);
  x.onload = () => done(x.responseText.split('"')[1]);
  x.send();
  if (sync) done(x.responseText.split('"')[1]);
});
(async () => {
  const out = [];
  const say = v => out.push('[' + v + ']');
  say(await read(await fetch('/r/f')));
  say(await xhr(false));
  say(await xhr(true));
  await import('/r/d');
  say(self.R.pop());
  const w = new Worker('/who.js');
  const both = await new Promise(done => { w.onmessage = e => done(e.data); w.postMessage(0); });
  both.forEach(say);
  const meta = document.createElement('meta');
  [meta.name, meta.content] = ['referrer', 'origin'];
  document.head.append(meta);
  say(await read(await fetch('/r/f')));
  say(await xhr(true));
  document.title = 'quiet;' + out.join(';');
})().catch(e => { document.title = 'quiet;' + e; });
</script>"#;

/// Un documento de otro origen intenta nombrar como referente una URL del primero, desde el y
/// desde su worker: queda el suyo.
const OTHER: &str = r#"<script>
const theirs = 'http://127.0.0.1:' + new URLSearchParams(location.search).get('one') + '/private';
(async () => {
  const w = new Worker('/w2.js');
  const got = await new Promise((done, no) => { w.onmessage = e => done(e.data); w.onerror = () => no('error'); w.postMessage(theirs); });
  const own = (await (await fetch('/r/named', {referrer: theirs})).text()).split('"')[1];
  document.title = 'other;' + got + ';' + own.split('?')[0];
})().catch(e => { document.title = 'other;' + e; });
</script>"#;

const OTHER_WORKER: &str = r#"
const read = async (url, o) => (await (await fetch(url, o)).text()).split('"')[1];
onmessage = async e => postMessage([await read('/r/f'), await read('/r/named', {referrer: e.data})].join(' '));
"#;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sillar-worker-referrer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn what_a_worker_asks_for_carries_its_own_referrer() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (port, other) = (server("127.0.0.1", ""), server("127.0.0.2", "two:"));
    let visit = |path: &str, title: &str| format!("navegar http://127.0.0.1:{port}{path}\nesperar_titulo {title} 120\ntitulo titulos.txt\n");
    let script = [visit("/page", "fin"), visit("/quiet", "quiet")].concat();
    let script = format!("{script}navegar http://127.0.0.2:{other}/other?one={port}\nesperar_titulo other 120\ntitulo titulos.txt\nsalir\n");
    let dir = folder();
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
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (titles, log) = (read("titulos.txt"), read("prueba.log"));
    assert_eq!(code, 0, "{log}");
    let _ = std::fs::remove_dir_all(&dir);
    let lines: Vec<Vec<&str>> = titles.lines().map(|t| t.split(';').skip(1).collect()).collect();
    let got = lines.first().map(Vec::as_slice).unwrap_or_default();
    let expected = [
        // Lo que importa un modulo lleva su URL.
        "page=/p2.js /p1.js",
        "classic=/w.js?q=1 /w.js?q=1 /w.js?q=1 [] / /w.js?q=1",
        "moved=/w.js?moved /w.js?moved /w.js?moved [] / /w.js?moved",
        "moved-module=/m2.js /m.js?moved /m.js?moved /m.js?moved",
        "policy=/ / /",
        "module=/m2.js /m.js /m.js /m.js",
        "blob=[] [] []",
        "data=[] [] []",
        "shared=/w.js?q=2 /w.js?q=2",
        "blank=[] [/who.js]",
        "doc=/page",
    ];
    assert_eq!(got, expected, "{titles} {log}");
    let quiet = ["[]", "[]", "[]", "[]", "[]", "[/who.js]", "[/]", "[/]"];
    assert_eq!(lines.get(1).map(Vec::as_slice).unwrap_or_default(), quiet, "{titles} {log}");
    let other_origin = ["two:/w2.js two:/w2.js", "two:/other"];
    assert_eq!(lines.get(2).map(Vec::as_slice).unwrap_or_default(), other_origin, "{titles} {log}");
}
