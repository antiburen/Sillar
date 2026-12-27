//! Cambio de zona horaria con el navegador abierto: la pagina, sus marcos (tambien de otro sitio
//! y en blanco), sus workers (dedicados, compartidos, de servicio, de un documento en blanco
//! y los creados despues) y su `AudioWorklet` ven la zona nueva en `Date`, `Intl` y
//! `Temporal`. El navegador entero, con un servidor propio en 127.0.0.1. La zona del equipo no se
//! toca: la orden `zona` del guion hace de Windows y da su aviso.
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

/// Lo que cada contexto dice de su zona.
const REPORT: &str = "function report() { return [new Date(0).getTimezoneOffset(), Intl.DateTimeFormat().resolvedOptions().timeZone, new Date(0).toLocaleTimeString('en-US'), Temporal.Now.timeZoneId()].join(';') }\n";

/// Pregunta a todos sin parar. El titulo es `todos|<lo que dicen>` cuando coinciden y, si no,
/// `dif|` con lo de cada uno.
const PAGE: &str = "<!doctype html><title>espera</title><body><script src=/report.js></script><script>
const names = ['main', 'frame', 'cross', 'blank', 'blankworker', 'worker', 'shared', 'service', 'worklet', 'late', 'lateframe'];
const seen = {};
const frame = src => { const f = document.createElement('iframe'); if (src) f.src = src; document.body.append(f); return f };
const same = frame('/frame.html'), cross = frame('http://localhost:' + location.port + '/frame.html'), blank = frame();
const worker = new Worker('/worker.js');
const blankWorker = new blank.contentWindow.Worker('/worker.js');
const shared = new SharedWorker('/shared.js');
let service = null, node = null, late = null, lateFrame = null, last = '';
addEventListener('message', e => { const [n, v] = e.data; seen[n] = v });
worker.onmessage = e => { seen.worker = e.data[1] };
blankWorker.onmessage = e => { seen.blankworker = e.data[1] };
shared.port.onmessage = e => { seen.shared = e.data };
navigator.serviceWorker.onmessage = e => { seen.service = e.data };
navigator.serviceWorker.register('/service.js').then(() => navigator.serviceWorker.ready).then(r => { service = r.active });
const audio = new OfflineAudioContext(1, 128, 44100);
audio.audioWorklet.addModule('/worklet.js').then(() => { node = new AudioWorkletNode(audio, 'zone'); node.port.onmessage = e => { seen.worklet = e.data } });
setInterval(() => {
  seen.main = report();
  seen.blank = blank.contentWindow.eval('(' + report + ')()');
  if (seen.main !== last) {
    // Lo creado despues de un cambio tambien tiene que ver la zona nueva.
    last = seen.main;
    delete seen.late; delete seen.lateframe;
    if (late) late.terminate();
    if (lateFrame) lateFrame.remove();
    late = new Worker('/worker.js');
    late.onmessage = e => { seen.late = e.data[1] };
    lateFrame = frame('/frame.html?late');
  }
  for (const w of [worker, blankWorker, late]) w.postMessage(0);
  shared.port.postMessage(0);
  if (service) service.postMessage(0);
  if (node) node.port.postMessage(0);
  for (const f of [same, cross, lateFrame]) if (f.contentWindow) f.contentWindow.postMessage(f === lateFrame ? 'lateframe' : f === same ? 'frame' : 'cross', '*');
  const all = names.every(n => seen[n] !== undefined && seen[n] === seen.main);
  document.title = all ? 'todos|' + seen.main : 'dif|' + names.filter(n => seen[n] !== seen.main).map(n => n + '=' + seen[n]).join(',') + '|main=' + seen.main;
}, 200);
</script>";

