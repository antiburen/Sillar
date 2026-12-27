//! El sistema de archivos del origen (`navigator.storage.getDirectory`) de principio a fin, con la
//! aplicacion en modo de prueba y paginas de 127.0.0.1: ventana, worker y manejadores sincronos,
//! `terminate()` con uno abierto, lo que queda en disco y `Clear-Site-Data`.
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

fn serve(mut s: TcpStream) -> Option<()> {
    let mut buf = Vec::new();
    let mut b = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut b).ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&b[..n]);
    }
    let path = String::from_utf8_lossy(&buf).split(' ').nth(1).unwrap_or("/").to_string();
    let (kind, extra, body) = match path.as_str() {
        "/w.js" => ("text/javascript", "", WORKER),
        "/leer" => ("text/html; charset=utf-8", "", READ),
        "/borrar" => ("text/html; charset=utf-8", "Clear-Site-Data: \"storage\"\r\n", CLEARED),
        _ => ("text/html; charset=utf-8", "", WRITE),
    };
    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    s.write_all(out.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).ok()
}

fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || serve(s));
        }
    });
    port
}

const WORKER: &str = r#"
const enc = new TextEncoder(), dec = new TextDecoder();
const failed = async p => { try { await p; return 'sin error'; } catch (e) { return e.name; } };
onmessage = async ({ data }) => {
  try {
    const root = await navigator.storage.getDirectory();
    const file = await root.getFileHandle('base.db', { create: true });
    if (data === 'escribir') {
      const h = await file.createSyncAccessHandle();
      const busy = await failed(file.createSyncAccessHandle());
      const writer = await failed(file.createWritable());
      const gone = await failed(root.removeEntry('base.db'));
      const n = h.write(enc.encode('fila uno;'), { at: 0 });
      h.write(enc.encode('fila dos;'));
      h.flush();
      const all = new Uint8Array(h.getSize());
      h.read(all, { at: 0 });
      h.truncate(9);
      const size = h.getSize();
      h.close();
      h.close();
      const after = await failed((async () => h.getSize())());
      postMessage([busy, writer, gone, n, dec.decode(all), size, after]);
    } else if (data === 'sin flush') {
      const big = await root.getFileHandle('grande.db', { create: true });
      // Con dos manejadores que comparten el archivo no se guarda nada: uno ve lo del otro.
      const mode = { mode: 'readwrite-unsafe' }, a = await big.createSyncAccessHandle(mode), b = await big.createSyncAccessHandle(mode);
      const two = new Uint8Array(2), both = [];
      a.write(new Uint8Array([1, 2]), { at: 0 });
      b.read(two, { at: 0 });
      both.push(two.join(), b.getSize());
      b.write(new Uint8Array([3]), { at: 1 });
      a.read(two, { at: 0 });
      both.push(two.join());
      a.truncate(0);
      both.push(b.getSize());
      a.close();
      b.close();
      // Lo escrito en su sitio se manda sin esperar: lo ven este hilo y, sin `flush`, la pagina.
      const h = await big.createSyncAccessHandle();
      h.write(new Uint8Array(40000).fill(65), { at: 0 });
      // A caballo de dos registros del disco.
      const at = 16344 - 50, some = new Uint8Array(100);
      h.read(some, { at });
      h.write(new Uint8Array(100).fill(66), { at });
      h.read(some, { at });
      for (let i = 0; i < 400; i++) h.write(new Uint8Array(4096).fill(67), { at: 20000 + (i % 4) * 4096 });
      postMessage([h.getSize(), dec.decode(some) === 'B'.repeat(100), both.join(' ')]);
    } else {
      // Se queda con el archivo abierto y trabajando sin parar, hasta que lo maten.
      const h = await file.createSyncAccessHandle();
      postMessage('abierto');
      const page = new Uint8Array(4096);
      for (;;) { h.write(page, { at: 4096 }); h.read(page, { at: 4096 }); h.flush(); }
    }
  } catch (e) { postMessage('error ' + e.name + ': ' + e.message); }
};
"#;

