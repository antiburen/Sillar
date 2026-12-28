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
  await di('guardado=' + refused(() => { localStorage.setItem('x', '1'); sessionStorage.setItem('x', '1') }));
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
        "guardado=no",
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
         clic 300 180 derecho\nesperar_menu\nmenu menu.txt\ntecla escape\n\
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
    // Ni lo ofrece el menu del enlace.
    let menu = std::fs::read_to_string(dir.join("menu.txt")).unwrap_or_default();
    assert!(menu.contains("Reload") && !menu.contains("OpenInNew"), "{menu}");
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

// ---- lo que guarda cada archivo ----

/// Escribe y lee lo guardado. Cada orden acaba poniendo su numero en el titulo.
const STORE: &str = r#"<!doctype html><title>cargando</title>
<script>
const open = () => new Promise((ok, no) => {
  const r = indexedDB.open('base', 1);
  r.onupgradeneeded = () => r.result.createObjectStore('s');
  r.onsuccess = () => ok(r.result);
  r.onerror = () => no(r.error);
});
async function leer(n) {
  try {
    const db = await open();
    const v = await new Promise(ok => db.transaction('s').objectStore('s').get('k').onsuccess = e => ok(e.target.result ?? null));
    db.close();
    await di(n + ':' + [localStorage.getItem('k'), sessionStorage.getItem('k'), v, self.origin].join());
  } catch (e) { await di(n + ':' + e.name) }
  document.title = 'paso-' + n;
}
async function escribir(n, value) {
  try {
    localStorage.setItem('k', value);
    sessionStorage.setItem('k', value);
    const db = await open();
    const t = db.transaction('s', 'readwrite');
    t.objectStore('s').put(value, 'k');
    await new Promise(ok => t.oncomplete = ok);
    db.close();
  } catch (e) { await di(n + ':' + e.name) }
  document.title = 'paso-' + n;
}
onstorage = e => { if (e.key === 'ev') { di('evento:' + location.search + ':' + e.newValue); document.title = 'oido-' + e.newValue } };
document.title = 'listo';
</script>"#;

/// Lo que hace un marco (o la pagina de la red): dice lo que lee y deja su marca.
const PROBE: &str = r#"<script>
(async () => {
  let ls, db;
  try { ls = localStorage.getItem('k'); if (NAME === 'web') localStorage.setItem('k', 'web') } catch (e) { ls = e.name }
  try {
    db = await new Promise((ok, no) => {
      const r = indexedDB.open('base', 1);
      r.onupgradeneeded = () => r.result.createObjectStore('s');
      r.onsuccess = () => r.result.transaction('s').objectStore('s').get('k').onsuccess = e => ok(e.target.result ?? null);
      r.onerror = () => no(r.error);
    });
  } catch (e) { db = e.name }
  const said = NAME + '=' + ls + '/' + db;
  if (NAME === 'worker') postMessage(said); else if (parent === self) { await window.di(said); document.title = 'web' } else parent.postMessage(said, '*');
})();
</script>"#;

fn probe(name: &str) -> String {
    format!("<script>const NAME = '{name}';</script>{PROBE}")
}

/// Los marcos de un archivo, y un hilo suyo.
const FRAMES: &str = r#"<!doctype html><title>cargando</title><body>
<script>
const probe = name => document.getElementById('p').textContent.replace('@', name);
const got = [];
onmessage = e => got.push(e.data);
const frame = set => { const f = document.createElement('iframe'); set(f); document.body.append(f); return f };
async function marcos(n) {
  got.length = 0;
  frame(f => f.srcdoc = probe('srcdoc'));
  frame(f => { f.sandbox = 'allow-scripts'; f.srcdoc = probe('aislado') });
  frame(f => { f.sandbox = 'allow-scripts allow-same-origin'; f.srcdoc = probe('mismo') });
  frame(f => f.src = 'data:text/html,' + encodeURIComponent(probe('data')));
  // Con un origen opaco el marco queda en blanco: no hay documento que guarde nada.
  frame(f => f.src = URL.createObjectURL(new Blob([probe('blob')], { type: 'text/html' })));
  frame(f => f.src = 'marco.html?' + n);
  frame(f => { f.sandbox = 'allow-scripts'; f.src = 'marco.html?s' + n });
  const code = probe('worker').replace(/<\/?script>/g, '');
  new Worker(URL.createObjectURL(new Blob([code]))).onmessage = e => got.push(e.data);
  const blank = frame(() => {});
  try { got.push('blank=' + blank.contentWindow.localStorage.getItem('k')) } catch (e) { got.push('blank=' + e.name) }
  while (got.length < 8) await new Promise(ok => setTimeout(ok, 50));
  for (const s of got) await di(n + ':' + s);
  document.title = 'paso-' + n;
}
</script>"#;

