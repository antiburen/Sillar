//! `FileSystemObserver` de principio a fin, con la aplicacion en modo de prueba y paginas de
//! 127.0.0.1: sobre el sistema de archivos del origen (en una ventana y en un worker) y sobre una
//! carpeta «elegida» (`elegir`, sin dialogo del sistema) que cambia por fuera del navegador.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};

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

/// Mete en la carpeta observada, de una vez, una subcarpeta `name` con `files` archivos.
fn bring(dir: &Path, name: &str, files: usize) {
    let ready = dir.join("preparado");
    std::fs::create_dir_all(&ready).unwrap();
    for i in 0..files {
        std::fs::write(ready.join(format!("{i:05}")), "").unwrap();
    }
    std::fs::rename(ready, dir.join("carpeta").join(name)).unwrap();
}

/// Lo que «otro programa» hace en el disco cuando la pagina lo pide.
fn touch(dir: &Path, what: &str) {
    let folder = dir.join("carpeta");
    match what {
        "crear" => std::fs::write(folder.join("nuevo.txt"), "uno").unwrap(),
        "cambiar" => std::fs::write(folder.join("nuevo.txt"), "uno y dos").unwrap(),
        "renombrar" => std::fs::rename(folder.join("nuevo.txt"), folder.join("otro.txt")).unwrap(),
        "borrar" => std::fs::remove_file(folder.join("otro.txt")).unwrap(),
        // Fuera de la carpeta, con el mismo nombre que lo observado antes.
        "fuera" => std::fs::write(dir.join("otro.txt"), "x").unwrap(),
        // Aparecen de golpe, ya llenas: mas avisos de los que caben en uno, y mas entradas de las que
        // se observan.
        "inundar" => bring(dir, "inundacion", 1001),
        "llenar" => bring(dir, "muchos", 5001),
        "vaciar" => {
            std::fs::remove_dir_all(folder.join("inundacion")).unwrap();
            std::fs::remove_dir_all(folder.join("muchos")).unwrap();
        }
        "quitar" => std::fs::remove_dir_all(&folder).unwrap(),
        _ => {}
    }
}

fn serve(mut s: TcpStream, dir: PathBuf) -> Option<()> {
    let mut buf = Vec::new();
    let mut b = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut b).ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&b[..n]);
    }
    let path = String::from_utf8_lossy(&buf).split(' ').nth(1).unwrap_or("/").to_string();
    let (kind, body) = match path.strip_prefix("/tocar/") {
        Some(what) => {
            touch(&dir, what);
            ("text/plain", "")
        }
        None if path == "/w.js" => ("text/javascript", WORKER),
        None if path == "/fondo" => ("text/html; charset=utf-8", BACKGROUND),
        None if path == "/delante" => ("text/html; charset=utf-8", FRONT),
        None => ("text/html; charset=utf-8", PAGE),
    };
    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(out.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).ok()
}

fn server(dir: PathBuf) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let dir = dir.clone();
            std::thread::spawn(move || serve(s, dir));
        }
    });
    port
}

/// Comun a la ventana y al worker: lo observado se apunta como texto en `got`.
const WORKER: &str = r#"
const sleep = ms => new Promise(r => setTimeout(r, ms));
onmessage = async () => {
  try {
    const root = await (await navigator.storage.getDirectory()).getDirectoryHandle('obrero', { create: true });
    const got = [];
    const observer = new FileSystemObserver(records => got.push(...records.map(r => r.type + ' ' + r.relativePathComponents.join('/'))));
    await observer.observe(root);
    await root.getFileHandle('w.txt', { create: true });
    for (let i = 0; i < 80 && !got.length; i++) await sleep(100);
    postMessage(got);
  } catch (e) { postMessage([e.name + ': ' + e.message]); }
};
"#;

/// Observa y, ya oculta, cambia algo: no se entera hasta que vuelve.
const BACKGROUND: &str = r#"<!DOCTYPE html><title>inicio</title><script>
const sleep = ms => new Promise(r => setTimeout(r, ms));
const check = (ok, name, got) => console.log((ok ? 'bien ' : 'FALLO ') + name + ' ' + got);
(async () => {
  const root = await navigator.storage.getDirectory();
  const got = [];
  await new FileSystemObserver(records => got.push(...records.map(r => r.type))).observe(root);
  document.title = 'listo';
  while (!document.hidden) await sleep(100);
  await root.getFileHandle('a.txt', { create: true });
  await sleep(3000);
  check(document.hidden && !got.length, 'oculta', got);
  const channel = new BroadcastChannel('fondo');
  while (document.hidden) { channel.postMessage(1); await sleep(100); }
  for (let i = 0; i < 80 && !got.length; i++) await sleep(100);
  check(got.join() === 'appeared', 'al volver', got);
  document.title = 'fin';
})().catch(e => console.log('FALLO ' + e.name + ': ' + e.message));
</script>"#;

