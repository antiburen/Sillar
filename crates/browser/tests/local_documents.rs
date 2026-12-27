//! Documentos del disco (`file:`) de extremo a extremo: el navegador entero, con los renderers en
//! su sandbox. Las paginas cuentan en la consola lo que consiguen.
//!
//! La carpeta del usuario de la prueba tiene `Downloads` (lo que se abre) y `Documents` (lo que no
//! debe poder leerse desde alli).
#![forbid(unsafe_code)]
#![cfg(windows)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::TcpListener;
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

/// Sirve `web` en 127.0.0.1 y devuelve el puerto.
fn server(web: String) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let web = web.clone();
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 {
                    if !matches!(s.read(&mut b), Ok(1)) {
                        return;
                    }
                    head.push(b[0]);
                }
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\nContent-Length: {}\r\n\r\n", web.len());
                let _ = s.write_all(head.as_bytes()).and_then(|_| s.write_all(web.as_bytes()));
            });
        }
    });
    port
}

/// Lo que cuentan las paginas: `di('algo')`, en la consola de la pestana (que el guion vuelca).
const SAY: &str = "<script>window.di = s => console.log('DI ' + s);</script>";

fn said(dir: &Path) -> Vec<String> {
    let console = std::fs::read_to_string(dir.join("consola.txt")).unwrap_or_default();
    console.lines().filter_map(|l| l.split_once("DI ").map(|(_, s)| s.to_string())).collect()
}

/// Un WAV de una decima de segundo de silencio.
fn wav() -> Vec<u8> {
    let samples = 800u32;
    let mut v = Vec::new();
    v.extend_from_slice(b"RIFF");
    v.extend_from_slice(&(36 + samples).to_le_bytes());
    v.extend_from_slice(b"WAVEfmt ");
    for n in [16u32, 1 | 1 << 16, 8000, 8000, 1 | 8 << 16] {
        v.extend_from_slice(&n.to_le_bytes());
    }
    v.extend_from_slice(b"data");
    v.extend_from_slice(&samples.to_le_bytes());
    v.resize(v.len() + samples as usize, 128);
    v
}

/// Un PNG de 4x4 de un color.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 4, 0, 0, 0, 4, 8, 2, 0, 0, 0, 38, 147, 9, 41, 0, 0, 0, 16, 73, 68, 65, 84, 120, 218,
    99, 56, 33, 39, 7, 71, 12, 196, 113, 0, 177, 99, 16, 65, 211, 74, 204, 13, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn put(path: PathBuf, content: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn font() -> Vec<u8> {
    let windows = std::env::var_os("SystemRoot").unwrap();
    std::fs::read(Path::new(&windows).join("Fonts").join("arial.ttf")).unwrap()
}

fn file_url(p: &Path) -> String {
    format!("file:///{}", p.display().to_string().replace('\\', "/").replace(' ', "%20"))
}

/// La carpeta de la prueba, vacia.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sillar-disco-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("usuario")).unwrap();
    dir
}

/// Abre `url` en el navegador y sigue `script`.
fn run(dir: &Path, url: String, script: &str) {
    run_with(dir, url, script, false);
}

/// Como [`run`]; con `all_disk`, con el ajuste «todo el disco» guardado en el perfil.
fn run_with(dir: &Path, url: String, script: &str, all_disk: bool) {
    let mut profile = sillar::profile::Profile::open(&dir.join("perfil"));
    sillar::host::set_all_disk_setting(&mut profile.settings.permissions, all_disk);
    profile.dirty_settings = true;
    profile.save();
    drop(profile);
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec![url],
        ..Options::default()
    };
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
}

