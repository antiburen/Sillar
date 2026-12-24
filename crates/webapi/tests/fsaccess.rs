//! `showOpenFilePicker`, `showDirectoryPicker` y los `FileSystem*Handle` desde los scripts
//! (`fsaccess.js`), con el navegador de mentira: lo que sale de la ventana y lo que se le
//! contesta a mano. Lo que se puede abrir se prueba en `rsm-fsaccess`; el recorrido entero en
//! `crates/browser/tests/file_access.rs`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use rsm_webapi::fsaccess::*;
use rsm_webapi::*;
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
    FsEntry { id, name: name.into(), directory }
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_pickers_are_only_for_secure_contexts_of_an_embedder_with_files() {
    const NAMES: &str = "[typeof showOpenFilePicker, typeof showDirectoryPicker, typeof FileSystemHandle, typeof FileSystemFileHandle, typeof FileSystemDirectoryHandle].join()";
    let (mut w, _) = open("https://example.test/", true);
    assert_eq!(js(&mut w, NAMES), "function,function,function,function,function");
    for (url, offered) in [("http://example.test/", true), ("https://example.test/", false)] {
        let (mut w, _) = open(url, offered);
        assert_eq!(js(&mut w, NAMES), "undefined,undefined,undefined,undefined,undefined");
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
        spy(['FileSystemHandle', 'FileSystemFileHandle', 'FileSystemDirectoryHandle', 'showOpenFilePicker', 'showDirectoryPicker']); ''",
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
        "directory carpeta a.txt sub true file a.txt a.txt 5 1 a.txt false granted denied NotAllowedError 1 b.txt AbortError SecurityError"
    );
    // Resolver una promesa con un objeto mira su `then`, como en cualquier navegador.
    let seen = js(&mut w, "String(seen)");
    let called: Vec<&str> = seen.split(',').filter(|s| !s.is_empty() && *s != "Object.prototype.then").collect();
    assert_eq!(called, Vec::<&str>::new());
}
