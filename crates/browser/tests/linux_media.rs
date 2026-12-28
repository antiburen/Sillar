//! Linux, medios de extremo a extremo: el navegador en modo de prueba contra el compositor de
//! mentira y un servidor de sonido propio reproduce WebM por `src`, `blob:` y Media Source
//! Extensions, un WAV y Web Audio; busca, cambia de velocidad, pausa y silencia la pestana. Los
//! archivos se hacen aqui (VP8 a mano y VP9 de color liso, silencio de Opus, un tono en PCM).
//!
//! Necesita poder crear espacios de usuario, como `linux_page`; sin `pipewire` se omite.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar_mediahost::private_sound_server::{dump, servers_for};
use sillar_mediaproc::vp8_by_hand::{key_frame, repeat_frame};
use sillar_sys::fake_compositor::Compositor;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(600);

fn el(id: u32, body: &[u8]) -> Vec<u8> {
    let id = id.to_be_bytes();
    let id = &id[id.iter().position(|&b| b != 0).unwrap_or(3)..];
    let size = (body.len() as u64 | 1 << 56).to_be_bytes();
    [id, &size, body].concat()
}

fn uel(id: u32, v: u64) -> Vec<u8> {
    el(id, &v.to_be_bytes())
}

fn block(track: u8, rel: i16, key: bool, data: &[u8]) -> Vec<u8> {
    el(0xA3, &[&[0x80 | track][..], &rel.to_be_bytes(), &[if key { 0x80 } else { 0 }], data].concat())
}

/// Fotogramas clave de VP9 de 64x64 de un solo color (rojo y azul), codificados a partir de una
/// imagen lisa.
const VP9_KEY: [&[u8]; 2] = [
    &[
        0x82, 0x49, 0x83, 0x42, 0x20, 0x03, 0xF0, 0x03, 0xF6, 0x06, 0x38, 0x24, 0x1C, 0x18, 0x42, 0x00, 0x00, 0x30, 0x60, 0x00, 0x00, 0x67, 0x3F, 0xFF, 0xFE,
        0x69, 0x95, 0xFF, 0xFF, 0xFF, 0xFE, 0x99, 0x6B, 0xFF, 0xFF, 0xFF, 0xFF, 0x62, 0x98, 0x1D, 0x44, 0xC0, 0x00,
    ],
    &[
        0x82, 0x49, 0x83, 0x42, 0x20, 0x03, 0xF0, 0x03, 0xF6, 0x06, 0x38, 0x24, 0x1C, 0x18, 0x42, 0x00, 0x00, 0x30, 0x60, 0x00, 0x00, 0x67, 0x3F, 0xFF, 0xFF,
        0x35, 0x33, 0x7F, 0xFF, 0xFF, 0xFF, 0xEC, 0x53, 0x07, 0xFF, 0xFF, 0xFF, 0xE3, 0xA7, 0x51, 0x30,
    ],
];
/// Un fotograma de VP9 que vuelve a mostrar el anterior (`show_existing_frame`).
const VP9_REPEAT: &[u8] = &[0x88];

