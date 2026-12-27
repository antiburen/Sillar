//! `VideoDecoder` con el navegador entero: el renderer y el proceso de medios reales en sus
//! sandbox, y H.264 escrito a mano (imagenes de un solo tono, para saber cual sale). Se mira que
//! sale cada fotograma en su orden, y que una pagina que no los puede guardar frena a su
//! decodificador y no al video que se reproduce a la vez, y que el renderer devuelve cada seccion
//! de huecos que deja de mapear. Servidor solo en 127.0.0.1; el sonido no hace falta.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar::host::fonts::FontShare;
use sillar::host::media::MediaConfig;
use sillar::host::{HostConfig, NetContext, PageEvent, PageOptions, Processes, SiteKey};
use sillar::storage::LocalStorage;
use sillar_mediaproc::h264_by_hand as by_hand;
use sillar_net::{Client, Config, Request};
use sillar_sys::media::{MediaWriter, TICKS_PER_SECOND};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Sirve `clip` en `/v.mp4` (entero: no hay rangos) y `page` en lo demas. En el marco de otro
/// sitio (`/marco`), la misma pagina hace de marco.
fn server(page: String, clip: Vec<u8>) -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let (page, clip) = (page.clone(), clip.clone());
            std::thread::spawn(move || {
                while let Some(head) = read_head(&mut s) {
                    let (ty, body) = if head.starts_with("GET /v.mp4") { ("video/mp4", &clip[..]) } else { ("text/html; charset=utf-8", page.as_bytes()) };
                    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: {ty}\r\nContent-Length: {}\r\n\r\n", body.len());
                    if s.write_all(out.as_bytes()).and_then(|_| s.write_all(body)).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// Un MP4 H.264 de ocho segundos.
fn clip(tag: &str) -> Vec<u8> {
    let (w, h, fps) = (160u32, 120u32, 30u32);
    let dir = std::env::temp_dir().join(format!("sillar-decodificador-clip-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v.mp4");
    let mut out = MediaWriter::create(&path).unwrap();
    let v = out.add_h264(w, h, fps, 300_000).unwrap();
    let dur = TICKS_PER_SECOND / i64::from(fps);
    for f in 0..fps * 8 {
        let mut frame = vec![(f % 200) as u8 + 20; (w * h) as usize];
        frame.resize((w * h * 3 / 2) as usize, 128);
        out.write(v, &frame, i64::from(f) * dur, dur).unwrap();
    }
    out.finish().unwrap();
    let d = std::fs::read(&path).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    d
}

/// Orden de presentacion de una piramide de B: el puesto de cada trozo, en orden de envio.
const ORDER: [u32; 9] = [0, 4, 2, 1, 3, 8, 6, 5, 7];
/// En macrobloques: 128x96.
const MB: (u32, u32) = (8, 6);

fn js_bytes(b: &[u8]) -> String {
    format!("Uint8Array.from(atob('{}'), c => c.charCodeAt(0))", base64(b))
}

fn base64(data: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { char::from(A[(n >> (18 - 6 * i) & 63) as usize]) } else { '=' });
        }
    }
    out
}

/// Los trozos en los dos formatos y las ayudas de la pagina.
fn prelude() -> String {
    let list = |chunks: Vec<(bool, Vec<u8>)>| {
        let items: Vec<String> = chunks.iter().zip(ORDER).map(|((key, data), at)| format!("[{key}, {}, {}]", at * 1000, js_bytes(data))).collect();
        format!("[{}]", items.join(","))
    };
    let slices = by_hand::pictures(MB.0, MB.1, &ORDER);
    let avcc: Vec<(bool, Vec<u8>)> = slices.iter().enumerate().map(|(i, s)| (i == 0, by_hand::with_length(s))).collect();
    format!(
        r#"<!doctype html><title>cargando</title><script>
const annexb = {annexb};
const avccChunks = {avcc_chunks};
const description = {description};
const config = {{ codec: 'avc1.4d001e', codedWidth: 128, codedHeight: 96 }};
const chunk = ([key, timestamp, data]) => new EncodedVideoChunk({{ type: key ? 'key' : 'delta', timestamp, data }});
// Lo que sale: marca y tono de la esquina.
async function shown(frame) {{
  const data = new Uint8Array(frame.allocationSize());
  await frame.copyTo(data);
  return [frame.timestamp, data[0], frame.displayWidth, frame.displayHeight, frame.format].join(':');
}}
// El que corresponde a cada puesto de presentacion.
const want = [...Array(9).keys()].map(at => [at * 1000, 32 + 18 * at, 128, 96, 'NV12'].join(':')).join();
const eq = (a, b, what) => {{ if (a !== b) throw new Error(what + ': ' + a + ' != ' + b); }};
const run = flow => flow().then(() => document.title = 'bien', e => document.title = 'mal ' + e.name + ' ' + e.message);
</script>"#,
        annexb = list(by_hand::chunks(MB.0, MB.1, &ORDER)),
        avcc_chunks = list(avcc),
        description = js_bytes(&by_hand::avcc(MB.0, MB.1)),
    )
}

/// Ejecuta el navegador en la pagina hasta que ponga su titulo, y lo devuelve.
fn run(tag: &str, page: String) -> (String, String) {
    let port = server(page, clip(tag));
    let dir = std::env::temp_dir().join(format!("sillar-decodificador-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let script = format!("navegar http://127.0.0.1:{port}/\nquiza esperar_titulo bien 180\ntitulo titulos.txt\nconsola consola.txt\nsalir\n");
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
    let title = std::fs::read_to_string(dir.join("titulos.txt")).unwrap_or_default().trim().to_string();
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).unwrap_or_default();
    let log = format!("{}\n{}", read("consola.txt"), read("prueba.log"));
    let _ = std::fs::remove_dir_all(&dir);
    (title, log)
}

const ORDERED: &str = r#"<script>
run(async () => {
  for (const [name, list, extra] of [['annexb', annexb, {}], ['avcc', avccChunks, { description }]]) {
    eq((await VideoDecoder.isConfigSupported({ ...config, ...extra })).supported, true, 'admitido');
    const out = [];
    let failed;
    const d = new VideoDecoder({ output: f => { out.push(shown(f).finally(() => f.close())); }, error: e => failed = e });
    d.configure({ ...config, ...extra });
    // Dos veces: tras un `flush` se sigue con el mismo, desde una clave.
    for (const round of [1, 2]) {
      for (const c of list) d.decode(chunk(c));
      await d.flush();
      eq((await Promise.all(out.splice(0))).join(), want, name + ' ' + round);
    }
    // A medias: `reset` corta, y lo de antes no sale.
    for (const c of list) d.decode(chunk(c));
    d.reset();
    d.configure({ ...config, ...extra });
    for (const c of list) d.decode(chunk(c));
    await d.flush();
    eq((await Promise.all(out.splice(0))).join(), want, name + ' tras reset');
    eq(failed, undefined, name + ' error');
    d.close();
  }
  // Un flujo que no lo es: error, y el siguiente decodificador va bien.
  const bad = await new Promise(resolve => {
    const d = new VideoDecoder({ output: f => f.close(), error: resolve });
    d.configure({ ...config, description });
    d.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data: new Uint8Array([0, 0, 0, 0]) }));
    d.flush().catch(() => {});
  });
  eq(bad.name, 'EncodingError', 'flujo roto');
  // Varios a la vez, cada uno lo suyo.
  const all = [0, 1, 2].map(async () => {
    const out = [];
    const d = new VideoDecoder({ output: f => { out.push(shown(f).finally(() => f.close())); }, error: e => { throw e; } });
    d.configure(config);
    for (const c of annexb) d.decode(chunk(c));
    await d.flush();
    d.close();
    return (await Promise.all(out)).join();
  });
  for (const got of await Promise.all(all)) eq(got, want, 'varios');
});
</script>"#;

