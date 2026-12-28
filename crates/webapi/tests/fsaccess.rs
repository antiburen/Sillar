//! `showOpenFilePicker`, `showDirectoryPicker` y los `FileSystem*Handle` desde los scripts
//! (`fsaccess.js`), con el navegador de mentira: lo que sale de la ventana y lo que se le
//! contesta a mano. Lo que se puede abrir se prueba en `sillar-fsaccess`; el recorrido entero en
//! `crates/browser/tests/file_access.rs`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::fsaccess::*;
use sillar_webapi::*;
use std::cell::Cell;
use std::rc::Rc;

const HTML: &str = "<!DOCTYPE html><html><head></head><body></body></html>";

fn open(url: &str, offered: bool) -> (Window, Rc<Shared>) {
    let shared = Rc::new(Shared { seed: Cell::new(1), ..Default::default() });
    shared.file_system.set(offered);
    window_with_shared(HTML, WindowOptions { url: url.into(), ..Default::default() }, shared)
}

fn click(w: &mut Window) {
    let data = MouseData { client_x: 1.0, client_y: 1.0, detail: 1, ..Default::default() };
    w.dispatch_event(None, TrustedEvent::Mouse { kind: "click".into(), data });
}

/// Contesta la ultima peticion, que ha de ser `expected`, y corre lo que desencadena.
fn answer(w: &mut Window, sh: &Shared, expected: FsCall, answer: FsAnswer) {
    w.run_tasks(100);
    let (number, last) = {
        let calls = sh.fs_calls.borrow();
        (calls.len() as u32, calls.last().cloned())
    };
    assert_eq!(last, Some(expected));
    w.fs_answer(number, answer);
    w.run_tasks(100);
}

