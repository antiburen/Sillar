//! `showOpenFilePicker`, `showSaveFilePicker`, `showDirectoryPicker` y lo que se escribe con ellos
//! de principio a fin, con la aplicacion en modo de
//! prueba: lo «elegido» lo inyecta la orden `elegir` (no se muestra ningun dialogo del sistema) y
//! la carpeta del usuario es una inventada junto al guion. La pagina sale de 127.0.0.1.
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

fn serve(mut s: TcpStream) -> Option<()> {
    let mut buf = Vec::new();
    let mut b = [0u8; 4096];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut b).ok().filter(|&n| n > 0)?;
        buf.extend_from_slice(&b[..n]);
    }
    // El navegador dice `Win32` en todas partes: si el disco distingue mayusculas lo dice la prueba.
    let page = PAGE.replace("DISCO_SIN_MAYUSCULAS", if cfg!(windows) { "true" } else { "false" });
    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", page.len());
    s.write_all(out.as_bytes()).and_then(|_| s.write_all(page.as_bytes())).ok()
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

const PAGE: &str = r#"<!DOCTYPE html><meta charset=utf-8><title>abrir</title><body style="margin:0;height:100vh">
<script>
const check = (name, got, want) => console.log((JSON.stringify(got) === JSON.stringify(want) ? 'bien ' : 'FALLO ') + name + ' ' + JSON.stringify(got));
let next = null;
document.body.addEventListener('click', () => { const f = next; next = null; if (f) f(); });
// Espera al clic del guion y llama a `f` dentro de el.
const click = (step, f) => new Promise((done, fail) => { next = () => f().then(done, fail); document.title = step; });
const failed = p => p.then(() => 'sin error', e => e.name);
const all = async it => { const out = []; for await (const v of it) out.push(v); return out; };
(async () => {
  check('interfaces', [typeof showOpenFilePicker, showOpenFilePicker.length, typeof showDirectoryPicker, typeof FileSystemFileHandle, typeof FileSystemDirectoryHandle.prototype[Symbol.asyncIterator]],
    ['function', 0, 'function', 'function', 'function']);
  check('sin gesto', await failed(showOpenFilePicker()), 'SecurityError');
  check('construir', (() => { try { new FileSystemFileHandle(); return 'sin error'; } catch (e) { return e.name; } })(), 'TypeError');

  check('cancelar', await click('p1-', () => failed(showOpenFilePicker())), 'AbortError');

  const [a] = await click('p2-', () => showOpenFilePicker({ types: [{ accept: { 'text/plain': ['.txt'] } }] }));
  check('archivo', [a.kind, a.name, a instanceof FileSystemFileHandle, a instanceof FileSystemHandle, String(a)], ['file', 'a.txt', true, true, '[object FileSystemFileHandle]']);
  const file = await a.getFile();
  check('contenido', [file.name, file.size, file.type, file instanceof File, await file.text()], ['a.txt', 5, 'text/plain', true, 'hola\n']);
  check('permiso', [await a.queryPermission(), await a.queryPermission({ mode: 'readwrite' })], ['granted', 'prompt']);
  check('igual', await a.isSameEntry(a), true);
  check('clonar', (() => { try { structuredClone(a); return 'sin error'; } catch (e) { return e.name; } })(), 'DataCloneError');

  const many = await click('p3-', () => showOpenFilePicker({ multiple: true }));
  check('varios', many.map(h => h.name), ['a.txt', 'b.png']);
  check('distintos', await many[0].isSameEntry(many[1]), false);
  check('mismo archivo, otra eleccion', await many[0].isSameEntry(a), true);

  check('carpeta rechazada', await click('p4-', () => failed(showDirectoryPicker())), 'AbortError');

  const dir = await click('p5-', () => showDirectoryPicker({ mode: 'readwrite' }));
  check('carpeta', [dir.kind, dir.name], ['directory', 'arbol']);
  check('claves', await all(dir.keys()), ['.oculto', 'sub', 'x.txt']);
  check('pares', (await all(dir)).map(([n, h]) => [n, h.name, h.kind]), [['.oculto', '.oculto', 'file'], ['sub', 'sub', 'directory'], ['x.txt', 'x.txt', 'file']]);
  check('valores', (await all(dir.values())).map(h => h.kind), ['file', 'directory', 'file']);
  const sub = await dir.getDirectoryHandle('sub');
  const y = await sub.getFileHandle('y.txt');
  check('dentro', await (await y.getFile()).text(), 'igriega');
  check('resolve', [await dir.resolve(y), await dir.resolve(dir), await sub.resolve(dir), await dir.resolve(a)], [['sub', 'y.txt'], [], null, null]);
  // Donde el disco distingue mayusculas, otro nombre es otra entrada: no la hay.
  if (DISCO_SIN_MAYUSCULAS) check('mismo por dos caminos', await (await dir.getDirectoryHandle('SUB')).isSameEntry(sub), true);
  else check('otras mayusculas', await failed(dir.getDirectoryHandle('SUB')), 'NotFoundError');
  check('errores', [
    await failed(dir.getFileHandle('nada')), await failed(dir.getFileHandle('sub')), await failed(dir.getDirectoryHandle('x.txt')),
    await failed(dir.getFileHandle('..')), await failed(dir.getFileHandle('a/b')),
  ], ['NotFoundError', 'TypeMismatchError', 'TypeMismatchError', 'TypeError', 'TypeError']);

  check('vetado', await click('p6-', () => failed(showOpenFilePicker())), 'AbortError');

  // Guardar: lo que hubiera queda vacio y nada cambia hasta cerrar el escritor.
  const saved = await click('p7-', () => showSaveFilePicker({ suggestedName: 'guardado.txt' }));
  check('guardar', [saved.kind, saved.name, await saved.queryPermission({ mode: 'readwrite' }), (await saved.getFile()).size], ['file', 'guardado.txt', 'granted', 0]);
  const out = await saved.createWritable();
  check('flujo', [out instanceof FileSystemWritableFileStream, out instanceof WritableStream, out.locked], [true, true, false]);
  await out.write('hola ');
  await out.write({ type: 'write', position: 2, data: new TextEncoder().encode('X') });
  await out.seek(5);
  await out.write(await a.getFile());
  await out.truncate(8);
  await out.write(new Blob(['!']));
  check('sin cerrar', (await saved.getFile()).size, 0);
  await out.close();
  check('guardado', await (await saved.getFile()).text(), 'hoXa hol!');
  const kept = await saved.createWritable({ keepExistingData: true });
  await kept.write('H');
  await kept.abort();
  check('abortado', await (await saved.getFile()).text(), 'hoXa hol!');
  const again = await saved.createWritable({ keepExistingData: true });
  await again.write('H');
  await again.close();
  check('conservando', await (await saved.getFile()).text(), 'HoXa hol!');
  const piped = await saved.createWritable();
  await new Blob(['por ', 'tuberia']).stream().pipeTo(piped);
  check('tuberia', await (await saved.getFile()).text(), 'por tuberia');

  // En la carpeta abierta para escribir.
  const made = await dir.getFileHandle('nuevo.txt', { create: true });
  const w = await made.createWritable();
  await w.write('nuevo');
  await w.close();
  const inner = await dir.getDirectoryHandle('nueva', { create: true });
  await inner.getFileHandle('z.txt', { create: true });
  check('creados', [await (await made.getFile()).text(), await all(inner.keys())], ['nuevo', ['z.txt']]);
  check('borrar', [
    await failed(dir.removeEntry('nueva')), await failed(dir.removeEntry('nueva', { recursive: true })),
    await failed(dir.removeEntry('x.txt')), await failed(dir.removeEntry('x.txt')),
  ], ['InvalidModificationError', 'sin error', 'sin error', 'NotFoundError']);
  const git = await sub.getDirectoryHandle('.git');
  const config = await git.getFileHandle('config');
  check('repositorio', [
    await failed(config.createWritable()), await failed(git.getFileHandle('hooks', { create: true })), await failed(sub.removeEntry('.git', { recursive: true })),
    await failed(git.getFileHandle('index', { create: true })), await failed(dir.getFileHandle('malo.lnk', { create: true })), await failed(dir.getFileHandle('malo.scr', { create: true })),
  ], ['NotAllowedError', 'NotAllowedError', 'NotAllowedError', 'sin error', 'TypeError', 'TypeError']);

  // Lo abierto para leer se puede cambiar si el usuario dice que si.
  check('pide permiso', await click('p8-', () => a.requestPermission({ mode: 'readwrite' })), 'granted');
  const change = await a.createWritable();
  await change.write('cambiado');
  await change.close();
  check('cambiado', [await a.queryPermission({ mode: 'readwrite' }), await (await a.getFile()).text()], ['granted', 'cambiado']);

  check('no se guarda', await click('p9-', () => failed(showSaveFilePicker())), 'AbortError');
  document.title = 'fin-';
})().catch(e => console.log('FALLO ' + e));
</script>"#;