/// `a.html`, `b.html` y `marcos.html` en `Downloads`, y `c.html` en otra carpeta.
fn store_folder(tag: &str) -> (PathBuf, PathBuf) {
    let dir = folder(tag);
    let home = dir.join("usuario");
    let docs = home.join("Downloads");
    for page in [docs.join("a.html"), docs.join("b.html"), home.join("Documents").join("c.html")] {
        put(page, format!("{SAY}{STORE}").as_bytes());
    }
    // El texto de la sonda va en la pagina, con `@` por el nombre.
    let script = format!("<script id=p type=text/plain></script><script>document.getElementById('p').textContent = {};</script>", js_text(&probe("@")));
    put(docs.join("marcos.html"), format!("{SAY}{FRAMES}{script}").as_bytes());
    put(docs.join("marco.html"), probe("archivo").as_bytes());
    (dir, docs)
}

/// `text` como cadena de JavaScript dentro de un `<script>`.
fn js_text(text: &str) -> String {
    let mut out = String::from("'");
    for c in text.chars() {
        match c {
            '\'' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '<' => out.push_str("\\x3c"),
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// Lo distinto que se oyo con `n`: cada volcado de la consola repite lo anterior de la pestana.
fn lines<'a>(heard: &'a [String], n: &str) -> Vec<&'a str> {
    let mut out: Vec<&str> = Vec::new();
    for line in heard.iter().filter_map(|h| h.strip_prefix(n)?.strip_prefix(':')) {
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        match e.path() {
            p if p.is_dir() => files_under(&p, out),
            p => out.push(p),
        }
    }
}

/// Cada archivo lee solo lo suyo, se nombre como se nombre; ni otro archivo, ni incognito, ni la
/// red. Lo escrito sigue al cerrar y abrir.
#[test]
fn each_file_keeps_its_own_storage() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (dir, docs) = store_folder("almacen");
    let port = server(format!("<!doctype html><title>cargando</title>{SAY}{}", probe("web")));
    let a = file_url(&docs.join("a.html"));
    let b = file_url(&docs.join("b.html"));
    let c = file_url(&dir.join("usuario").join("Documents").join("c.html"));
    // El mismo `a.html`: otras mayusculas, `localhost`, consulta y fragmento.
    let again = format!(
        "file://localhost/{}?otra#x",
        a.trim_start_matches("file:///").to_uppercase().replace("%20", " ").replace(' ', "%20").replace("FILE:", "file:")
    );
    let script = format!(
        "esperar_titulo listo 120\njs escribir(1, 'de-a')\nesperar_titulo paso-1 120\njs leer(2)\nesperar_titulo paso-2 120\nconsola consola.txt\n\
         navegar {b}\nesperar_titulo listo 120\njs leer(3)\nesperar_titulo paso-3 120\njs escribir(4, 'de-b')\nesperar_titulo paso-4 120\nconsola consola.txt\n\
         navegar {c}\nesperar_titulo listo 120\njs leer(5)\nesperar_titulo paso-5 120\nconsola consola.txt\n\
         navegar {again}\nesperar_titulo listo 120\njs leer(6)\nesperar_titulo paso-6 120\nconsola consola.txt\n\
         navegar http://127.0.0.1:{port}/\nesperar_titulo web 120\nconsola consola.txt\n\
         orden nueva_incognito\nventana 1\nnavegar {a}\nesperar_titulo listo 120\njs leer(7)\nesperar_titulo paso-7 120\njs escribir(8, 'de-incognito')\nesperar_titulo paso-8 120\njs leer(9)\nesperar_titulo paso-9 120\nconsola consola.txt\n\
         ventana 0\nnavegar {a}\nesperar_titulo listo 120\njs leer(10)\nesperar_titulo paso-10 120\nconsola consola.txt\nsalir\n"
    );
    run(&dir, a.clone(), &script);
    let heard = said(&dir);
    for (n, expected) in [
        ("2", "de-a,de-a,de-a,null"),
        ("3", ",,,null"),
        ("5", ",,,null"),
        ("6", "de-a,de-a,de-a,null"),
        ("7", ",,,null"),
        ("9", "de-incognito,de-incognito,de-incognito,null"),
        ("10", "de-a,de-a,de-a,null"),
    ] {
        assert_eq!(lines(&heard, n), [expected], "{n}: {heard:?}");
    }
    assert!(heard.iter().any(|h| h == "web=null/null"), "{heard:?}");
    // Otra vez el navegador: lo de cada uno sigue; la sesion es nueva.
    let script = format!(
        "esperar_titulo listo 120\njs leer(11)\nesperar_titulo paso-11 120\nconsola consola.txt\nnavegar {b}\nesperar_titulo listo 120\njs leer(12)\nesperar_titulo paso-12 120\nconsola consola.txt\nsalir\n"
    );
    run(&dir, a, &script);
    let heard = said(&dir);
    assert_eq!(lines(&heard, "11"), ["de-a,,de-a,null"], "{heard:?}");
    assert_eq!(lines(&heard, "12"), ["de-b,,de-b,null"], "{heard:?}");
    // Lo guardado no lleva la ruta en claro.
    let mut all = Vec::new();
    files_under(&dir.join("perfil"), &mut all);
    let stores: Vec<&PathBuf> = all.iter().filter(|p| ["almacen", "idb", "storage"].iter().any(|w| p.to_string_lossy().to_lowercase().contains(w))).collect();
    assert!(!stores.is_empty(), "{all:?}");
    for file in all.iter() {
        let raw = std::fs::read(file).unwrap_or_default();
        for clear in ["a.html", "b.html", "de-a", "de-b", "de-incognito"] {
            assert!(!raw.windows(clear.len()).any(|w| w.eq_ignore_ascii_case(clear.as_bytes())), "{clear} en claro en {file:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `srcdoc` y `about:blank` comparten lo de quien los escribe; aislados, `data:`, `blob:` y los
/// hilos no tienen; otro archivo dentro de un marco, lo suyo.
#[test]
fn what_the_frames_of_a_file_can_keep() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (dir, docs) = store_folder("marcos");
    // Un sitio dentro de un marco no se prueba aqui: la red local no se abre desde un archivo (su
    // particion, en las pruebas de `sillar-host`).
    let port = server(format!("<!doctype html><title>cargando</title>{SAY}{}", probe("web")));
    let page = file_url(&docs.join("marcos.html"));
    let other = file_url(&docs.join("marcos2.html"));
    std::fs::copy(docs.join("marcos.html"), docs.join("marcos2.html")).unwrap();
    let script = format!(
        "esperar_titulo cargando 120\njs localStorage.setItem('k', 'de-marcos'); document.title = 'escrito'\nesperar_titulo escrito 120\n\
         js const r = indexedDB.open('base', 1); r.onupgradeneeded = () => r.result.createObjectStore('s'); r.onsuccess = () => {{ const t = r.result.transaction('s', 'readwrite'); t.objectStore('s').put('de-marcos', 'k'); t.oncomplete = () => document.title = 'puesto' }}\nesperar_titulo puesto 120\n\
         js marcos(1)\nesperar_titulo paso-1 180\nconsola consola.txt\n\
         js document.title = 'viejo'; location.reload()\nesperar_titulo cargando 120\njs marcos(2)\nesperar_titulo paso-2 180\nconsola consola.txt\n\
         navegar {other}\nesperar_titulo cargando 120\njs marcos(3)\nesperar_titulo paso-3 180\nconsola consola.txt\n\
         navegar http://127.0.0.1:{port}/\nesperar_titulo web 120\nconsola consola.txt\nsalir\n"
    );
    run(&dir, page, &script);
    let heard = said(&dir);
    let mine = [
        "srcdoc=de-marcos/de-marcos",
        "mismo=de-marcos/de-marcos",
        "blank=de-marcos",
        "aislado=SecurityError/SecurityError",
        "data=SecurityError/SecurityError",
        // Un hilo de `blob:`: sin `localStorage` (no existe en un hilo) y sin IndexedDB.
        "worker=ReferenceError/SecurityError",
        "archivo=null/null",
        "archivo=SecurityError/SecurityError",
    ];
    for expected in mine {
        assert!(lines(&heard, "1").contains(&expected), "falta {expected}: {heard:?}");
    }
    assert!(!heard.iter().any(|h| h.contains("blob=")), "{heard:?}");
    // Recargado sigue; otro archivo con lo mismo, lo suyo.
    assert!(lines(&heard, "2").contains(&"srcdoc=de-marcos/de-marcos"), "{heard:?}");
    assert!(lines(&heard, "3").contains(&"srcdoc=null/null"), "{heard:?}");
    assert!(heard.iter().any(|h| h == "web=null/null"), "{heard:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// El evento `storage` llega a los documentos del mismo archivo y a ningun otro.
#[test]
fn storage_events_stay_within_the_file() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (dir, docs) = store_folder("eventos");
    let a = file_url(&docs.join("a.html"));
    let b = file_url(&docs.join("b.html"));
    let script = format!(
        "esperar_titulo listo 120\ntecla ctrl+t\nnavegar {a}?dos\nesperar_titulo listo 120\ntecla ctrl+t\nnavegar {b}?tres\nesperar_titulo listo 120\n\
         tecla ctrl+1\njs localStorage.setItem('ev', 'x')\ntecla ctrl+2\nesperar_titulo oido-x 120\nconsola consola.txt\n\
         tecla ctrl+3\njs localStorage.setItem('ev', 'y'); di('tres:' + document.title + ':' + localStorage.getItem('ev')); document.title = 'fin'\nesperar_titulo fin 120\nconsola consola.txt\n\
         tecla ctrl+2\njs di('dos:' + localStorage.getItem('ev')); document.title = 'fin'\nesperar_titulo fin 120\nconsola consola.txt\nsalir\n"
    );
    run(&dir, a.clone(), &script);
    let heard = said(&dir);
    assert!(heard.iter().any(|h| h == "evento:?dos:x"), "{heard:?}");
    assert!(heard.iter().any(|h| h == "tres:listo:y"), "{heard:?}");
    assert!(heard.iter().any(|h| h == "dos:x"), "{heard:?}");
    assert!(!heard.iter().any(|h| h.ends_with(":y") && h.starts_with("evento")), "{heard:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// «Borrar los datos» de un archivo borra lo suyo y lo de sus marcos, no lo de los demas; «Borrar
/// datos de navegacion», lo de todos.
#[test]
fn clearing_data_takes_the_files_too() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (dir, docs) = store_folder("borrar");
    let a = file_url(&docs.join("a.html"));
    let b = file_url(&docs.join("b.html"));
    let script = format!(
        "esperar_titulo listo 120\njs escribir(1, 'de-a')\nesperar_titulo paso-1 120\n\
         navegar {b}\nesperar_titulo listo 120\njs escribir(2, 'de-b')\nesperar_titulo paso-2 120\n\
         navegar {a}\nesperar_titulo listo 120\norden borrar_sitio\njs document.title = 'viejo'; location.reload()\nesperar_titulo listo 120\njs leer(3)\nesperar_titulo paso-3 120\nconsola consola.txt\n\
         navegar {b}\nesperar_titulo listo 120\njs leer(4)\nesperar_titulo paso-4 120\nconsola consola.txt\n\
         orden borrar_datos\ntecla ctrl+t\nnavegar {a}\nesperar_titulo listo 120\njs leer(5)\nesperar_titulo paso-5 120\nconsola consola.txt\nsalir\n"
    );
    run(&dir, a.clone(), &script);
    let heard = said(&dir);
    assert_eq!(lines(&heard, "3"), [",,,null"], "{heard:?}");
    assert_eq!(lines(&heard, "4"), ["de-b,de-b,de-b,null"], "{heard:?}");
    assert_eq!(lines(&heard, "5"), [",,,null"], "{heard:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- volver a pedir lo del disco ----

/// Si la pestana de delante quedo en una pagina de error (`informe`).
fn refused(dir: &Path, report: &str) -> bool {
    std::fs::read_to_string(dir.join(report)).unwrap_or_default().lines().any(|l| l.starts_with("pestana") && l.contains("vista=Error"))
}

/// Una pagina que es un enlace a `to` que la llena: se sigue con un clic, como lo hace el usuario.
fn link(title: &str, to: &str) -> String {
    format!("<!doctype html><title>{title}</title><a href='{to}' style='display:block;height:600px;font:200px serif'>ir</a>")
}

/// Con «todo el disco» quitado, lo que se leyo por el ajuste no vuelve a leerse al recargar, al ir
/// atras y adelante, al duplicar la pestana ni al reabrirla: el permiso se calcula otra vez.
#[test]
fn reload_and_history_ask_again_what_a_file_may_read() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let dir = folder("volver");
    let home = dir.join("usuario");
    let (docs, private) = (home.join("Downloads"), home.join("Documents"));
    put(docs.join("a.html"), link("en-a", "../Documents/b.html").as_bytes());
    put(private.join("b.html"), b"<!doctype html><title>en-b</title>");
    let read = |step: &str| format!("{step}esperar_titulo en-b 120\n");
    let gone = |step: &str, report: &str| format!("{step}esperar_error 120\ninforme {report}\n");
    // Con el ajuste puesto se vuelve a leer `b`, y se quita otra vez.
    let again = read("orden archivos_todo_el_disco\norden recargar\n") + "orden archivos_su_carpeta\n";
    let script = [
        "esperar_titulo en-a 180\n".into(),
        read("clic 200 300\n"),
        "orden archivos_su_carpeta\n".into(),
        gone("orden recargar\n", "r1.txt"),
        // La pagina de error tambien se recarga sin leerlo.
        "orden recargar\nesperar_carga\ninforme r2.txt\n".into(),
        "orden volver\nesperar_titulo en-a 120\n".into(),
        gone("orden avanzar\n", "r3.txt"),
        again.clone(),
        gone("js location.reload()\n", "r4.txt"),
        again.clone(),
        gone("orden duplicar\n", "r5.txt"),
        again,
        gone("tecla ctrl+w\ntecla ctrl+shift+t\n", "r6.txt"),
        "salir\n".into(),
    ]
    .concat();
    run_with(&dir, file_url(&docs.join("a.html")), &script, true);
    for report in ["r1.txt", "r2.txt", "r3.txt", "r4.txt", "r5.txt", "r6.txt"] {
        assert!(refused(&dir, report), "{report}: {:?}", std::fs::read_to_string(dir.join(report)));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lo que el usuario abrio a mano se recarga igual, y a lo que se llego desde ello, con la misma
/// carpeta de la primera vez.
#[test]
fn what_the_user_opened_still_reloads_with_its_folder() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let dir = folder("mano");
    let docs = dir.join("usuario").join("Downloads");
    let script = "<script src=x.js></script><script>document.title = 'a-' + window.V</script>";
    put(docs.join("a.html"), (link("cargando", "sub/c.html") + script).as_bytes());
    put(
        docs.join("sub").join("c.html"),
        b"<!doctype html><title>cargando</title><script src=../x.js></script><script>document.title = 'c-' + window.V</script>",
    );
    put(docs.join("x.js"), b"window.V = 1;");
    let again = |title: &str| {
        format!(
            "js document.title = 'viejo'\norden recargar\nesperar_titulo {title} 120\njs document.title = 'viejo'; location.reload()\nesperar_titulo {title} 120\n"
        )
    };
    let script = format!(
        "esperar_titulo a-1 180\n{a}clic 200 300\nesperar_titulo c-1 120\n{c}\
         orden volver\nesperar_titulo a-1 120\norden avanzar\nesperar_titulo c-1 120\n{c}salir\n",
        a = again("a-1"),
        c = again("c-1"),
    );
    run(&dir, file_url(&docs.join("a.html")), &script);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Lo mismo en un marco: ir adelante a un archivo que ya no puede leerse deja el marco vacio.
#[test]
fn history_in_a_frame_asks_again_too() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let dir = folder("marco-volver");
    let home = dir.join("usuario");
    let (docs, private) = (home.join("Downloads"), home.join("Documents"));
    // El titulo dice cuantas cargas lleva el marco y quien hablo desde la ultima.
    let top = "<!doctype html><title>cargando</title><script>let n = 0, said = 'nada'; onmessage = e => said = e.data; \
        function loaded() { document.title = 'c' + (++n) + '-' + said; said = 'nada'; }</script>\
        <body style='margin:0'><iframe src=f.html onload='loaded()' style='width:600px;height:600px;border:0'></iframe>";
    let tell = |who: &str| format!("<script>parent.postMessage('{who}', '*')</script>");
    put(docs.join("a.html"), top.as_bytes());
    put(docs.join("f.html"), (link("f", "../Documents/b.html") + &tell("f")).as_bytes());
    put(private.join("b.html"), format!("<!doctype html>{}", tell("b")).as_bytes());
    let script = "esperar_titulo c1-f 180\nclic 200 300\nesperar_titulo c2-b 120\n\
        orden archivos_su_carpeta\norden volver\nesperar_titulo c3-f 120\norden avanzar\nesperar_titulo c4-nada 120\nsalir\n";
    run_with(&dir, file_url(&docs.join("a.html")), script, true);
    let _ = std::fs::remove_dir_all(&dir);
}