const WRITE: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>origen</title>
<script>
const check = (name, got, want) => console.log((JSON.stringify(got) === JSON.stringify(want) ? 'bien ' : 'FALLO ') + name + ' ' + JSON.stringify(got));
const list = async d => { const out = []; for await (const k of d.keys()) out.push(k); return out; };
const failed = p => p.then(() => 'sin error', e => e.name);
const req = r => new Promise((res, rej) => { r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
const db = () => { const r = indexedDB.open('manejadores', 1); r.onupgradeneeded = () => r.result.createObjectStore('s'); return req(r); };
const ask = (w, what) => new Promise(res => { w.onmessage = e => res(e.data); w.postMessage(what); });
(async () => {
  const root = await navigator.storage.getDirectory();
  check('raiz', [root.kind, root.name, await list(root)], ['directory', '', []]);
  const dir = await root.getDirectoryHandle('CON.', { create: true });
  const file = await dir.getFileHandle('a:b*c?.txt', { create: true });
  const w = await file.createWritable();
  await w.write('secreto-muy-reconocible ');
  await w.write('y mas');
  check('sin cerrar', (await file.getFile()).size, 0);
  await w.close();
  const got = await file.getFile();
  check('cerrado', [got.name, got.size, await got.text()], ['a:b*c?.txt', 29, 'secreto-muy-reconocible y mas']);
  const again = await file.createWritable({ keepExistingData: true });
  await again.write({ type: 'write', position: 0, data: 'SECRETO' });
  await again.close();
  check('viejo', await failed(got.text()), 'NotReadableError');
  check('nombres', [await failed(root.getFileHandle('..', { create: true })), await failed(root.getFileHandle('a/b')), await failed(root.removeEntry('CON.'))], ['TypeError', 'TypeError', 'InvalidModificationError']);
  const store = (await db()).transaction('s', 'readwrite').objectStore('s');
  await req(store.put({ file }, 1));
  const first = new Worker('/w.js');
  check('sincrono', await ask(first, 'escribir'), ['NoModificationAllowedError', 'NoModificationAllowedError', 'NoModificationAllowedError', 9, 'fila uno;fila dos;', 9, 'InvalidStateError']);
  check('sin flush', await ask(new Worker('/w.js'), 'sin flush'), [40000, true, '1,2 2 1,3 0']);
  const big = await (await root.getFileHandle('grande.db')).getFile();
  const text = await big.text();
  check('visto', [big.size, text.slice(16344 - 50, 16344 + 50) === 'B'.repeat(100), text.slice(20000, 36384) === 'C'.repeat(16384), text.slice(36384) === 'A'.repeat(3616)], [40000, true, true, true]);
  const busy = new Worker('/w.js');
  check('ocupado', await ask(busy, 'ocupar'), 'abierto');
  const base = await root.getFileHandle('base.db');
  check('bloqueado', await failed(base.createWritable()), 'NoModificationAllowedError');
  await new Promise(r => setTimeout(r, 200));
  busy.terminate();
  // Al morir el worker suelta su bloqueo.
  let writer = null;
  for (let i = 0; i < 100 && !writer; i++) {
    writer = await base.createWritable({ keepExistingData: true }).catch(() => null);
    if (!writer) await new Promise(r => setTimeout(r, 100));
  }
  check('soltado', writer !== null, true);
  if (writer) await writer.abort();
  check('intacto', (await (await base.getFile()).text()).slice(0, 9), 'fila uno;');
  const usage = (await navigator.storage.estimate()).usageDetails.fileSystem;
  check('cuota', usage > 4096, true);
  document.title = 'fin';
})().catch(e => console.log('FALLO ' + e.name + ': ' + e.message));
</script>"#;

const READ: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>origen</title>
<script>
const check = (name, got, want) => console.log((JSON.stringify(got) === JSON.stringify(want) ? 'bien ' : 'FALLO ') + name + ' ' + JSON.stringify(got));
const list = async d => { const out = []; for await (const k of d.keys()) out.push(k); return out; };
const req = r => new Promise((res, rej) => { r.onsuccess = () => res(r.result); r.onerror = () => rej(r.error); });
(async () => {
  const root = await navigator.storage.getDirectory();
  check('guardado', (await list(root)).sort(), ['CON.', 'base.db', 'grande.db']);
  const db = await req(indexedDB.open('manejadores', 1));
  const { file } = await req(db.transaction('s').objectStore('s').get(1));
  check('clonado', [file.name, await (await file.getFile()).text()], ['a:b*c?.txt', 'SECRETO-muy-reconocible y mas']);
  document.title = 'fin';
})().catch(e => console.log('FALLO ' + e.name + ': ' + e.message));
</script>"#;

const CLEARED: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>origen</title>
<script>
const check = (name, got, want) => console.log((JSON.stringify(got) === JSON.stringify(want) ? 'bien ' : 'FALLO ') + name + ' ' + JSON.stringify(got));
(async () => {
  const root = await navigator.storage.getDirectory();
  const out = [];
  for await (const k of root.keys()) out.push(k);
  check('borrado', [out, (await navigator.storage.estimate()).usageDetails.fileSystem === undefined], [[], true]);
  document.title = 'fin';
})().catch(e => console.log('FALLO ' + e.name + ': ' + e.message));
</script>"#;

/// Los archivos bajo `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

fn contains(path: &Path, needle: &str) -> bool {
    std::fs::read(path).is_ok_and(|data| data.windows(needle.len()).any(|w| w == needle.as_bytes()))
}

/// Una ejecucion del navegador sobre el perfil de `dir`.
fn run(dir: &Path, url: &str) -> String {
    let script = format!("navegar {url}\nesperar_titulo fin 120\nconsola consola.txt\nsalir\n");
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
    let _ = std::fs::remove_file(dir.join("consola.txt"));
    assert_eq!(code, 0, "{console}\n{log}");
    assert!(!console.contains("FALLO"), "{console}\n{log}");
    console
}

#[test]
fn the_origin_file_system_persists_sealed_and_is_cleared_with_the_site_data() {
    let dir = std::env::temp_dir().join(format!("sillar-origen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let port = server();
    let written = run(&dir, &format!("http://127.0.0.1:{port}/"));
    let store = dir.join("perfil").join("Origin Files");
    let stored = files(&store);
    // Ni los nombres de la pagina en el disco ni su contenido en claro.
    let plain: Vec<_> = stored.iter().filter(|p| contains(p, "muy-reconocible") || contains(p, "fila uno") || contains(p, "base.db")).collect();
    let names: Vec<_> = stored
        .iter()
        .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().chars().all(|c| c.is_ascii_hexdigit() || ".datshindex".contains(c))))
        .collect();
    let read = run(&dir, &format!("http://127.0.0.1:{port}/leer"));
    let cleared = run(&dir, &format!("http://127.0.0.1:{port}/borrar"));
    let left = files(&store);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(written.matches("bien ").count(), 13, "{written}");
    assert_eq!(read.matches("bien ").count(), 2, "{read}");
    assert_eq!(cleared.matches("bien ").count(), 1, "{cleared}");
    assert!(stored.len() >= 3, "{stored:?}");
    assert!(plain.is_empty() && names.is_empty(), "{plain:?} {names:?}");
    assert!(left.iter().all(|p| p.file_name().is_some_and(|n| n != "index") && !p.extension().is_some_and(|e| e == "dat" || e == "sh")), "{left:?}");
}