#[test]
fn files_and_folders_chosen_by_script_are_read_without_leaving_them() {
    let dir = std::env::temp_dir().join(format!("sillar-abrir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("arbol").join("sub")).unwrap();
    std::fs::create_dir_all(dir.join("usuario").join(".ssh")).unwrap();
    std::fs::write(dir.join("usuario").join(".ssh").join("clave"), "secreta").unwrap();
    for (name, bytes) in [("a.txt", &b"hola\n"[..]), ("b.png", &[137, 80, 78, 71][..])] {
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write(dir.join("arbol").join(".oculto"), "punto").unwrap();
    std::fs::write(dir.join("arbol").join("x.txt"), "equis").unwrap();
    std::fs::write(dir.join("arbol").join("sub").join("y.txt"), "igriega").unwrap();
    std::fs::create_dir_all(dir.join("arbol").join("sub").join(".git")).unwrap();
    std::fs::write(dir.join("arbol").join("sub").join(".git").join("config"), "[core]").unwrap();
    std::fs::write(dir.join("guardado.txt"), "lo de antes, que la pagina no ve").unwrap();
    let port = server();
    // La pregunta antes de dar una carpeta parte de Cancelar: el primer Intro la rechaza.
    let script = format!(
        "navegar http://127.0.0.1:{port}/\nesperar_carga\n\
         esperar_titulo p1- 120\nclic 450 400\n\
         esperar_titulo p2- 120\nelegir a.txt\nclic 450 400\n\
         esperar_titulo p3- 120\nelegir a.txt|b.png\nclic 450 400\n\
         esperar_titulo p4- 120\nelegir arbol\nclic 450 400\nesperar_dialogo 120\nreloj 500\ntecla enter\n\
         esperar_titulo p5- 120\nelegir arbol\nclic 450 400\nesperar_dialogo 120\nreloj 500\ninforme informe.txt\nclic_pregunta permitir\n\
         esperar_titulo p6- 240\nelegir usuario/.ssh/clave\nclic 450 400\nesperar_dialogo 120\nreloj 500\ninforme aviso.txt\ntecla enter\n\
         esperar_titulo p7- 120\nelegir guardado.txt\nclic 450 400\n\
         esperar_titulo p8- 120\nclic 450 400\nesperar_dialogo 120\nreloj 500\ninforme cambiar.txt\nclic_pregunta permitir\n\
         esperar_titulo p9- 120\nelegir usuario/.ssh/nueva\nclic 450 400\nesperar_dialogo 120\nreloj 500\ntecla enter\n\
         esperar_titulo fin- 120\nconsola consola.txt\nsalir\n"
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
    let (console, report, notice, log) = (text("consola.txt"), text("informe.txt"), text("aviso.txt"), text("prueba.log"));
    let written = (text("guardado.txt"), text("a.txt"), text("guardado.txt:Zone.Identifier"), text("arbol/sub/.git/config"));
    let left: Vec<_> =
        std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().starts_with('~')).collect();
    let journal = std::fs::read_dir(dir.join("perfil").join("escrituras")).map_or(0, Iterator::count);
    let unmade = !dir.join("usuario").join(".ssh").join("nueva").exists();
    let asked = text("cambiar.txt");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((written.0.as_str(), written.1.as_str(), written.3.as_str()), ("por tuberia", "cambiado", "[core]"), "{console}\n{log}");
    if cfg!(windows) {
        assert!(written.2.contains("ZoneId=3"), "lo guardado viene de internet: {:?}", written.2);
    }
    assert!(left.is_empty() && journal == 0 && unmade, "{left:?} {journal}");
    assert!(asked.lines().any(|l| l.contains("dialogo=true") && l.contains("a.txt")), "{asked}");
    let all = format!("{console}\n{report}\n{notice}\n{log}");
    assert_eq!(code, 0, "{all}");
    assert!(!console.contains("FALLO"), "{all}");
    assert_eq!(console.matches("bien ").count(), 35, "{all}");
    assert!(report.lines().any(|l| l.contains("dialogo=true") && l.contains("arbol")), "{report}");
    assert!(notice.lines().any(|l| l.contains("dialogo=true")), "{notice}");
}