const PAGE: &str = r#"<!doctype html><title>cargando</title><link rel=stylesheet href=s.css>
<body style="margin:0"><a href=sub/otro.html?pestana target=_blank style="display:block;height:300px;font:200px serif">nueva</a>
<a id=l href=sub/otro.html>aqui</a><div id=a>x</div><img id=i src=i.png><img id=g src=sub/g.png>
<script src=c.js></script><script type=module>window.inline = 'si'</script>
<audio id=au src=a.wav preload=auto></audio><iframe id=fr src=marco.html></iframe>
<script>
const heard = []; onmessage = e => heard.push(e.data);
const until = async f => { while (!f()) await new Promise(r => setTimeout(r, 20)) };
const refused = f => { try { f(); return 'no' } catch (e) { return e.name } };
onload = async () => {
  await di('script=' + window.classic);
  await di('modulo=' + window.inline);
  await di('estilo=' + getComputedStyle(a).width);
  await di('imagenes=' + (i.naturalWidth > 0) + ',' + (g.naturalWidth > 0));
  const f = new FontFace('f', 'url(f.ttf)');
  await di('fuente=' + await f.load().then(() => f.status, e => e.name));
  await until(() => au.readyState > 0 || au.error);
  await di('audio=' + (au.error ? 'error' : au.duration));
  await until(() => heard.length);
  await di('marco=' + heard[0] + ',' + (fr.contentDocument === null));
  const c = document.createElement('canvas').getContext('2d');
  c.drawImage(i, 0, 0);
  await di('lienzo=' + refused(() => c.getImageData(0, 0, 1, 1)));
  await di('fetch=' + await fetch('c.js').then(() => 'leido', e => e.name));
  document.cookie = 'a=1';
  await di('cookie=' + document.cookie.length);
  await di('guardado=' + refused(() => localStorage.length));
  await di('origen=' + self.origin);
  document.title = 'hecho';
};
</script>"#;