const FRONT: &str = "<!DOCTYPE html><title>delante</title><script>new BroadcastChannel('fondo').onmessage = () => document.title = 'visto';</script>";

const PAGE: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>inicio</title>
<style>body{margin:0;width:100vw;height:100vh}</style><body>
<script>
const check = (name, got, want) => console.log((JSON.stringify(got) === JSON.stringify(want) ? 'bien ' : 'FALLO ') + name + ' ' + JSON.stringify(got));
const sleep = ms => new Promise(r => setTimeout(r, ms));
const failed = async f => { try { await f(); return 'sin error'; } catch (e) { return e.name; } };
let got = [], last = null;
const say = r => r.type + ' ' + r.relativePathComponents.join('/') + (r.relativePathMovedFrom ? ' <- ' + r.relativePathMovedFrom.join('/') : '')
  + (r.changedHandle ? ' ' + r.changedHandle.kind + ' ' + r.changedHandle.name : '');
const observer = new FileSystemObserver(function (records, o) {
  last = { self: this === observer && o === observer, root: records[0].root, records };
  got.push(...records.map(say));
});
// Hasta que haya `n` avisos (ordenados: el orden dentro de una mirada no importa).
const until = async n => {
  for (let i = 0; i < 80 && got.length < n; i++) await sleep(100);
  const out = got.sort();
  got = [];
  return out;
};
// Pasan dos miradas y media sin nada mas.
const quiet = async () => { await sleep(2500); const out = got; got = []; return out; };
const write = async (handle, text) => { const w = await handle.createWritable(); await w.write(text); await w.close(); };

(async () => {
  // Orden de miembros y descriptores de una interfaz (Web IDL).
  const proto = FileSystemObserver.prototype;
  const shape = (o, k) => { const d = Object.getOwnPropertyDescriptor(o, k); return [d.writable, d.enumerable, d.configurable].map(Number).join(''); };
  check('interfaz', [typeof FileSystemObserver, FileSystemObserver.length, Object.getOwnPropertyNames(proto).join(), Object.prototype.toString.call(Object.create(proto))],
    ['function', 1, 'observe,unobserve,disconnect,constructor', '[object FileSystemObserver]']);
  check('descriptores', [shape(window, 'FileSystemObserver'), shape(proto, 'observe'), shape(proto, 'disconnect'), proto.observe.length, proto.unobserve.length],
    ['101', '111', '111', 1, 1]);
  check('sin funcion', await failed(async () => new FileSystemObserver(1)), 'TypeError');
  check('no es manejador', await failed(() => observer.observe({})), 'TypeError');
  const root = await (await navigator.storage.getDirectory()).getDirectoryHandle('raiz', { create: true });
  const gone = await root.getFileHandle('ido', { create: true });
  await root.removeEntry('ido');
  check('no esta', await failed(() => observer.observe(gone)), 'NotFoundError');

  await observer.observe(root, { recursive: true });
  const a = await root.getFileHandle('a.txt', { create: true });
  check('aparece', await until(1), ['appeared a.txt file a.txt']);
  check('a quien', [last.self, last.root === root, Object.keys(last.records[0]).join(), await last.records[0].changedHandle.isSameEntry(a), Object.isFrozen(last.records[0].relativePathComponents)],
    [true, true, 'changedHandle,relativePathComponents,relativePathMovedFrom,root,type', true, true]);
  await write(a, 'contenido');
  check('cambia', await until(1), ['modified a.txt file a.txt']);
  await a.move('b.txt');
  check('se mueve', await until(1), ['moved b.txt <- a.txt file b.txt']);
  const d = await root.getDirectoryHandle('d', { create: true });
  await write(await d.getFileHandle('n', { create: true }), 'dentro');
  const inside = await until(2);
  check('dentro', inside.filter(t => t.startsWith('appeared')), ['appeared d directory d', 'appeared d/n file n']);
  await quiet();
  await root.removeEntry('d', { recursive: true });
  check('se va la carpeta', await until(1), ['disappeared d']);
  check('y solo ella', await quiet(), []);
  observer.disconnect();
  await root.getFileHandle('z', { create: true });
  check('desconectado', await quiet(), []);

  await observer.observe(root);
  observer.unobserve(root);
  await root.getFileHandle('y', { create: true });
  check('dejado', await quiet(), []);

  const b = await root.getFileHandle('b.txt');
  await observer.observe(b);
  await write(b, 'otra cosa mas larga');
  check('un archivo', await until(1), ['modified  file b.txt']);
  await root.removeEntry('b.txt');
  check('el archivo se va', await until(1), ['disappeared ']);
  await write(await root.getFileHandle('b.txt', { create: true }), 'x');
  check('ya no se mira', await quiet(), []);
  observer.disconnect();

  const many = [];
  for (let i = 0; i < 65; i++) many.push(await root.getDirectoryHandle('o' + i, { create: true }));
  for (let i = 0; i < 64; i++) await observer.observe(many[i]);
  check('tope de observaciones', [await failed(() => observer.observe(many[64])), await failed(() => observer.observe(many[0]))], ['QuotaExceededError', 'sin error']);
  observer.disconnect();

  const worker = new Worker('/w.js');
  check('worker', await new Promise(r => { worker.onmessage = e => r(e.data); worker.postMessage(1); }), ['appeared w.txt']);

  document.title = 'elige';
  await new Promise(r => addEventListener('click', r, { once: true }));
  const folder = await showDirectoryPicker();
  await observer.observe(folder, { recursive: true });
  await fetch('/tocar/crear');
  check('creado fuera', await until(1), ['appeared nuevo.txt file nuevo.txt']);
  await fetch('/tocar/cambiar');
  check('cambiado fuera', await until(1), ['modified nuevo.txt file nuevo.txt']);
  check('se lee', await (await last.records[0].changedHandle.getFile()).text(), 'uno y dos');
  await fetch('/tocar/renombrar');
  check('renombrado fuera', await until(1), ['moved otro.txt <- nuevo.txt file otro.txt']);
  await fetch('/tocar/borrar');
  check('borrado fuera', await until(1), ['disappeared otro.txt']);
  await fetch('/tocar/fuera');
  check('lo de fuera', await quiet(), []);
  await fetch('/tocar/inundar');
  check('muchos de golpe', await until(1), ['unknown ']);
  await fetch('/tocar/llenar');
  check('no caben', await until(1), ['errored ']);
  check('y se deja', await quiet(), []);
  check('ni se observa', await failed(() => observer.observe(folder, { recursive: true })), 'QuotaExceededError');
  await fetch('/tocar/vaciar');
  await observer.observe(folder, { recursive: true });
  await fetch('/tocar/quitar');
  check('sin carpeta', await until(1), ['disappeared ']);
  check('y se acabo', await quiet(), []);
  document.title = 'fin';
})().catch(e => console.log('FALLO ' + e.name + ': ' + e.message));
</script>"#;