fn entry(id: u64, name: &str, directory: bool) -> FsEntry {
    FsEntry { id, name: name.into(), directory, size: 0, modified: 0 }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_pickers_are_only_for_secure_contexts_of_an_embedder_with_files() {
    const NAMES: &str = "[typeof showOpenFilePicker, typeof showSaveFilePicker, typeof showDirectoryPicker, typeof FileSystemHandle, typeof FileSystemFileHandle, typeof FileSystemDirectoryHandle, typeof FileSystemWritableFileStream].join()";
    let (mut w, _) = open("https://example.test/", true);
    assert_eq!(js(&mut w, NAMES), "function,function,function,function,function,function,function");
    for (url, offered) in [("http://example.test/", true), ("https://example.test/", false)] {
        let (mut w, _) = open(url, offered);
        assert_eq!(js(&mut w, NAMES), "undefined,undefined,undefined,undefined,undefined,undefined,undefined");
    }
}

#[test]
fn the_script_of_the_pickers_uses_nothing_of_the_page() {
    let traps = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/common/traps.js")).unwrap();
    let (mut w, sh) = open("https://example.test/", true);
    js(&mut w, &traps);
    // `then` de fabrica, atado antes de las trampas y sin anotar: lo que hace el codigo de la
    // prueba no cuenta.
    js(
        &mut w,
        "var out = '', dir, file, it;
        const raw = Function.prototype.call.bind(Promise.prototype.then);
        const then = (p, ok, no) => { on = false; raw(p, ok, no); on = true; };
        spy(['FileSystemHandle', 'FileSystemFileHandle', 'FileSystemDirectoryHandle', 'FileSystemWritableFileStream', 'showOpenFilePicker',
            'showSaveFilePicker', 'showDirectoryPicker']); ''",
    );
    click(&mut w);
    js(&mut w, "then(showDirectoryPicker(), d => { dir = d; out += d.kind + ' ' + d.name + ' '; }); ''");
    answer(&mut w, &sh, FsCall::OpenDirectory { write: false }, FsAnswer::Picked(vec![entry(7, "carpeta", true)]));
    js(&mut w, "it = dir.keys(); then(it.next(), r => { out += r.value + ' '; }); ''");
    let listed = vec![entry(0, "a.txt", false), entry(0, "sub", true)];
    answer(&mut w, &sh, FsCall::List { root: 7, path: vec![] }, FsAnswer::Entries { entries: listed, more: false });
    js(&mut w, "then(it.next(), r => { out += r.value + ' '; }); then(it.next(), r => { out += r.done + ' '; }); ''");
    w.run_tasks(100);
    js(&mut w, "then(dir.getFileHandle('a.txt'), f => { file = f; out += f.kind + ' ' + f.name + ' '; }); ''");
    let child = FsCall::Child { root: 7, path: vec![], name: "a.txt".into(), directory: false };
    answer(&mut w, &sh, child, FsAnswer::Found);
    // Los de `File` si estan envueltos: se leen sin anotar.
    js(&mut w, "then(file.getFile(), f => { on = false; out += f.name + ' ' + f.size + ' '; on = true; }); ''");
    let chosen = ChosenFile { id: 3, name: "a.txt".into(), relative: String::new(), size: 5, modified: 0.0, mime: "text/plain".into() };
    answer(&mut w, &sh, FsCall::File { root: 7, path: names(&["a.txt"]) }, FsAnswer::File(chosen));
    js(&mut w, "then(dir.resolve(file), p => { out += p.length + ' ' + p[0] + ' '; }); ''");
    let relate = FsCall::Relate { root: 7, path: vec![], other: 7, other_path: names(&["a.txt"]) };
    answer(&mut w, &sh, relate, FsAnswer::Relation(Some(names(&["a.txt"]))));
    js(
        &mut w,
        "then(dir.isSameEntry(file), v => { out += v + ' '; });
        then(file.queryPermission(), v => { out += v + ' '; });
        then(file.requestPermission({ mode: 'readwrite' }), v => { out += v + ' '; });
        then(dir.getDirectoryHandle('nueva', { create: true }), null, e => { out += e.name + ' '; }); ''",
    );
    w.run_tasks(100);
    click(&mut w);
    js(&mut w, "then(showOpenFilePicker({ multiple: true }), h => { out += h.length + ' ' + h[0].name + ' '; }); ''");
    let open_file = || FsCall::OpenFile { multiple: true, accept: String::new() };
    answer(&mut w, &sh, open_file(), FsAnswer::Picked(vec![entry(9, "b.txt", false)]));
    click(&mut w);
    js(&mut w, "then(showOpenFilePicker(), null, e => { out += e.name + ' '; }); ''");
    let one = FsCall::OpenFile { multiple: false, accept: String::new() };
    answer(&mut w, &sh, one, FsAnswer::Failed(FsError::Abort));
    // Sin pulsacion no hay selector.
    js(&mut w, "then(showDirectoryPicker(), null, e => { out += e.name; }); ''");
    w.run_tasks(100);
    assert_eq!(
        js(&mut w, "on = false; out"),
        "directory carpeta a.txt sub true file a.txt a.txt 5 1 a.txt false granted NotAllowedError 1 b.txt AbortError SecurityError"
    );
    // Escribir: preguntar, abrir un escritor, escribir, moverse, cortar y cerrar.
    js(&mut w, "out = ''; on = true; var ws; ''");
    click(&mut w);
    js(&mut w, "then(file.requestPermission({ mode: 'readwrite' }), v => { out += v + ' '; }); ''");
    answer(&mut w, &sh, FsCall::Grant { root: 7 }, FsAnswer::Found);
    js(&mut w, "then(file.createWritable(), s => { ws = s; out += 'escritor '; }); ''");
    answer(&mut w, &sh, FsCall::Writer { root: 7, path: names(&["a.txt"]), keep: false, exclusive: false }, FsAnswer::Writer { writer: 4, size: 0 });
    let written = |offset: u64, data: &[u8]| FsCall::Write { writer: 4, offset, data: data.to_vec() };
    js(&mut w, "then(ws.write('hola'), () => { out += '1 '; }); ''");
    answer(&mut w, &sh, written(0, b"hola"), FsAnswer::Found);
    js(&mut w, "on = false; var u = new Uint8Array([65]); on = true; then(ws.seek(1), () => { out += '2 '; }); then(ws.write(u), () => { out += '3 '; }); ''");
    answer(&mut w, &sh, written(1, b"A"), FsAnswer::Found);
    js(&mut w, "then(ws.truncate(2), () => { out += '4 '; }); ''");
    answer(&mut w, &sh, FsCall::Truncate { writer: 4, size: 2 }, FsAnswer::Found);
    js(&mut w, "then(ws.write({ type: 'write', position: 5, data: 'x' }), () => { out += '5 '; }); ''");
    answer(&mut w, &sh, written(5, b"x"), FsAnswer::Found);
    js(&mut w, "then(ws.close(), () => { out += 'cerrado '; }); ''");
    answer(&mut w, &sh, FsCall::Commit { writer: 4 }, FsAnswer::Found);
    js(&mut w, "then(dir.getDirectoryHandle('nueva', { create: true }), d => { out += d.name + ' '; }); ''");
    answer(&mut w, &sh, FsCall::Create { root: 7, path: vec![], name: "nueva".into(), directory: true }, FsAnswer::Found);
    js(&mut w, "then(dir.removeEntry('sub', { recursive: true }), () => { out += 'borrado '; }); ''");
    answer(&mut w, &sh, FsCall::Remove { root: 7, path: vec![], name: "sub".into(), recursive: true }, FsAnswer::Found);
    js(&mut w, "then(dir.removeEntry('x'), null, e => { out += e.name + ' '; }); ''");
    let remove = FsCall::Remove { root: 7, path: vec![], name: "x".into(), recursive: false };
    answer(&mut w, &sh, remove, FsAnswer::Failed(FsError::InvalidModification));
    click(&mut w);
    js(&mut w, "then(showSaveFilePicker({ suggestedName: 'n.txt' }), h => { out += h.kind + ' ' + h.name + ' '; file = h; }); ''");
    answer(&mut w, &sh, FsCall::OpenSave { suggested: "n.txt".into(), accept: String::new() }, FsAnswer::Picked(vec![entry(11, "n.txt", false)]));
    // Un fallo al escribir rompe el flujo y descarta lo escrito.
    // Con `mode` propio: sin el, se leeria el de `Object.prototype`, como hace cualquier navegador al
    // convertir un diccionario de la pagina.
    js(&mut w, "then(file.createWritable({ keepExistingData: true, mode: 'siloed' }), s => { ws = s; out += 'otro '; }); ''");
    answer(&mut w, &sh, FsCall::Writer { root: 11, path: vec![], keep: true, exclusive: false }, FsAnswer::Writer { writer: 5, size: 0 });
    js(&mut w, "then(ws.write('z'), null, e => { out += e.name + ' '; }); ''");
    answer(&mut w, &sh, FsCall::Write { writer: 5, offset: 0, data: b"z".to_vec() }, FsAnswer::Failed(FsError::Quota));
    answer(&mut w, &sh, FsCall::Discard { writer: 5 }, FsAnswer::Found);
    js(&mut w, "then(ws.write('z'), null, e => { out += e.name; }); ''");
    w.run_tasks(100);
    assert_eq!(
        js(&mut w, "on = false; out"),
        "granted escritor 1 2 3 4 5 cerrado nueva borrado InvalidModificationError file n.txt otro QuotaExceededError QuotaExceededError"
    );
    // Resolver una promesa con un objeto mira su `then`, como en cualquier navegador.
    let seen = js(&mut w, "String(seen)");
    let called: Vec<&str> = seen.split(',').filter(|s| !s.is_empty() && *s != "Object.prototype.then").collect();
    assert_eq!(called, Vec::<&str>::new());
}

/// Lo que un worker ve por un manejador sincrono que no comparte: lo escrito se lee enseguida, y el
/// fallo de una escritura que no se espero sale una vez, con el tipo que manda la norma.
#[test]
fn a_write_that_was_not_waited_for_fails_once_at_the_next_call_that_can_tell_it() {
    let (mut w, sh) = window();
    *sh.threads.origin_file.lock().unwrap() = Some(OriginFile::default());
    let src = format!(
        r#"
        const t = f => {{ try {{ const r = f(); return r === undefined ? 'ok' : String(r); }} catch (e) {{ return e.name; }} }};
        onmessage = async () => {{
          const root = await navigator.storage.getDirectory();
          const h = await (await root.getFileHandle('f', {{ create: true }})).createSyncAccessHandle();
          const bytes = (...b) => new Uint8Array(b);
          const read = () => {{ const b = new Uint8Array(8); h.read(b, {{ at: 0 }}); return b.join(); }};
          const out = [];
          out.push(t(() => h.write(bytes(1, 2, 3, 4, 5, 6, 7, 8), {{ at: 0 }})), read());
          out.push(t(() => h.write(bytes(9, 9), {{ at: 2 }})), read(), t(() => h.getSize()));
          // Sin sitio en disco: la escritura vuelve, y lo dice el siguiente `flush`, una vez.
          out.push(t(() => h.write(bytes({FULL}), {{ at: 0 }})), t(() => h.flush()), t(() => h.flush()), read());
          // El navegador la rechaza: lo dice la siguiente `write` que ya lo sepa, que no escribe.
          out.push(t(() => h.write(bytes({BROKEN}), {{ at: 0 }})), t(() => h.truncate(8)));
          out.push(t(() => h.write(bytes(7), {{ at: 7 }})), t(() => h.write(bytes(7), {{ at: 7 }})), read());
          // Alargando se espera: el error es de esa llamada y el tamano no cambia.
          out.push(t(() => h.write(bytes({FULL}), {{ at: 8 }})), t(() => h.getSize()));
          h.write(bytes({FULL}), {{ at: 0 }});
          out.push(t(() => h.close()), t(() => h.getSize()));
          postMessage(out.join('|'));
        }};"#
    );
    js(
        &mut w,
        &format!(
            "window.log = []; const w = new Worker(URL.createObjectURL(new Blob([{src:?}], {{ type: 'text/javascript' }}))); w.onmessage = e => log.push(e.data); w.postMessage(1);"
        ),
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while js(&mut w, "log.length") == "0" {
        assert!(std::time::Instant::now() < end, "{:?}", sh.console.borrow());
        std::thread::sleep(std::time::Duration::from_millis(5));
        w.run_tasks(100);
    }
    let want = [
        "8",
        "1,2,3,4,5,6,7,8",
        "2",
        "1,2,9,9,5,6,7,8",
        "8",
        "1",
        "QuotaExceededError",
        "ok",
        "1,2,9,9,5,6,7,8",
        "1",
        "ok",
        "InvalidStateError",
        "1",
        "1,2,9,9,5,6,7,7",
        "QuotaExceededError",
        "8",
        "ok",
        "InvalidStateError",
    ];
    assert_eq!(js(&mut w, "log[0]"), want.join("|"));
    assert!(sh.threads.origin_file.lock().unwrap().as_ref().unwrap().posts >= 4);
}