/// Dos segundos a 10 fps de 64x64 en VP8 o VP9: el primero rojo y el segundo azul, con silencio de
/// Opus. Devuelve el principio (cabecera e informacion) y los clusteres.
fn webm_parts(vp9: bool) -> (Vec<u8>, Vec<u8>) {
    let id: &[u8] = if vp9 { b"V_VP9" } else { b"V_VP8" };
    let video = el(0xAE, &[uel(0xD7, 1), uel(0x83, 1), el(0x86, id), el(0xE0, &[uel(0xB0, 64), uel(0xBA, 64)].concat())].concat());
    let head = b"OpusHead\x01\x02\x00\x00\x80\xbb\x00\x00\x00\x00\x00";
    let audio = el(0xAE, &[uel(0xD7, 2), uel(0x83, 2), el(0x86, b"A_OPUS"), el(0x63A2, head), el(0xE1, &el(0x9F, &[2]))].concat());
    let info = el(0x1549_A966, &el(0x4489, &2000f64.to_be_bytes()));
    let start = [
        el(0x1A45_DFA3, &el(0x4282, b"webm")),
        vec![0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF],
        info,
        el(0x1654_AE6B, &[video, audio].concat()),
    ]
    .concat();
    let mut clusters = Vec::new();
    for (second, color) in [[81u8, 90, 240], [41, 240, 110]].into_iter().enumerate() {
        let mut blocks = uel(0xE7, second as u64 * 1000);
        for i in 0..50i16 {
            if i % 5 == 0 {
                let frame = match (vp9, i == 0) {
                    (false, true) => key_frame(64, 64, color),
                    (false, false) => repeat_frame(64, 64),
                    (true, true) => VP9_KEY[second].to_vec(),
                    (true, false) => VP9_REPEAT.to_vec(),
                };
                blocks.extend(block(1, i * 20, i == 0, &frame));
            }
            blocks.extend(block(2, i * 20, true, &[0xF8, 0xFF, 0xFE]));
        }
        clusters.extend(el(0x1F43_B675, &blocks));
    }
    (start, clusters)
}

/// Un segundo de tono de 440 Hz, PCM mono de 16 bits.
fn tone() -> Vec<u8> {
    let pcm: Vec<u8> = (0..8000).flat_map(|i| (((i as f32 * 440.0 * std::f32::consts::TAU / 8000.0).sin() * 9000.0) as i16).to_le_bytes()).collect();
    let mut fmt = Vec::new();
    for v in [1u16, 1] {
        fmt.extend(v.to_le_bytes());
    }
    fmt.extend(8000u32.to_le_bytes());
    fmt.extend(16_000u32.to_le_bytes());
    fmt.extend([2, 0, 16, 0]);
    let len = |n: usize| (n as u32).to_le_bytes();
    let body = [&b"WAVEfmt "[..], &len(16), &fmt, b"data", &len(pcm.len()), &pcm].concat();
    [&b"RIFF"[..], &len(body.len()), &body].concat()
}

const PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>cargando</title>
<style>body{margin:0}button{position:absolute;left:20px;width:200px;height:60px}video{position:absolute;left:400px;top:20px;width:64px;height:64px}</style>
<button id=empezar style=top:20px>empezar</button><button id=silencio style=top:100px>silencio</button><button id=parar style=top:180px>parar</button>
<video id=v></video><audio id=a></audio>
<script>
const say = (k, x) => fetch('/r?' + k + '=' + encodeURIComponent(x));
const wait = ms => new Promise(ok => setTimeout(ok, ms));
const once = (target, name) => new Promise((ok, bad) => {
  const failed = () => bad(new Error(name + ': ' + (v.error && v.error.code + ' ' + v.error.message)));
  target.addEventListener(name, () => { v.removeEventListener('error', failed); ok(); }, { once: true });
  v.addEventListener('error', failed, { once: true });
});
function color() {
  const c = document.createElement('canvas'); c.width = c.height = 8;
  const x = c.getContext('2d'); x.drawImage(v, 0, 0, 8, 8);
  const [r, g, b] = x.getImageData(4, 4, 1, 1).data;
  return r > 180 && b < 90 ? 'rojo' : b > 180 && r < 90 ? 'azul' : r + ',' + g + ',' + b;
}
async function seek(t) { const done = once(v, 'seeked'); v.currentTime = t; await done; await wait(100); return color(); }
async function play() { const done = once(v, 'ended'); await v.play(); await done; return v.videoWidth + 'x' + v.videoHeight + '_' + v.duration.toFixed(1) + '_' + v.currentTime.toFixed(1) + '_' + color(); }
empezar.onclick = async () => {
  try {
    const types = ['video/webm; codecs="vp9,opus"', 'video/webm; codecs="vp8,vorbis"', 'video/mp4; codecs="avc1.42E01E"', 'audio/mp4; codecs="mp4a.40.2"',
      'audio/mp4; codecs="mp4a.40.5"', 'video/mp4; codecs="hvc1.1.6.L93.B0"', 'audio/mpeg', 'audio/flac', 'audio/wav; codecs="1"'];
    await say('puede', types.map(t => v.canPlayType(t) || 'no').join(','));
    await say('mse', ['video/webm; codecs="vp09.00.10.08,opus"', 'video/webm; codecs="vp8"', 'video/mp4; codecs="avc1.42E01E"', 'audio/mp4; codecs="mp4a.40.2"', 'video/webm; codecs="av01.0.00M.08"'].map(t => MediaSource.isTypeSupported(t)).join(','));
    const info = await navigator.mediaCapabilities.decodingInfo({ type: 'file', video: { contentType: 'video/mp4; codecs="avc1.42E01E"', width: 64, height: 64, bitrate: 1000, framerate: 10 } });
    await say('capacidad', info.supported);
    const can = async (kind, config) => (await kind.isConfigSupported(config)).supported;
    await say('webcodecs', [await can(VideoDecoder, { codec: 'avc1.42E01E' }), await can(AudioDecoder, { codec: 'opus', sampleRate: 48000, numberOfChannels: 2 }),
      await can(AudioDecoder, { codec: 'mp4a.40.5', sampleRate: 44100, numberOfChannels: 2 })].join(','));
    v.src = '/v.webm';
    await say('src', await play());
    await say('busqueda', await seek(0.5) + ',' + await seek(1.5) + ',' + await seek(0.2));
    v.src = URL.createObjectURL(await (await fetch('/n.webm')).blob());
    v.defaultPlaybackRate = v.playbackRate = 4;
    await say('blob', await play());
    v.defaultPlaybackRate = v.playbackRate = 1;
    const ms = new MediaSource();
    const open = once(ms, 'sourceopen');
    v.src = URL.createObjectURL(ms);
    await open;
    const sb = ms.addSourceBuffer('video/webm; codecs="vp9,opus"');
    for (const part of ['/inicio', '/clusteres']) {
      const done = once(sb, 'updateend');
      sb.appendBuffer(await (await fetch(part)).arrayBuffer());
      await done;
    }
    ms.endOfStream();
    await say('mse_play', await play());
    await say('mse_busqueda', await seek(0.5) + ',' + await seek(1.5));
    a.src = '/t.wav'; a.loop = true; await a.play();
    const ac = new AudioContext(), osc = ac.createOscillator(), gain = ac.createGain();
    gain.gain.value = 0.2; osc.connect(gain).connect(ac.destination); osc.start(); await ac.resume();
    await wait(1500);
    await say('webaudio', ac.state + '_' + (ac.currentTime > 0.5));
    document.title = 'sonando';
  } catch (e) { await say('error', e.message || e); document.title = 'sonando'; }
};
silencio.onclick = () => say('silenciada', 1).then(() => document.title = 'mirada');
parar.onclick = async () => {
  a.pause(); const t = a.currentTime; await wait(700);
  await say('pausa', (a.currentTime === t) + '_' + a.paused);
  document.title = 'fin';
};
onload = () => document.title = 'listo';
</script>"#;