/// Con la pestana detras se mira mucho menos, y lo que cambio se dice al volver a ella.
#[test]
fn a_background_tab_looks_much_less_and_catches_up() {
    let dir = std::env::temp_dir().join(format!("sillar-vigilar-fondo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let port = server(dir.clone());
    let script = format!(
        "navegar http://127.0.0.1:{port}/fondo\nesperar_carga\nesperar_titulo listo 180\n\
         tecla ctrl+t\nnavegar http://127.0.0.1:{port}/delante\nesperar_titulo visto 180\n\
         tecla ctrl+w\nesperar_titulo fin 180\nconsola consola.txt\nsalir\n"
    );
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
    let text = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (console, log) = (text("consola.txt"), text("prueba.log"));
    let _ = std::fs::remove_dir_all(&dir);
    let all = format!("{console}\n{log}");
    assert_eq!(code, 0, "{all}");
    assert!(!console.contains("FALLO"), "{all}");
    assert_eq!(console.matches("bien ").count(), 2, "{all}");
}

#[test]
fn changes_are_told_only_for_what_is_observed() {
    let dir = std::env::temp_dir().join(format!("sillar-vigilar-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("carpeta")).unwrap();
    let port = server(dir.clone());
    let script = format!(
        "navegar http://127.0.0.1:{port}/\nesperar_carga\n\
         esperar_titulo elige 180\nelegir carpeta\nclic 450 400\nesperar_dialogo 120\nreloj 500\nclic_pregunta permitir\n\
         esperar_titulo fin 180\nconsola consola.txt\nsalir\n"
    );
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
    let text = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (console, log) = (text("consola.txt"), text("prueba.log"));
    let _ = std::fs::remove_dir_all(&dir);
    let all = format!("{console}\n{log}");
    assert_eq!(code, 0, "{all}");
    assert!(!console.contains("FALLO"), "{all}");
    assert_eq!(console.matches("bien ").count(), 31, "{all}");
}