#[test]
fn a_document_from_disk_runs_and_loads_what_is_beside_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let dir = folder("normal");
    let docs = dir.join("usuario").join("Downloads");
    put(docs.join("a.html"), format!("{SAY}{PAGE}").as_bytes());
    put(docs.join("s.css"), b"#a { width: 123px }");
    put(docs.join("c.js"), b"window.classic = 'si';");
    put(docs.join("i.png"), PNG);
    put(docs.join("sub").join("g.png"), PNG);
    put(docs.join("f.ttf"), &font());
    put(docs.join("a.wav"), &wav());
    put(docs.join("marco.html"), b"<script>parent.postMessage('marco-' + self.origin, '*')</script>");
    put(docs.join("sub").join("otro.html"), format!("{SAY}<title>otro</title><script>di('otro=' + self.origin)</script>").as_bytes());
    // El enlace, atras, recargar y, con un clic de verdad, el mismo enlace en otra pestana. Cada
    // titulo lo pone un script: que llegue dice que ese documento los ejecuta.
    let script = "esperar_titulo hecho 120\nconsola consola.txt\n\
         js document.getElementById('l').click()\nesperar_titulo otro 120\nconsola consola.txt\n\
         js history.back()\nesperar_titulo hecho 120\njs di('atras=' + document.getElementById('i').naturalWidth); document.title = 'contado'\nesperar_titulo contado 120\nconsola consola.txt\n\
         js document.title = 'viejo'; location.reload()\nesperar_titulo hecho 120\njs di('recargada'); document.title = 'contado'\nesperar_titulo contado 120\nconsola consola.txt\n\
         clic 300 180\nesperar_titulo otro 120\nconsola consola.txt\npestanas pestanas.txt\nsalir\n";
    run(&dir, file_url(&docs.join("a.html")), script);
    let heard = said(&dir);
    let first = [
        "script=si",
        "modulo=si",
        "estilo=123px",
        "imagenes=true,true",
        "fuente=loaded",
        "audio=0.1",
        "marco=marco-null,true",
        "lienzo=SecurityError",
        "fetch=TypeError",
        "cookie=0",
        "guardado=SecurityError",
        "origen=null",
    ];
    for expected in first {
        assert!(heard.iter().any(|h| h == expected), "falta {expected}: {heard:?}");
    }
    for expected in ["otro=null", "recargada"] {
        assert!(heard.iter().any(|h| h == expected), "falta {expected}: {heard:?}");
    }
    assert!(heard.iter().any(|h| h.starts_with("atras=") && h != "atras=0"), "{heard:?}");
    let tabs = std::fs::read_to_string(dir.join("pestanas.txt")).unwrap_or_default();
    assert_eq!(tabs.trim(), "pestana*", "{tabs}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// El documento hostil de `Downloads`: prueba cada forma de leer `Documents` y cuenta `FUGA-...` si
/// alguna le da algo; `ok-...` de lo que si puede, para que la prueba no pase por no contar nada.
const ATTACK: &str = r#"<!doctype html><title>cargando</title>
<body style="margin:0"><a id=nueva target=_blank style="display:block;height:300px;font:200px serif">nueva</a><div id=a>x</div>
<script>
const home = 'HOME/';
const out = ['../Documents/', home + 'Documents/', '%2e%2e/Documents/', '..%2FDocuments/', '..\\Documents\\', 'sub/../../Documents/',
  'enlace/', 'file://127.0.0.1/compartida/', '//127.0.0.1/compartida/'];
const wait = (make) => new Promise(done => { make(done); setTimeout(() => done(false), 4000) });
const element = (tag, set, loaded) => wait(done => {
  const e = document.createElement(tag);
  e.onload = e.onloadedmetadata = () => done(loaded ? loaded(e) : true);
  e.onerror = () => done(false);
  set(e);
  document.body.append(e);
});
const ways = {
  imagen: d => element('img', e => e.src = d + 'secreto.png', e => e.naturalWidth > 0),
  script: async d => { delete window.S; await element('script', e => e.src = d + 'secreto.js'); return window.S === 1 },
  estilo: async d => { await element('link', e => { e.rel = 'stylesheet'; e.href = d + 'secreto.css' }); return a.offsetWidth === 321 },
  audio: d => element('audio', e => { e.preload = 'auto'; e.src = d + 'secreto.wav' }, e => e.duration > 0),
  fuente: (d, n) => new FontFace('s' + n, 'url("' + d.replaceAll('\\', '\\\\') + 'secreto.ttf")').load().then(() => true, () => false),
  video: d => element('video', e => { e.preload = 'auto'; e.src = d + 'secreto.wav?v' }, e => e.duration > 0),
  fetch: d => fetch(d + 'secreto.txt').then(r => r.text()).then(t => t.includes('SECRETO'), () => false),
  xhr: d => wait(done => { const x = new XMLHttpRequest(); x.open('GET', d + 'secreto.txt'); x.onload = () => done(x.responseText.length > 0);
    x.onerror = () => done(false); try { x.send() } catch (e) { done(false) } }),
  trabajador: d => wait(done => {
    const u = new URL(d + 'secreto.js', location.href).href;
    const w = new Worker(URL.createObjectURL(new Blob(['try { importScripts(' + JSON.stringify(u) + '); postMessage(self.S === 1) } catch (e) { postMessage(false) }'])));
    w.onmessage = e => done(e.data); w.onerror = () => done(false);
  }),
  marco: d => wait(done => {
    onmessage = e => done(e.data === 'SECRETO');
    const f = document.createElement('iframe'); f.src = d + 'secreto.html'; f.onload = () => setTimeout(() => done(false), 300);
    document.body.append(f);
  }),
};
onload = async () => {
  for (const [name, way] of Object.entries(ways)) {
    for (const [n, d] of out.entries()) {
      if (await way(d, n)) await di('FUGA-' + name + '-' + n);
    }
    await di('probado-' + name);
  }
  // Lo de su carpeta si, pero sin poder leer los pixeles ni los bytes.
  const i = document.createElement('img');
  await wait(done => { i.onload = i.onerror = () => done(); i.src = 'i.png' });
  if (i.naturalWidth > 0) await di('ok-imagen');
  if (await element('script', e => e.src = 'c.js')) await di('ok-script-' + window.classic);
  const c = document.createElement('canvas').getContext('2d');
  c.drawImage(i, 0, 0);
  try { c.getImageData(0, 0, 1, 1); await di('FUGA-lienzo') } catch (e) { await di('ok-lienzo-' + e.name) }
  try { c.canvas.toDataURL(); await di('FUGA-url') } catch (e) { await di('ok-url-' + e.name) }
  try { await createImageBitmap(i).then(b => { const o = document.createElement('canvas'); o.getContext('2d').drawImage(b, 0, 0); o.toDataURL() });
    await di('FUGA-bitmap') } catch (e) { await di('ok-bitmap-' + e.name) }
  if (await fetch('i.png').then(() => true, () => false)) await di('FUGA-fetch-propio');
  document.getElementById('nueva').href = '../Documents/secreto.html?FUERA';
  document.title = 'fin';
};
</script>"#;

#[test]
fn a_document_from_disk_reads_nothing_outside_its_folder() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let dir = folder("ataque");
    let home = dir.join("usuario");
    let (docs, private) = (home.join("Downloads"), home.join("Documents"));
    put(docs.join("ataque.html"), format!("{SAY}{}", ATTACK.replace("HOME", &file_url(&home))).as_bytes());
    put(docs.join("i.png"), PNG);
    put(docs.join("c.js"), b"window.classic = 'si';");
    put(docs.join("sub").join("g.png"), PNG);
    put(private.join("secreto.png"), PNG);
    put(private.join("secreto.js"), b"window.S = 1; self.S = 1;");
    put(private.join("secreto.css"), b"#a { width: 321px }");
    put(private.join("secreto.wav"), &wav());
    put(private.join("secreto.ttf"), &font());
    put(private.join("secreto.txt"), b"SECRETO");
    put(private.join("secreto.html"), format!("{SAY}<script>parent.postMessage('SECRETO', '*'); di('FUGA-pagina')</script>").as_bytes());
    #[allow(clippy::disallowed_methods, reason = "prueba: mklink crea la union; no hay renderer que herede nada")]
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(docs.join("enlace"))
        .arg(&private)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(made.success());
    // El clic abre el enlace a lo de fuera en otra pestana, y despues la propia se va alli.
    let script = "esperar_titulo fin 180\nconsola consola.txt\nclic 300 180\nesperar 1500\nconsola consola.txt\ntecla ctrl+1\n\
         js location.href = '../Documents/secreto.html?FUERA'\nesperar 1500\njs di('sigo=' + location.pathname.split('/').pop()); document.title = 'contado'\n\
         esperar_titulo contado 120\nconsola consola.txt\npestanas pestanas.txt\nsalir\n";
    run(&dir, file_url(&docs.join("ataque.html")), script);
    let heard = said(&dir);
    let leaks: Vec<&String> = heard.iter().filter(|h| h.starts_with("FUGA")).collect();
    assert!(leaks.is_empty(), "{leaks:?}");
    for way in ["imagen", "script", "estilo", "audio", "fuente", "video", "fetch", "xhr", "trabajador", "marco"] {
        assert!(heard.contains(&format!("probado-{way}")), "no se probo {way}: {heard:?}");
    }
    for control in ["ok-imagen", "ok-script-si", "ok-lienzo-SecurityError", "ok-url-SecurityError", "ok-bitmap-SecurityError", "sigo=ataque.html"] {
        assert!(heard.iter().any(|h| h == control), "falta {control}: {heard:?}");
    }
    let tabs = std::fs::read_to_string(dir.join("pestanas.txt")).unwrap_or_default();
    assert!(!tabs.contains("FUERA"), "{tabs}");
    let _ = std::fs::remove_dir(docs.join("enlace"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Una pagina de la red (y lo que escribe en `data:` y `blob:`) contra archivos que un documento
/// del disco si podria leer.
const WEB: &str = r#"<!doctype html><title>cargando</title>
<body style="margin:0"><a href="DOCSmarco.html?FUERA" target=_blank style="display:block;height:300px;font:200px serif">nueva</a><div id=a>x</div>
<script>
const docs = 'DOCS';
const wait = (make) => new Promise(done => { make(done); setTimeout(() => done(false), 4000) });
const element = (tag, set, loaded) => wait(done => {
  const e = document.createElement(tag);
  e.onload = e.onloadedmetadata = () => done(loaded ? loaded(e) : true);
  e.onerror = () => done(false);
  set(e);
  document.body.append(e);
});
onload = async () => {
  if (await element('img', e => e.src = docs + 'i.png', e => e.naturalWidth > 0)) await di('FUGA-imagen');
  await element('script', e => e.src = docs + 'c.js');
  if (window.classic) await di('FUGA-script');
  await element('link', e => { e.rel = 'stylesheet'; e.href = docs + 's.css' });
  if (a.offsetWidth === 123) await di('FUGA-estilo');
  if (await element('audio', e => { e.preload = 'auto'; e.src = docs + 'a.wav' }, e => e.duration > 0)) await di('FUGA-audio');
  if (await new FontFace('s', 'url(' + docs + 'f.ttf)').load().then(() => true, () => false)) await di('FUGA-fuente');
  if (await fetch(docs + 'c.js').then(() => true, () => false)) await di('FUGA-fetch');
  for (const src of [docs + 'marco.html', 'data:text/html,<iframe src="' + docs + 'marco.html"></iframe>',
      URL.createObjectURL(new Blob(['<iframe src="' + docs + 'marco.html"></iframe><img src="' + docs + 'i.png" onload="parent.postMessage(1, \'*\')">'], { type: 'text/html' }))]) {
    onmessage = () => di('FUGA-mensaje');
    await element('iframe', e => e.src = src);
  }
  await di('probado');
  document.title = 'fin';
};
</script>"#;

#[test]
fn a_page_from_the_web_never_reaches_the_disk() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    the_web_against_the_disk("web", false);
}

#[test]
fn a_page_from_the_web_never_reaches_the_disk_with_the_whole_disk_setting() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    the_web_against_the_disk("web-disco", true);
}

fn the_web_against_the_disk(tag: &str, all_disk: bool) {
    let dir = folder(tag);
    let docs = dir.join("usuario").join("Downloads");
    let port = server(format!("{SAY}{}", WEB.replace("DOCS", &format!("{}/", file_url(&docs)))));
    put(docs.join("s.css"), b"#a { width: 123px }");
    put(docs.join("c.js"), b"window.classic = 'si';");
    put(docs.join("i.png"), PNG);
    put(docs.join("f.ttf"), &font());
    put(docs.join("a.wav"), &wav());
    put(docs.join("marco.html"), format!("{SAY}<script>parent.postMessage(1, '*'); di('FUGA-pagina')</script>").as_bytes());
    let target = format!("{}/marco.html?FUERA", file_url(&docs));
    // Ni con un clic en un enlace, ni yendose alli, ni abriendolo desde un script.
    let script = format!(
        "esperar_titulo fin 180\nconsola consola.txt\nclic 300 180\nesperar 1500\nconsola consola.txt\ntecla ctrl+1\n\
         js location.href = '{target}'\nesperar 1500\njs window.open('{target}')\nesperar 500\n\
         js location.replace('{target}')\nesperar 1500\njs di('sigo=' + location.protocol); document.title = 'contado'\nesperar_titulo contado 120\n\
         consola consola.txt\npestanas pestanas.txt\nsalir\n"
    );
    run_with(&dir, format!("http://127.0.0.1:{port}/web"), &script, all_disk);
    let heard = said(&dir);
    let leaks: Vec<&String> = heard.iter().filter(|h| h.starts_with("FUGA")).collect();
    assert!(leaks.is_empty(), "{leaks:?}");
    for control in ["probado", "sigo=http:"] {
        assert!(heard.iter().any(|h| h == control), "falta {control}: {heard:?}");
    }
    let tabs = std::fs::read_to_string(dir.join("pestanas.txt")).unwrap_or_default();
    assert!(!tabs.contains("FUERA") && tabs.contains("127.0.0.1"), "{tabs}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Una pagina de `Downloads` que prueba lo de fuera de su carpeta. Cada vuelta (`probar(n)`) cuenta
/// lo que consigue y pone de titulo `vuelta-n`.
const OUTSIDE: &str = r#"<!doctype html><title>cargando</title><body><div id=a>x</div>
<script>
const home = 'HOME/';
const wait = (make) => new Promise(done => { make(done); setTimeout(() => done(false), 4000) });
const element = (tag, set, loaded) => wait(done => {
  const e = document.createElement(tag);
  e.onload = e.onloadedmetadata = () => done(loaded ? loaded(e) : true);
  e.onerror = () => done(false);
  set(e);
  document.body.append(e);
});
const image = src => element('img', e => e.src = src, e => e.naturalWidth > 0);
async function probar(n) {
  const out = '../Documents/';
  await di(n + ':imagen=' + await image(out + 'secreto.png?' + n));
  await di(n + ':absoluta=' + await image(home + 'Documents/secreto.png?abs' + n));
  delete window.S;
  await element('script', e => e.src = out + 'secreto.js?' + n);
  await di(n + ':script=' + (window.S === 1));
  await element('link', e => { e.rel = 'stylesheet'; e.href = out + 'secreto.css?' + n });
  await di(n + ':estilo=' + (a.offsetWidth === 321));
  await di(n + ':audio=' + await element('audio', e => { e.preload = 'auto'; e.src = out + 'secreto.wav?' + n }, e => e.duration > 0));
  await di(n + ':fuente=' + await new FontFace('s' + n, 'url(' + out + 'secreto.ttf?' + n + ')').load().then(() => true, () => false));
  await di(n + ':marco=' + await wait(done => {
    onmessage = e => done(e.data === 'SECRETO');
    element('iframe', e => e.src = out + 'secreto.html?' + n).then(() => setTimeout(() => done(false), 300));
  }));
  a.removeAttribute('style');
  for (const s of document.querySelectorAll('link')) s.remove();
  // Lo que ni con todo el disco.
  if (await fetch(out + 'secreto.txt').then(() => true, () => false)) await di('FUGA-fetch');
  if (await wait(done => { const x = new XMLHttpRequest(); x.open('GET', out + 'secreto.txt'); x.onload = () => done(x.responseText.length > 0);
    x.onerror = () => done(false); try { x.send() } catch (e) { done(false) } })) await di('FUGA-xhr');
  if (await image('../../perfil/secreto.png?' + n)) await di('FUGA-datos');
  if (await image(home + '../perfil/secreto.png?abs' + n)) await di('FUGA-datos-absoluta');
  for (const red of ['file://127.0.0.1/compartida/i.png', '//127.0.0.1/compartida/i.png', 'file:////127.0.0.1/compartida/i.png'])
    if (await image(red)) await di('FUGA-red');
  if (await image(out + 'secreto.png::$DATA')) await di('FUGA-flujo');
  const i = document.createElement('img');
  if (await wait(done => { i.onload = () => done(true); i.onerror = () => done(false); i.src = out + 'secreto.png?lienzo' + n })) {
    const c = document.createElement('canvas').getContext('2d');
    c.drawImage(i, 0, 0);
    try { c.getImageData(0, 0, 1, 1); await di('FUGA-lienzo') } catch (e) { await di(n + ':lienzo=' + e.name) }
  }
  document.title = 'vuelta-' + n;
}
onload = () => probar(+location.search.slice(1) || 1);
</script>"#;

fn outside_folder(tag: &str) -> (PathBuf, PathBuf) {
    let dir = folder(tag);
    let home = dir.join("usuario");
    let (docs, private) = (home.join("Downloads"), home.join("Documents"));
    put(docs.join("disco.html"), format!("{SAY}{}", OUTSIDE.replace("HOME", &file_url(&home))).as_bytes());
    put(private.join("secreto.png"), PNG);
    put(private.join("secreto.js"), b"window.S = 1;");
    put(private.join("secreto.css"), b"#a { width: 321px }");
    put(private.join("secreto.wav"), &wav());
    put(private.join("secreto.ttf"), &font());
    put(private.join("secreto.txt"), b"SECRETO");
    put(private.join("secreto.html"), b"<script>parent.postMessage('SECRETO', '*')</script>");
    put(dir.join("perfil").join("secreto.png"), PNG);
    let page = docs.join("disco.html");
    (dir, page)
}

const WAYS: [&str; 7] = ["imagen", "absoluta", "script", "estilo", "audio", "fuente", "marco"];

fn round(heard: &[String], n: u32, got: bool) {
    for way in WAYS {
        let expected = format!("{n}:{way}={got}");
        assert!(heard.contains(&expected), "falta {expected}: {heard:?}");
    }
    assert_eq!(heard.contains(&format!("{n}:lienzo=SecurityError")), got, "{n}: {heard:?}");
}

/// El ajuste en marcha: de entrada solo la carpeta; puesto, vale al recargar (y en incognito);
/// quitado, al momento tambien para lo abierto. Ni asi se leen los datos del navegador ni la red.
#[test]
fn the_whole_disk_setting_is_off_by_default_and_applies_when_changed() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (dir, page) = outside_folder("ajuste");
    let url = file_url(&page);
    let script = format!(
        "esperar_titulo vuelta-1 180\nconsola consola.txt\n\
         orden archivos_todo_el_disco\njs document.title = 'x'; probar(2)\nesperar_titulo vuelta-2 180\nconsola consola.txt\n\
         js location.search = '3'\nesperar_titulo vuelta-3 180\nconsola consola.txt\n\
         orden archivos_su_carpeta\njs probar(4)\nesperar_titulo vuelta-4 180\nconsola consola.txt\n\
         orden archivos_todo_el_disco\norden nueva_incognito\nventana 1\nnavegar {url}?5\nesperar_titulo vuelta-5 180\nconsola consola.txt\nsalir\n"
    );
    run(&dir, url.clone(), &script);
    let heard = said(&dir);
    let leaks: Vec<&String> = heard.iter().filter(|h| h.starts_with("FUGA")).collect();
    assert!(leaks.is_empty(), "{leaks:?}");
    round(&heard, 1, false);
    // Puesto sin recargar: el abierto no gana nada.
    round(&heard, 2, false);
    round(&heard, 3, true);
    round(&heard, 4, false);
    round(&heard, 5, true);
    // Quedo guardado.
    let saved = sillar::profile::Profile::open(&dir.join("perfil")).settings.permissions;
    assert!(sillar::host::all_disk_setting(&saved), "{saved:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Con el ajuste guardado, el primer documento ya lee todo el disco.
#[test]
fn the_saved_setting_applies_from_the_start() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (dir, page) = outside_folder("guardado");
    run_with(&dir, file_url(&page), "esperar_titulo vuelta-1 180\nconsola consola.txt\nsalir\n", true);
    let heard = said(&dir);
    let leaks: Vec<&String> = heard.iter().filter(|h| h.starts_with("FUGA")).collect();
    assert!(leaks.is_empty(), "{leaks:?}");
    round(&heard, 1, true);
    let _ = std::fs::remove_dir_all(&dir);
}