/// Los procesos de medios del navegador, aislados vistos desde fuera: filtro, sin privilegios ni
/// capacidades, espacios propios y raiz vacia.
fn isolation(browser: u32) -> Result<usize, String> {
    let mut found = 0;
    for pid in std::fs::read_dir("/proc").map_err(|e| e.to_string())?.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()) {
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else { continue };
        let field = |key: &str| status.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if field("PPid:") != Some(&browser.to_string()) || !command.split(|&b| b == 0).any(|a| a == b"--medios") {
            continue;
        }
        found += 1;
        if field("Seccomp:") != Some("2") || field("NoNewPrivs:") != Some("1") || field("CapEff:") != Some("0000000000000000") {
            return Err(format!("proceso de medios {pid} sin filtro:\n{status}"));
        }
        for space in ["net", "user", "mnt", "pid", "ipc"] {
            let theirs = std::fs::read_link(format!("/proc/{pid}/ns/{space}")).map_err(|e| format!("{space}: {e}"))?;
            if theirs == std::fs::read_link(format!("/proc/self/ns/{space}")).map_err(|e| e.to_string())? {
                return Err(format!("medios {pid} comparte el espacio {space}"));
            }
        }
        // Montajes: ninguno de los del sistema, asi que no hay socket ni archivo que abrir.
        let mounts = std::fs::read_to_string(format!("/proc/{pid}/mountinfo")).map_err(|e| e.to_string())?;
        if mounts.lines().any(|l| l.split(' ').nth(4).is_some_and(|at| at != "/")) {
            return Err(format!("medios {pid} con montajes:\n{mounts}"));
        }
    }
    Ok(found)
}

struct Served {
    browser: u32,
    /// El directorio de ejecucion del servidor de sonido propio.
    runtime: PathBuf,
    /// `clave` y valor de cada `/r?`.
    results: Vec<(String, String)>,
    isolated: Option<Result<usize, String>>,
    /// Los nodos del servidor de sonido mientras sonaba.
    dump: String,
}

fn decode(s: &str) -> String {
    let mut out = Vec::new();
    let mut rest = s.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        let hex = (b == b'%').then(|| tail.get(..2)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b));
        rest = if hex.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(mut s: TcpStream, served: &Mutex<Served>, files: &[(&str, &str, Vec<u8>)]) {
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 && matches!(s.read(&mut byte), Ok(1)) {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let target = head.split(' ').nth(1).unwrap_or_default().to_string();
    let range = head.lines().find_map(|l| l.strip_prefix("Range: bytes=").or_else(|| l.strip_prefix("range: bytes=")));
    let (mut status, mut extra) = ("200 OK", String::new());
    let (kind, mut body): (&str, Vec<u8>) = match files.iter().find(|f| f.0 == target) {
        Some(f) => (f.1, f.2.clone()),
        None => ("text/plain", b"ok".to_vec()),
    };
    if let Some(pair) = target.strip_prefix("/r?").and_then(|q| q.split_once('=')) {
        let mut served = served.lock().unwrap();
        if pair.0 == "webaudio" {
            served.isolated = Some(isolation(served.browser));
        }
        if pair.0 == "webaudio" {
            served.dump = dump(&served.runtime);
        }
        served.results.push((pair.0.to_string(), decode(pair.1)));
    } else if let Some((from, to)) = range.and_then(|r| r.trim().split_once('-')) {
        let total = body.len();
        let from = from.parse::<usize>().unwrap_or(0).min(total);
        let to = to.parse::<usize>().map_or(total, |t| (t + 1).min(total)).max(from);
        (status, extra) = ("206 Partial Content", format!("Content-Range: bytes {from}-{}/{total}\r\n", to.saturating_sub(1)));
        body = body[from..to].to_vec();
    }
    let head =
        format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nAccept-Ranges: bytes\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(&body));
}

/// Suma de la energia entregada a los dispositivos segun un informe de `medios`.
fn delivered(report: &str) -> f64 {
    report.split("energia al dispositivo=").skip(1).filter_map(|r| r.split(',').next()?.parse::<f64>().ok()).sum()
}

/// Lo que dejo una ejecucion del navegador.
struct Run {
    served: Served,
    /// Salida, errores y los informes, para los fallos.
    why: String,
    out: PathBuf,
}

impl Run {
    fn got(&self, key: &str) -> &str {
        self.served.results.iter().find(|r| r.0 == key).map_or("", |r| r.1.as_str())
    }