/// La pagina llena su memoria de medios antes de decodificar: no cabe ni un fotograma.
const FULL: &str = r#"<video muted></video><script>
run(async () => {
  const chunks = annexb.map(chunk);
  const video = document.querySelector('video');
  video.src = '/v.mp4';
  await video.play();
  const big = [];
  for (let side = 4096; side >= 8; side /= 2) {
    const data = new Uint8Array(side * side * 4);
    for (;;) {
      try { big.push(new VideoFrame(data, { format: 'RGBA', codedWidth: side, codedHeight: side, timestamp: 0 })); }
      catch (e) { eq(e.name, 'QuotaExceededError', 'lleno'); break; }
    }
  }
  const out = [];
  const d = new VideoDecoder({ output: f => { out.push(shown(f).finally(() => f.close())); }, error: e => { throw e; } });
  d.configure(config);
  for (const c of chunks) d.decode(c);
  const flushed = d.flush();
  // El video, en el mismo proceso de medios, sigue: se le ve avanzar un segundo y medio.
  const from = video.currentTime;
  while (video.currentTime < from + 1.5) await new Promise(r => video.addEventListener('timeupdate', r, { once: true }));
  eq(out.length, 0, 'sin memoria no sale nada');
  for (const f of big) f.close();
  await flushed;
  eq((await Promise.all(out)).join(), want, 'al liberar');
  d.close();
});
</script>"#;