/// Una pagina sin hilos, que el historial puede guardar entera. `n` delata si se cargo otra vez.
const STILL: &str = "<!doctype html><title>espera</title><script src=/report.js></script><script>
const n = Math.random(); setInterval(() => { document.title = 'q|' + report() + '|' + n }, 100)</script>";
const FRAME: &str = "<!doctype html><script src=/report.js></script><script>onmessage = e => parent.postMessage([e.data, report()], '*')</script>";
const WORKER: &str = "importScripts('/report.js');
onmessage = () => postMessage(['worker', report()]);";
const SHARED: &str = "importScripts('/report.js'); onconnect = e => { const p = e.ports[0]; p.onmessage = () => p.postMessage(report()) };";
const SERVICE: &str = "importScripts('/report.js'); oninstall = () => skipWaiting(); onmessage = e => e.source.postMessage(report());";

/// Servidor en 127.0.0.1; devuelve su puerto.
fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut b = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&b[..n]),
                    }
                }
                let req = String::from_utf8_lossy(&buf);
                let path = req.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/");
                let worklet = format!(
                    "{REPORT}registerProcessor('zone', class extends AudioWorkletProcessor {{ constructor() {{ super(); this.port.onmessage = () => this.port.postMessage(report()) }} process() {{ return true }} }});"
                );
                let (kind, body) = match path {
                    "/" => ("text/html", PAGE),
                    "/still" => ("text/html", STILL),
                    "/other" => ("text/html", "<!doctype html><title>otra</title>"),
                    "/frame.html" => ("text/html", FRAME),
                    "/report.js" => ("text/javascript", REPORT),
                    "/worker.js" => ("text/javascript", WORKER),
                    "/shared.js" => ("text/javascript", SHARED),
                    "/service.js" => ("text/javascript", SERVICE),
                    "/worklet.js" => ("text/javascript", worklet.as_str()),
                    _ => ("text/plain", ""),
                };
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.as_bytes()));
            });
        }
    });
    port
}

#[test]
fn a_time_zone_change_reaches_every_live_context() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server();
    let dir = std::env::temp_dir().join(format!("sillar-zona-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // El 1 de enero de 1970 a las 00:00 UTC: las 9 en Tokio, las 19 del dia anterior en Nueva York.
    let script = format!(
        "navegar http://127.0.0.1:{port}/\nesperar_titulo todos| 90\ntitulo antes.txt\n\
         zona Asia/Tokyo\nquiza esperar_titulo todos|-540;Asia/Tokyo;9:00:00 60\ntitulo tokio.txt\n\
         zona America/New_York\nquiza esperar_titulo todos|300;America/New_York;7:00:00 60\ntitulo york.txt\n\
         navegar http://127.0.0.1:{port}/still\nesperar_titulo q| 60\ntitulo quieta.txt\nnavegar http://127.0.0.1:{port}/other\nesperar_titulo otra 60\n\
         zona Asia/Tokyo\ntecla alt+left\nquiza esperar_titulo q|-540;Asia/Tokyo; 60\ntitulo vuelta.txt\nsalir\n"
    );
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        service_workers: true,
        urls: vec!["about:blank".into()],
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default().trim().to_string();
    let (before, tokyo, york) = (read("antes.txt"), read("tokio.txt"), read("york.txt"));
    let (still, back) = (read("quieta.txt"), read("vuelta.txt"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "antes: {before}");
    assert!(before.starts_with("todos|"), "antes: {before}");
    assert!(tokyo.starts_with("todos|-540;Asia/Tokyo;9:00:00 AM;Asia/Tokyo"), "tras el aviso: {tokyo}");
    assert!(york.starts_with("todos|300;America/New_York;7:00:00 PM;America/New_York"), "tras el segundo aviso: {york}");
    // La guardada en el historial vuelve tal como estaba (no se carga otra vez) y ya en la zona nueva.
    assert!(still.starts_with("q|300;America/New_York;"), "antes de irse: {still}");
    assert!(back.starts_with("q|-540;Asia/Tokyo;"), "al volver: {back}");
    assert_eq!(still.rsplit('|').next(), back.rsplit('|').next(), "la pagina volvio a cargarse");
}