    fn report(&self, name: &str) -> String {
        std::fs::read_to_string(self.out.join(name)).unwrap_or_default()
    }
}

/// Abre la pagina con el navegador en modo de prueba, con `runtime` como `XDG_RUNTIME_DIR`, y
/// ejecuta `script` hasta que se cierre.
fn browse(name: &str, runtime: &Path, script: &str) -> Run {
    let dir = std::env::temp_dir().join(format!("sillar-linux-medios-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["casa", "salida"] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
    }
    let (vp8_start, vp8_clusters) = webm_parts(false);
    let (start, clusters) = webm_parts(true);
    let files = Arc::new(vec![
        ("/", "text/html", PAGE.as_bytes().to_vec()),
        ("/v.webm", "video/webm", [vp8_start, vp8_clusters].concat()),
        ("/n.webm", "video/webm", [start.clone(), clusters.clone()].concat()),
        ("/inicio", "application/octet-stream", start),
        ("/clusteres", "application/octet-stream", clusters),
        ("/t.wav", "audio/wav", tone()),
    ]);
    let served = Arc::new(Mutex::new(Served { browser: 0, runtime: runtime.to_path_buf(), results: Vec::new(), isolated: None, dump: String::new() }));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    {
        let (served, files) = (served.clone(), files.clone());
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                let (served, files) = (served.clone(), files.clone());
                std::thread::spawn(move || answer(s, &served, &files));
            }
        });
    }
    let out = dir.join("salida");
    std::fs::write(out.join("guion.txt"), script).unwrap();
    let socket = dir.join("wayland-prueba");
    let compositor = Compositor::listen(&socket).unwrap();
    let errors = std::fs::File::create(out.join("errores.txt")).unwrap();
    let arg = |name: &str, path: &Path| format!("--{name}={}", path.display());
    let mut browser = {
        // Con el cerrojo puesto, la primera peticion no se atiende antes de saber de quien es.
        let mut served = served.lock().unwrap();
        // Es el navegador entero, no un proceso suyo: `sandbox::launch` no sirve para arrancarlo.
        #[allow(clippy::disallowed_methods)]
        let child = Command::new(env!("CARGO_BIN_EXE_sillar"))
            .args([arg("perfil", &dir.join("perfil")), arg("prueba", &out.join("guion.txt"))])
            .args(["--tamano=1000x700", "--lang=es"])
            .arg(format!("http://127.0.0.1:{port}/"))
            .env_clear()
            .env("HOME", dir.join("casa"))
            .env("XDG_RUNTIME_DIR", runtime)
            // Que suene en el servidor de ese directorio (en modo de prueba, si no, no suena nada).
            .env("SILLAR_SONIDO_DE_PRUEBA", "1")
            .env("WAYLAND_DISPLAY", &socket)
            .stdin(Stdio::null())
            .stderr(errors)
            .spawn()
            .unwrap();
        served.browser = child.id();
        child
    };
    let end = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = browser.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > end {
            let _ = browser.kill();
            let _ = browser.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let _ = compositor.finish().unwrap();
    let served = std::mem::replace(
        &mut *served.lock().unwrap(),
        Served { browser: 0, runtime: PathBuf::new(), results: Vec::new(), isolated: None, dump: String::new() },
    );
    let run = Run { served, why: String::new(), out };
    let why = format!(
        "{status:?}\n{}\n{}\n{:?}\n{}\n{}\n{}",
        run.report("errores.txt"),
        run.report("prueba.log"),
        run.served.results,
        run.report("sonando.txt"),
        run.report("silencio2.txt"),
        run.report("vuelta2.txt")
    );
    assert_eq!(status.and_then(|s| s.code()), Some(0), "{why}");
    Run { why, ..run }
}