/// En un worker dedicado, con el mismo proceso de medios, y a la vez que la ventana.
const WORKER: &str = r#"<script>
const inside = `onmessage = async ({ data: { config, list } }) => {
  const out = [];
  const d = new VideoDecoder({ output: f => out.push(f), error: e => postMessage(String(e)) });
  d.configure(config);
  for (const [key, timestamp, data] of list) d.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp, data }));
  await d.flush();
  const got = [];
  for (const f of out) {
    const data = new Uint8Array(f.allocationSize());
    await f.copyTo(data);
    got.push([f.timestamp, data[0], f.displayWidth, f.displayHeight, f.format].join(':'));
    f.close();
  }
  postMessage(got.join());
};`;
run(async () => {
  const worker = new Worker(URL.createObjectURL(new Blob([inside], { type: 'text/javascript' })));
  for (const [list, extra] of [[annexb, {}], [avccChunks, { description }]]) {
    const there = new Promise(done => worker.onmessage = e => done(e.data));
    worker.postMessage({ config: { ...config, ...extra }, list });
    const out = [];
    const d = new VideoDecoder({ output: f => { out.push(shown(f).finally(() => f.close())); }, error: e => { throw e; } });
    d.configure(config);
    for (const c of annexb) d.decode(chunk(c));
    await d.flush();
    d.close();
    eq(await there, want, 'en el worker');
    eq((await Promise.all(out)).join(), want, 'en la ventana');
  }
});
</script>"#;

#[test]
fn a_dedicated_worker_decodes_with_the_real_decoder() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (title, log) = run("worker", format!("{}{WORKER}", prelude()));
    assert_eq!(title, "bien", "{log}");
}

#[test]
fn frames_come_out_in_presentation_order_from_the_real_decoder() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (title, log) = run("orden", format!("{}{ORDERED}", prelude()));
    assert_eq!(title, "bien", "{log}");
}

/// Dos marcos de otro sitio con un worker cada uno. El tope de decodificadores de la pestana es 32
/// y el de un documento 16: con 16 arriba y 16 en el worker de un marco, el worker del otro marco no
/// puede abrir ninguno mas. Las cuentas de un worker son las de la pestana de arriba.
const FRAMES: &str = r#"<script>
const inside = `onmessage = async ({ data: { config, chunk, many } }) => {
  let open = 0, last = '';
  for (let i = 0; i < many; i++) {
    const d = new VideoDecoder({ output: f => f.close(), error: e => last = e.name });
    d.configure(config);
    d.decode(new EncodedVideoChunk({ type: 'key', timestamp: 0, data: chunk }));
    try { await d.flush(); open++; } catch (e) { last = e.name; }
  }
  postMessage(open + ' ' + last);
};`;
const first = () => ({ config, chunk: annexb[0][2] });
const inWorker = many => new Promise(done => {
  const worker = self.kept = new Worker(URL.createObjectURL(new Blob([inside], { type: 'text/javascript' })));
  worker.onmessage = e => done(e.data);
  worker.postMessage({ ...first(), many });
});
if (location.hash) {
  onmessage = async e => parent.postMessage(await inWorker(e.data), '*');
  parent.postMessage('listo', '*');
} else run(async () => {
  const frames = [];
  const next = () => new Promise(done => onmessage = e => done(e.data));
  for (const n of [1, 2]) {
    const frame = document.createElement('iframe');
    const ready = next();
    frame.src = 'http://localhost:' + location.port + '/#' + n;
    (document.body || document.documentElement).append(frame);
    eq(await ready, 'listo', 'marco');
    frames.push(frame);
  }
  const ask = (frame, many) => { const answer = next(); frame.contentWindow.postMessage(many, '*'); return answer; };
  // Arriba, dieciseis que se quedan abiertos.
  const top = [];
  for (let i = 0; i < 16; i++) {
    const d = new VideoDecoder({ output: f => f.close(), error: e => { throw e; } });
    d.configure(config);
    d.decode(chunk(annexb[0]));
    await d.flush();
    top.push(d);
  }
  eq(await ask(frames[0], 16), '16 ', 'el worker del primer marco');
  eq(await ask(frames[1], 1), '0 QuotaExceededError', 'el worker del segundo marco');
  // Lo que se cierra arriba deja sitio abajo (el vaciado de otro dice que el cierre ya llego).
  top.pop().close();
  top[0].decode(chunk(annexb[0]));
  await top[0].flush();
  eq(await ask(frames[1], 1), '1 ', 'con sitio');
});
</script>"#;