/// Lo que la pagina ve igual con servidor de sonido y sin el.
fn check_page(run: &Run) {
    let why = &run.why;
    assert_eq!(run.got("error"), "", "{why}");
    assert_eq!(run.got("puede"), "probably,probably,no,probably,no,no,probably,probably,probably", "{why}");
    assert_eq!(run.got("mse"), "true,true,false,true,false", "{why}");
    assert_eq!(run.got("capacidad"), "false", "{why}");
    assert_eq!(run.got("webcodecs"), "false,true,false", "{why}");
    for key in ["src", "blob", "mse_play"] {
        assert_eq!(run.got(key), "64x64_2.0_2.0_azul", "{key}: {why}");
    }
    assert_eq!(run.got("busqueda"), "rojo,azul,rojo", "{why}");
    assert_eq!(run.got("mse_busqueda"), "rojo,azul", "{why}");
    // Sin dispositivo, como en Chrome, el contexto corre igual y su reloj avanza.
    assert_eq!(run.got("webaudio"), "running_true", "{why}");
    assert!(matches!(run.served.isolated, Some(Ok(1..))), "{:?}\n{why}", run.served.isolated);
}

fn require_isolation() {
    if let Some(refusal) = sillar_sys::sandbox::refusal() {
        panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
    }
}

#[test]
fn media_plays_with_sound_through_an_isolated_process() {
    require_isolation();
    let Some(servers) = servers_for("linux_media") else { return };
    let script = "esperar_titulo listo 300\nclic 120 138\nesperar_titulo sonando 300\nesperar 300\nmedios sonando.txt\n\
                  silenciar 0\nesperar 500\nmedios silencio.txt\nesperar 700\nmedios silencio2.txt\nclic 120 218\nesperar_titulo mirada 120\n\
                  silenciar 0\nesperar 500\nmedios vuelta.txt\nesperar 700\nmedios vuelta2.txt\nclic 120 298\nesperar_titulo fin 120\ncerrar_ventana\n";
    let run = browse("sonido", &servers.dir.join("run"), script);
    check_page(&run);
    let why = &run.why;
    assert_eq!(run.got("pausa"), "true_true", "{why}");
    // Sonando: la pestana lo dice, el dispositivo esta abierto y llega al servidor, sin ningun
    // flujo de grabacion.
    assert!(run.report("sonando.txt").contains("suena=true silenciada=false") && run.report("sonando.txt").contains("dispositivo abierto=true"), "{why}");
    let playing = &run.served.dump;
    assert!(playing.matches("Stream/Output/Audio").count() >= 2 && !playing.contains("Stream/Input/Audio") && !playing.contains("alsa_"), "{playing}");
    assert!(delivered(&run.report("sonando.txt")) > 0.0, "{why}");
    // Silenciada: al dispositivo no llega nada mas; al volver, otra vez.
    assert!(
        run.report("silencio.txt").contains("silenciada=true") && delivered(&run.report("silencio2.txt")) == delivered(&run.report("silencio.txt")),
        "{why}"
    );
    assert!(run.report("vuelta.txt").contains("silenciada=false") && delivered(&run.report("vuelta2.txt")) > delivered(&run.report("vuelta.txt")), "{why}");
    let _ = std::fs::remove_dir_all(run.out.parent().unwrap());
}

#[test]
fn without_a_sound_server_video_follows_the_clock() {
    require_isolation();
    let empty = std::env::temp_dir().join(format!("sillar-linux-medios-sin-{}", std::process::id()));
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&empty).unwrap();
    let script = "esperar_titulo listo 300\nclic 120 138\nesperar_titulo sonando 300\nesperar 300\nmedios sonando.txt\ncerrar_ventana\n";
    let run = browse("mudo", &empty, script);
    check_page(&run);
    assert!(!run.report("sonando.txt").contains("dispositivo abierto=true"), "{}", run.why);
    let _ = std::fs::remove_dir_all(run.out.parent().unwrap());
    let _ = std::fs::remove_dir_all(empty);
}