#[test]
fn a_worker_in_a_frame_of_another_site_counts_for_its_tab() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (title, log) = run("marcos", format!("{}{FRAMES}", prelude()));
    assert_eq!(title, "bien", "{log}");
}

#[test]
fn a_page_without_room_for_frames_stops_its_decoder_and_not_its_video() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (title, log) = run("lleno", format!("{}{FULL}", prelude()));
    assert_eq!(title, "bien", "{log}");
}

/// Los pasos de una pagina que decodifica una imagen y espera a que la prueba le cambie el ancho.
const STEPS: &str = r#"<script>
const width = w => new Promise(done => {
  const t = setInterval(() => { if (innerWidth === w) { clearInterval(t); done(); } }, 10);
});
const one = async () => {
  const d = new VideoDecoder({ output: f => f.close(), error: e => console.log(String(e)) });
  d.configure(config);
  d.decode(chunk(annexb[0]));
  await d.flush();
  return d;
};
</script>"#;

/// El renderer de verdad dice al navegador que deja de mapear cada seccion: al cerrar, al irse el
/// documento y al cerrarse la pagina. Si no, cada decodificador gastaria una nueva.
#[test]
fn the_real_renderer_gives_back_every_section() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let first = format!(
        "{}{STEPS}<script>one().then(d => {{ d.close(); console.log('uno'); }}).then(() => width(701)).then(one).then(() => console.log('dos'));</script>",
        prelude()
    );
    let second = format!("{}{STEPS}<script>width(702).then(one).then(() => console.log('tres'));</script>", prelude());
    let mut cfg = HostConfig {
        launch_args: args("engine_child_entry"),
        media: MediaConfig { null_audio: true, launch_args: Some(args("media_child_entry")), ..MediaConfig::default() },
        freeze_timeout: Duration::from_secs(120),
        hang_timeout: Duration::from_secs(120),
        ..HostConfig::default()
    };
    cfg.gpu.launch_args = Some(args("gpu_child_entry"));
    let mut p = Processes::new(cfg, Arc::new(FontShare::system()), Arc::new(|| {}));
    let client = Client::new(Config::default()).unwrap();
    client.allow_http("127.0.0.1");
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: false };
    let url = Url::parse(&format!("http://127.0.0.1:{}/", server(String::new(), Vec::new()))).unwrap();
    let (head, _, _) = net.client.fetch(Request::navigate(url)).collect().unwrap();
    let load = |p: &mut Processes, page, body: &str, navigation| {
        let doc = p.load_document(page, &head, String::new(), navigation).unwrap();
        assert!(p.document_data(page, doc, body.as_bytes()));
        p.document_end(page, doc, None);
    };
    let options = || PageOptions { key: SiteKey::for_url(&head.url, false), net: net.clone(), width: 640, height: 400, scale: 1.0, zoom: 1.0, visible: true };
    let page = p.create_page(options()).unwrap();
    load(&mut p, page, &first, 1);
    // Otra del mismo sitio, que mantiene el renderer cuando se cierre la primera.
    let other = p.create_page(options()).unwrap();
    load(&mut p, other, "<!doctype html><title>x</title>", 1);
    let wait = |p: &mut Processes, what: &str, said: &str, free: usize| {
        // El plazo solo corta un cuelgue.
        let end = Instant::now() + Duration::from_secs(120);
        let mut events = Vec::<PageEvent>::new();
        loop {
            let u = p.media.codec_pool();
            if (said.is_empty() || p.console(page).iter().any(|l| l.contains(said))) && (u.sections, u.free) == (1, free) {
                return;
            }
            assert!(Instant::now() < end, "{what}: {u:?} {:?} {events:?}", p.console(page));
            p.wait(Duration::from_millis(20));
            p.poll(&mut events);
        }
    };
    wait(&mut p, "cerrado", "uno", 1);
    p.resize(page, 701, 400, 1.0);
    wait(&mut p, "el segundo usa la misma", "dos", 0);
    load(&mut p, page, &second, 2);
    wait(&mut p, "al irse el documento", "", 1);
    p.resize(page, 702, 400, 1.0);
    wait(&mut p, "en el documento nuevo", "tres", 0);
    p.close_page(page);
    let end = Instant::now() + Duration::from_secs(120);
    let mut events = Vec::new();
    while p.media.codec_pool().free != 1 {
        assert!(Instant::now() < end, "al cerrar la pagina: {:?}", p.media.codec_pool());
        p.wait(Duration::from_millis(20));
        p.poll(&mut events);
    }
    assert_eq!(p.media.codec_pool().sections, 1);
}
