use crate::Client;
use crate::OriginKey;
use crate::engine::{Answer, Engine, Limits, MAX_DEFERRED, Reply};
use crate::sealed::RECORD;
use sillar_protocol::{Bytes, FsAnswer, FsCall, FsError};
use sillar_store::Cipher;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const ME: Client = Client { host: 1, page: 1, doc: 1 };
const OTHER: Client = Client { host: 2, page: 2, doc: 2 };

/// Una carpeta propia que se borra al soltarla.
struct Dir(PathBuf);
impl Dir {
    fn new() -> Dir {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("sillar-opfs-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Dir(dir)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(origin: &str) -> OriginKey {
    ("https://site.test".into(), origin.into())
}

fn names(path: &[&str]) -> Vec<String> {
    path.iter().map(|s| s.to_string()).collect()
}

/// Hace la llamada, corre los trabajos y devuelve las respuestas.
fn run(e: &mut Engine, client: Client, call: FsCall) -> Vec<Reply> {
    e.call(client, &key("https://a.test"), 1, call);
    while let Some((host, job)) = e.jobs.pop() {
        let done = job();
        e.finish(host, done);
    }
    std::mem::take(&mut e.out)
}

fn one(e: &mut Engine, call: FsCall) -> FsAnswer {
    let mut replies = run(e, ME, call);
    assert_eq!(replies.len(), 1);
    match replies.remove(0).answer {
        Answer::Msg(m) => m,
        Answer::File { chosen, .. } => panic!("archivo {chosen:?}"),
    }
}

fn failed(e: &mut Engine, call: FsCall) -> FsError {
    match one(e, call) {
        FsAnswer::Failed { why } => why,
        other => panic!("{other:?}"),
    }
}

fn found(e: &mut Engine, call: FsCall) {
    assert_eq!(one(e, call), FsAnswer::Found {});
}

fn create(path: &[&str], name: &str, directory: bool) -> FsCall {
    FsCall::Create { root: 0, path: names(path), name: name.into(), directory }
}

fn remove(path: &[&str], name: &str, recursive: bool) -> FsCall {
    FsCall::Remove { root: 0, path: names(path), name: name.into(), recursive }
}

fn list(e: &mut Engine, path: &[&str]) -> Vec<(String, bool)> {
    match one(e, FsCall::List { root: 0, path: names(path) }) {
        FsAnswer::Entries { entries, more: false } => entries.into_iter().map(|e| (e.name, e.directory)).collect(),
        other => panic!("{other:?}"),
    }
}

fn writer(e: &mut Engine, path: &[&str], keep: bool) -> u64 {
    match one(e, FsCall::Writer { root: 0, path: names(path), keep, exclusive: false }) {
        FsAnswer::Writer { writer, .. } => writer,
        other => panic!("{other:?}"),
    }
}

fn write(e: &mut Engine, writer: u64, offset: u64, data: &[u8]) {
    found(e, FsCall::Write { writer, offset, data: Bytes(data.to_vec()) });
}

fn save(e: &mut Engine, path: &[&str], data: &[u8]) {
    let w = writer(e, path, false);
    write(e, w, 0, data);
    found(e, FsCall::Commit { writer: w });
}

/// Lo que lee un `File` de la pagina.
fn whole(chosen: &sillar_files::Chosen) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let content = chosen.source.content.as_ref().unwrap();
    content.open(0).ok_or(std::io::ErrorKind::NotFound)?.read_to_end(&mut out)?;
    assert_eq!(out.len() as u64, chosen.source.size);
    Ok(out)
}

fn read(e: &mut Engine, path: &[&str]) -> Vec<u8> {
    let mut replies = run(e, ME, FsCall::File { root: 0, path: names(path) });
    match replies.remove(0).answer {
        Answer::File { chosen, .. } => whole(&chosen).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn open(e: &mut Engine, path: &[&str], mode: u8) -> u64 {
    match one(e, FsCall::AccessOpen { path: names(path), mode }) {
        FsAnswer::Access { handle, .. } => handle,
        other => panic!("{other:?}"),
    }
}

fn disk(dir: &Path) -> Engine {
    Engine::disk(dir, None, Limits::default())
}

/// Los archivos de datos y temporales que hay en el disco.
fn files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            out.push(f.file_name().to_string_lossy().into_owned());
        }
    }
    out.sort();
    out
}

fn tree_and_writers(e: &mut Engine) {
    found(e, create(&[], "d", true));
    found(e, create(&["d"], "a.txt", false));
    found(e, create(&["d"], "a.txt", false));
    assert_eq!(failed(e, create(&["d"], "a.txt", true)), FsError::TypeMismatch);
    assert_eq!(failed(e, create(&["x"], "a", false)), FsError::NotFound);
    for bad in ["", ".", "..", "a/b", "a\\b"] {
        assert_eq!(failed(e, create(&[], bad, false)), FsError::Name, "{bad:?}");
    }
    // Nombres que el sistema de archivos no admitiria: solo estan en el indice.
    for odd in ["con", "A:B", "a*?<>|\"", "punto.", "espacio ", "\0", "a.TXT", "A.txt"] {
        found(e, create(&[], odd, false));
        found(e, FsCall::Child { root: 0, path: vec![], name: odd.into(), directory: false });
    }
    assert_eq!(list(e, &[]).len(), 9);
    assert_eq!(list(e, &["d"]), [("a.txt".to_string(), false)]);
    save(e, &["d", "a.txt"], b"hola");
    assert_eq!(read(e, &["d", "a.txt"]), b"hola");
    // Lo escrito no se ve hasta cerrar; `keep` parte de lo que habia.
    let w = writer(e, &["d", "a.txt"], true);
    write(e, w, 4, b" mundo");
    assert_eq!(read(e, &["d", "a.txt"]), b"hola");
    assert_eq!(failed(e, remove(&["d"], "a.txt", false)), FsError::NoModification);
    assert_eq!(failed(e, remove(&[], "d", true)), FsError::NoModification);
    found(e, FsCall::Commit { writer: w });
    assert_eq!(read(e, &["d", "a.txt"]), b"hola mundo");
    assert_eq!(failed(e, FsCall::Commit { writer: w }), FsError::InvalidState);
    // Descartado no cambia nada.
    let w = writer(e, &["d", "a.txt"], false);
    write(e, w, 2, b"zz");
    found(e, FsCall::Discard { writer: w });
    assert_eq!(read(e, &["d", "a.txt"]), b"hola mundo");
    assert_eq!(failed(e, remove(&[], "d", false)), FsError::InvalidModification);
    assert_eq!(failed(e, remove(&[], "nada", false)), FsError::NotFound);
}

#[test]
fn a_renderer_that_does_not_wait_does_not_pile_up_work_in_other_threads() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    found(&mut e, create(&[], "f", false));
    let h = open(&mut e, &["f"], 0);
    access_write(&mut e, h, 0, b"abc");
    let flush = |e: &mut Engine| e.call(ME, &key("https://a.test"), 1, FsCall::AccessFlush { handle: h });
    for _ in 0..MAX_DEFERRED {
        flush(&mut e);
    }
    assert_eq!((e.jobs.len(), e.out.len()), (MAX_DEFERRED, 0));
    // El siguiente no va a otro hilo: se rechaza.
    flush(&mut e);
    assert_eq!(e.jobs.len(), MAX_DEFERRED);
    assert!(matches!(e.out.pop().map(|r| r.answer), Some(Answer::Msg(FsAnswer::Failed { why: FsError::Quota }))));
    // Al acabar los de antes, vuelve a haber sitio.
    for (host, job) in std::mem::take(&mut e.jobs) {
        let done = job();
        e.finish(host, done);
    }
    e.out.clear();
    found(&mut e, FsCall::AccessFlush { handle: h });
}

#[test]
fn what_is_removed_or_replaced_is_no_longer_read() {
    let dir = Dir::new();
    for mut e in [disk(&dir.0), Engine::memory(Limits::default())] {
        let taken = |e: &mut Engine| {
            found(e, create(&[], "f", false));
            save(e, &["f"], b"abc");
            match run(e, ME, FsCall::File { root: 0, path: names(&["f"]) }).remove(0).answer {
                Answer::File { chosen, .. } => chosen,
                other => panic!("{other:?}"),
            }
        };
        // Quitado: aunque los datos sigan en el disco un momento, la copia ya no se lee.
        let old = taken(&mut e);
        assert_eq!(whole(&old).unwrap(), b"abc");
        found(&mut e, remove(&[], "f", false));
        assert!(whole(&old).is_err());
        // Sustituido por otro escritor, lo mismo.
        let old = taken(&mut e);
        save(&mut e, &["f"], b"xyz");
        assert!(whole(&old).is_err());
        // Sin lo de antes que conservar, escribir en uno quitado lo vuelve a crear.
        found(&mut e, remove(&[], "f", false));
        let kept = FsCall::Writer { root: 0, path: names(&["f"]), keep: true, exclusive: false };
        assert_eq!(failed(&mut e, kept), FsError::NotFound);
        assert_eq!(list(&mut e, &[]), vec![]);
        save(&mut e, &["f"], b"de nuevo");
        assert_eq!(read(&mut e, &["f"]), b"de nuevo");
        // `remove()` de la raiz la vacia sin pedir `recursive`.
        found(&mut e, create(&[], "d", true));
        found(&mut e, create(&["d"], "x", false));
        found(&mut e, remove(&[], "", false));
        assert_eq!(list(&mut e, &[]), vec![]);
    }
}

#[test]
fn the_tree_and_the_writers_on_disk_and_in_memory() {
    let dir = Dir::new();
    tree_and_writers(&mut disk(&dir.0));
    tree_and_writers(&mut Engine::memory(Limits::default()));
}

#[test]
fn what_was_saved_is_there_again_and_nothing_else() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    found(&mut e, create(&[], "d", true));
    save(&mut e, &["d", "f"], b"uno");
    save(&mut e, &["d", "f"], b"dos");
    found(&mut e, create(&[], "gone", false));
    found(&mut e, remove(&[], "gone", false));
    // A medio escribir al cortarse.
    let w = writer(&mut e, &["d", "f"], false);
    write(&mut e, w, 0, b"tres");
    std::mem::forget(e);
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["d", "f"]), b"dos");
    assert_eq!(list(&mut e, &[]), [("d".to_string(), true)]);
    assert_eq!(files(&dir.0).iter().filter(|f| *f != "index").count(), 1, "sin restos: {:?}", files(&dir.0));
}

#[test]
fn a_cut_record_keeps_what_was_before_and_a_broken_index_is_set_aside() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["f"], b"uno");
    drop(e);
    let origin = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
    let index = origin.join("index");
    let whole = std::fs::read(&index).unwrap();
    let mut cut = whole.clone();
    cut.extend_from_slice(&[200, 0, 0, 0, 1, 2, 3]);
    std::fs::write(&index, &cut).unwrap();
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["f"]), b"uno");
    drop(e);
    // Estropeado: se deja como esta y el origen empieza en otra carpeta.
    std::fs::write(&index, b"otra cosa").unwrap();
    let mut e = disk(&dir.0);
    assert_eq!(list(&mut e, &[]), []);
    save(&mut e, &["g"], b"nuevo");
    assert_eq!(std::fs::read(&index).unwrap(), b"otra cosa");
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
    // El indice, sus datos y la copia que se guardo al recortar la cola.
    assert_eq!(std::fs::read_dir(&origin).unwrap().count(), 3, "sus datos siguen ahi");
    // Borrar los datos del origen se lo lleva todo.
    e.forget(&key("https://a.test"));
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().filter(|d| d.as_ref().unwrap().path().is_dir()).count(), 0);
}

struct Refuses(std::sync::atomic::AtomicBool);
impl Cipher for Refuses {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        Some(plain.iter().map(|b| b ^ 0x5a).collect())
    }
    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        (!self.0.load(Ordering::Relaxed)).then(|| sealed.iter().map(|b| b ^ 0x5a).collect())
    }
}

#[test]
fn an_index_that_cannot_be_read_now_is_neither_emptied_nor_written_over() {
    let dir = Dir::new();
    let cipher = Arc::new(Refuses(Default::default()));
    let mut e = Engine::disk(&dir.0, Some(cipher.clone()), Limits::default());
    save(&mut e, &["f"], b"uno");
    drop(e);
    let before = files(&dir.0);
    cipher.0.store(true, Ordering::Relaxed);
    let mut e = Engine::disk(&dir.0, Some(cipher.clone()), Limits::default());
    assert_eq!(failed(&mut e, FsCall::List { root: 0, path: vec![] }), FsError::NotReadable);
    assert_eq!(failed(&mut e, create(&[], "g", false)), FsError::NotReadable);
    assert_eq!(files(&dir.0), before);
    cipher.0.store(false, Ordering::Relaxed);
    assert_eq!(read(&mut e, &["f"]), b"uno");
    // Los nombres van sellados en el indice.
    let origin = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
    let index = std::fs::read(origin.join("index")).unwrap();
    assert!(!index.windows(14).any(|w| w == b"https://a.test"));
}

#[test]
fn an_index_of_a_later_format_is_left_as_it_is() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["f"], b"uno");
    drop(e);
    let origin = folders(&dir.0).remove(0);
    let index = origin.join("index");
    let mut newer = std::fs::read(&index).unwrap();
    newer[7] = 2;
    std::fs::write(&index, &newer).unwrap();
    let before = files(&dir.0);
    let mut e = disk(&dir.0);
    assert_eq!(failed(&mut e, FsCall::List { root: 0, path: vec![] }), FsError::NotReadable);
    assert_eq!(failed(&mut e, create(&[], "g", false)), FsError::NotReadable);
    drop(e);
    assert_eq!(files(&dir.0), before);
    assert_eq!(folders(&dir.0), [origin], "no se empieza otra carpeta que la tape");
    assert_eq!(std::fs::read(&index).unwrap(), newer);
}

#[test]
fn moving_replaces_files_but_not_folders() {
    let dir = Dir::new();
    for mut e in [disk(&dir.0), Engine::memory(Limits::default())] {
        found(&mut e, create(&[], "d", true));
        save(&mut e, &["a"], b"a");
        save(&mut e, &["d", "b"], b"bb");
        let mv = |path: &[&str], to: &[&str], name: &str| FsCall::Move { root: 0, path: names(path), to: names(to), name: name.into() };
        assert_eq!(failed(&mut e, mv(&["d"], &[], "e")), FsError::TypeMismatch);
        assert_eq!(failed(&mut e, mv(&["a"], &[], "d")), FsError::InvalidModification);
        assert_eq!(failed(&mut e, mv(&["a"], &["no"], "a")), FsError::NotFound);
        assert_eq!(failed(&mut e, mv(&["a"], &[], "x/y")), FsError::Name);
        found(&mut e, mv(&["a"], &[], "a"));
        found(&mut e, mv(&["a"], &["d"], "b"));
        assert_eq!(read(&mut e, &["d", "b"]), b"a");
        assert_eq!(list(&mut e, &[]), [("d".to_string(), true)]);
    }
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["d", "b"]), b"a");
}

#[test]
fn an_access_handle_writes_in_place_and_locks_the_file() {
    let dir = Dir::new();
    for mut e in [disk(&dir.0), Engine::memory(Limits::default())] {
        found(&mut e, create(&[], "f", false));
        let h = open(&mut e, &["f"], 0);
        assert_eq!(failed(&mut e, FsCall::AccessOpen { path: names(&["f"]), mode: 0 }), FsError::NoModification);
        assert_eq!(failed(&mut e, FsCall::Writer { root: 0, path: names(&["f"]), keep: false, exclusive: false }), FsError::NoModification);
        assert_eq!(failed(&mut e, remove(&[], "f", false)), FsError::NoModification);
        let write = |e: &mut Engine, offset, data: &[u8]| one(e, FsCall::AccessWrite { handle: h, offset, data: Bytes(data.to_vec()) });
        assert_eq!(write(&mut e, 0, b"abc"), FsAnswer::Size { size: 3 });
        assert_eq!(write(&mut e, 5, b"z"), FsAnswer::Size { size: 6 });
        assert_eq!(read(&mut e, &["f"]), b"abc\0\0z", "en el sitio");
        assert_eq!(one(&mut e, FsCall::AccessRead { handle: h, offset: 1, len: 100 }), FsAnswer::Data { data: Bytes(b"bc\0\0z".to_vec()) });
        assert_eq!(one(&mut e, FsCall::AccessRead { handle: h, offset: 100, len: 1 }), FsAnswer::Data { data: Bytes(Vec::new()) });
        assert_eq!(one(&mut e, FsCall::AccessTruncate { handle: h, size: 2 }), FsAnswer::Size { size: 2 });
        assert_eq!(one(&mut e, FsCall::AccessSize { handle: h }), FsAnswer::Size { size: 2 });
        found(&mut e, FsCall::AccessFlush { handle: h });
        // El numero de otro no vale.
        let stolen = run(&mut e, OTHER, FsCall::AccessSize { handle: h });
        assert!(matches!(stolen[0].answer, Answer::Msg(FsAnswer::Failed { why: FsError::InvalidState })));
        found(&mut e, FsCall::AccessClose { handle: h });
        assert_eq!(failed(&mut e, FsCall::AccessSize { handle: h }), FsError::InvalidState);
        // De solo lectura, varios; ninguno escribe.
        let (a, b) = (open(&mut e, &["f"], 1), open(&mut e, &["f"], 1));
        assert_eq!(failed(&mut e, FsCall::AccessTruncate { handle: a, size: 0 }), FsError::NoModification);
        assert_eq!(failed(&mut e, FsCall::AccessOpen { path: names(&["f"]), mode: 2 }), FsError::NoModification);
        e.gone(ME);
        assert_eq!(failed(&mut e, FsCall::AccessSize { handle: b }), FsError::InvalidState);
        open(&mut e, &["f"], 0);
        e.gone_host(ME.host);
        found(&mut e, remove(&[], "f", false));
    }
}

#[test]
fn an_exclusive_writer_is_alone_and_the_last_siloed_one_wins() {
    let mut e = Engine::memory(Limits::default());
    let (a, b) = (writer(&mut e, &["f"], false), writer(&mut e, &["f"], false));
    write(&mut e, a, 0, b"AAA");
    write(&mut e, b, 0, b"BB");
    found(&mut e, FsCall::Commit { writer: b });
    found(&mut e, FsCall::Commit { writer: a });
    assert_eq!(read(&mut e, &["f"]), b"AAA");
    let exclusive = |e: &mut Engine| one(e, FsCall::Writer { root: 0, path: names(&["f"]), keep: false, exclusive: true });
    assert!(matches!(exclusive(&mut e), FsAnswer::Writer { .. }));
    assert_eq!(exclusive(&mut e), FsAnswer::Failed { why: FsError::NoModification });
    assert_eq!(failed(&mut e, FsCall::Writer { root: 0, path: names(&["f"]), keep: false, exclusive: false }), FsError::NoModification);
}

#[test]
fn everything_a_page_grows_has_a_limit() {
    let dir = Dir::new();
    let limits = Limits { entries: 3, handles: 2, file: 100, per_site: 1000, memory: 800, ..Limits::default() };
    for mut e in [Engine::disk(&dir.0, None, limits), Engine::memory(limits)] {
        for n in ["a", "b", "c"] {
            found(&mut e, create(&[], n, false));
        }
        assert_eq!(failed(&mut e, create(&[], "d", false)), FsError::Quota);
        let w = writer(&mut e, &["a"], false);
        assert_eq!(failed(&mut e, FsCall::Write { writer: w, offset: 100, data: Bytes(vec![1]) }), FsError::Quota);
        assert_eq!(failed(&mut e, FsCall::Truncate { writer: w, size: 101 }), FsError::Quota);
        let h = open(&mut e, &["b"], 0);
        assert_eq!(failed(&mut e, FsCall::AccessOpen { path: names(&["c"]), mode: 0 }), FsError::Quota, "manejadores");
        assert_eq!(failed(&mut e, FsCall::AccessTruncate { handle: h, size: 101 }), FsError::Quota);
        // La cuota del sitio: 300 de entradas y lo que escriban.
        found(&mut e, FsCall::Truncate { writer: w, size: 100 });
        let w2 = {
            e.gone(ME);
            writer(&mut e, &["a"], false)
        };
        found(&mut e, FsCall::Truncate { writer: w2, size: 100 });
        found(&mut e, FsCall::Commit { writer: w2 });
        e.forget(&key("https://a.test"));
    }
    // La profundidad.
    let mut e = Engine::memory(Limits::default());
    let mut path: Vec<String> = Vec::new();
    for _ in 0..sillar_protocol::limits::MAX_FS_DEPTH {
        found(&mut e, FsCall::Create { root: 0, path: path.clone(), name: "d".into(), directory: true });
        path.push("d".into());
    }
    assert_eq!(failed(&mut e, FsCall::Create { root: 0, path, name: "d".into(), directory: true }), FsError::Quota);
}

#[test]
fn the_usage_is_told_and_counts_the_other_stores() {
    use std::sync::Mutex;
    let dir = Dir::new();
    let told: Arc<Mutex<Vec<u64>>> = Arc::default();
    let limits = Limits { per_site: 10_000, ..Limits::default() };
    let hook = |e: &mut Engine| {
        let t = told.clone();
        let other = told.clone();
        e.set_usage(Box::new(move |_, n| t.lock().unwrap().push(n)), Box::new(move |_| 9_000 + other.lock().unwrap().last().copied().unwrap_or(0)));
    };
    let mut e = Engine::disk(&dir.0, None, limits);
    hook(&mut e);
    save(&mut e, &["f"], &[1; 500]);
    assert_eq!(told.lock().unwrap().last(), Some(&600));
    let w = writer(&mut e, &["g"], false);
    assert_eq!(failed(&mut e, FsCall::Write { writer: w, offset: 0, data: Bytes(vec![0; 401]) }), FsError::Quota);
    write(&mut e, w, 0, &[0; 400]);
    drop(e);
    told.lock().unwrap().clear();
    let mut e = Engine::disk(&dir.0, None, limits);
    hook(&mut e);
    assert_eq!(told.lock().unwrap().as_slice(), [600], "al abrir se cuenta lo guardado");
    e.clear(&|_, origin, _| origin == "https://a.test");
    assert_eq!(told.lock().unwrap().last(), Some(&0));
    assert_eq!(list(&mut e, &[]), []);
}

#[test]
fn many_entries_come_in_batches_and_the_index_is_rewritten() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    for i in 0..1500 {
        found(&mut e, create(&[], &format!("{i:0200}"), false));
    }
    let replies = run(&mut e, ME, FsCall::List { root: 0, path: vec![] });
    assert_eq!(replies.len(), 2);
    for i in 0..1400 {
        found(&mut e, remove(&[], &format!("{i:0200}"), false));
    }
    let origin = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
    let size = std::fs::metadata(origin.join("index")).unwrap().len();
    assert!(size < 300 << 10, "{size}");
    drop(e);
    let mut e = disk(&dir.0);
    assert_eq!(list(&mut e, &[]).len(), 100);
}

/// Los bytes de texto de un bloque.
const BLOCK: usize = RECORD - 40;

fn chosen(e: &mut Engine, path: &[&str]) -> sillar_files::Chosen {
    match run(e, ME, FsCall::File { root: 0, path: names(path) }).remove(0).answer {
        Answer::File { chosen, .. } => chosen,
        other => panic!("{other:?}"),
    }
}

/// La carpeta del unico origen y la ruta de su unico archivo con extension `ext`.
fn only(root: &Path, ext: &str) -> PathBuf {
    let origin = std::fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
    let found: Vec<PathBuf> = std::fs::read_dir(origin).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == ext)).collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found[0].clone()
}

fn access_write(e: &mut Engine, handle: u64, offset: u64, data: &[u8]) {
    let answer = one(e, FsCall::AccessWrite { handle, offset, data: Bytes(data.to_vec()) });
    assert!(matches!(answer, FsAnswer::Size { .. }), "{answer:?}");
}

fn access_read(e: &mut Engine, handle: u64, offset: u64, len: u32) -> Vec<u8> {
    match one(e, FsCall::AccessRead { handle, offset, len }) {
        FsAnswer::Data { data } => data.0,
        other => panic!("{other:?}"),
    }
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[test]
fn what_is_on_disk_is_sealed_block_by_block() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    let data = pattern(3 * BLOCK + 100);
    save(&mut e, &["f"], &data);
    let file = only(&dir.0, "dat");
    let raw = std::fs::read(&file).unwrap();
    assert_eq!(raw.len(), 3 * RECORD + 40 + 100);
    assert!(!raw.windows(64).any(|w| w == &data[..64]));
    assert_eq!(read(&mut e, &["f"]), data);
    // Un bloque estropeado no tumba a los demas: con un `File` es un error al llegar a el, y con
    // un manejador sincrono se lee a ceros.
    let mut broken = raw.clone();
    broken[RECORD + 100] ^= 1;
    std::fs::write(&file, &broken).unwrap();
    let seen = chosen(&mut e, &["f"]);
    assert!(whole(&seen).is_err());
    let h = open(&mut e, &["f"], 0);
    assert_eq!(access_read(&mut e, h, 0, 10), data[..10]);
    assert_eq!(access_read(&mut e, h, BLOCK as u64, 10), [0; 10]);
    assert_eq!(access_read(&mut e, h, 2 * BLOCK as u64, 10), data[2 * BLOCK..][..10]);
    found(&mut e, FsCall::AccessClose { handle: h });
    // Dos bloques cambiados de sitio no valen ninguno.
    let mut swapped = raw.clone();
    let (a, b) = swapped.split_at_mut(RECORD);
    a.swap_with_slice(&mut b[..RECORD]);
    std::fs::write(&file, &swapped).unwrap();
    let h = open(&mut e, &["f"], 0);
    assert_eq!(access_read(&mut e, h, 0, 10), [0; 10]);
    assert_eq!(access_read(&mut e, h, BLOCK as u64, 10), [0; 10]);
}

#[test]
fn a_block_rewritten_over_and_over_never_repeats_its_nonce() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    found(&mut e, create(&[], "f", false));
    let h = open(&mut e, &["f"], 0);
    let mut seen = std::collections::HashSet::new();
    for i in 0..200u32 {
        access_write(&mut e, h, 0, b"lo mismo");
        if i % 3 == 0 {
            found(&mut e, FsCall::AccessFlush { handle: h });
        }
        for ext in ["dat", "sh"] {
            let origin = only(&dir.0, "dat").with_extension(ext);
            if let Ok(raw) = std::fs::read(origin)
                && raw.len() > 24
            {
                seen.insert(raw[12..24].to_vec());
            }
        }
    }
    assert_eq!(seen.len(), 200);
}

#[test]
fn a_cut_in_the_middle_of_a_write_keeps_what_was_already_safe() {
    let dir = Dir::new();
    let data = pattern(3 * BLOCK);
    let mut e = disk(&dir.0);
    found(&mut e, create(&[], "db", false));
    let h = open(&mut e, &["db"], 0);
    access_write(&mut e, h, 0, &data);
    found(&mut e, FsCall::AccessFlush { handle: h });
    // Reescribir va a la otra copia; dos veces seguidas, al mismo sitio.
    access_write(&mut e, h, BLOCK as u64 + 5, b"nuevo");
    access_write(&mut e, h, BLOCK as u64 + 5, b"NUEVO");
    assert_eq!(access_read(&mut e, h, BLOCK as u64 + 5, 5), b"NUEVO");
    let shadow = only(&dir.0, "sh");
    drop(e);
    let mut after = data.clone();
    after[BLOCK + 5..][..5].copy_from_slice(b"NUEVO");
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["db"]), after);
    drop(e);
    // El corte dejo a medias el registro nuevo: vale el que estaba a salvo, entero.
    let whole_shadow = std::fs::read(&shadow).unwrap();
    for cut in [RECORD + 3, RECORD + 24, RECORD + 1000] {
        let mut torn = whole_shadow.clone();
        torn.truncate(cut);
        std::fs::write(&shadow, &torn).unwrap();
        let mut e = disk(&dir.0);
        assert_eq!(read(&mut e, &["db"]), data, "{cut}");
    }
    // Lo que se anadia sin haber llegado a guardarse se pierde solo ello.
    std::fs::remove_file(&shadow).unwrap();
    let dat = shadow.with_extension("dat");
    let mut torn = std::fs::read(&dat).unwrap();
    torn.extend_from_slice(&[7; 500]);
    std::fs::write(&dat, torn).unwrap();
    let mut e = disk(&dir.0);
    let h = open(&mut e, &["db"], 0);
    assert_eq!(access_read(&mut e, h, 0, 3 * BLOCK as u32), data);
    assert_eq!(access_read(&mut e, h, 3 * BLOCK as u64, 4), [0; 4]);
}

#[test]
fn sizes_holes_and_cuts_survive_reopening() {
    let dir = Dir::new();
    let mut model: Vec<u8> = Vec::new();
    let mut e = disk(&dir.0);
    found(&mut e, create(&[], "f", false));
    let mut h = open(&mut e, &["f"], 0);
    let mut seed = 7u64;
    let mut next = |n: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % n
    };
    let mut memory = Engine::memory(Limits::default());
    found(&mut memory, create(&[], "f", false));
    let m = open(&mut memory, &["f"], 0);
    for step in 0..300 {
        match next(8) {
            0..=3 => {
                let (at, len) = (next(4 * BLOCK as u64), next(if step % 7 == 0 { 3 * BLOCK as u64 } else { 100 }) + 1);
                let data = vec![step as u8 | 1; len as usize];
                access_write(&mut e, h, at, &data);
                access_write(&mut memory, m, at, &data);
                let end = (at + len) as usize;
                model.resize(model.len().max(end), 0);
                model[at as usize..end].copy_from_slice(&data);
            }
            4 => {
                let size = if next(2) == 0 { next(5) * BLOCK as u64 } else { next(5 * BLOCK as u64) };
                for (engine, handle) in [(&mut e, h), (&mut memory, m)] {
                    assert_eq!(one(engine, FsCall::AccessTruncate { handle, size }), FsAnswer::Size { size });
                }
                model.resize(size as usize, 0);
            }
            5 => found(&mut e, FsCall::AccessFlush { handle: h }),
            6 => {
                found(&mut e, FsCall::AccessClose { handle: h });
                if next(2) == 0 {
                    drop(e);
                    e = disk(&dir.0);
                }
                h = open(&mut e, &["f"], 0);
            }
            _ => {}
        }
        assert_eq!(one(&mut e, FsCall::AccessSize { handle: h }), FsAnswer::Size { size: model.len() as u64 }, "paso {step}");
        assert_eq!(one(&mut memory, FsCall::AccessSize { handle: m }), FsAnswer::Size { size: model.len() as u64 });
        let at = next(model.len() as u64 + 1);
        let want = &model[at as usize..][..(model.len() - at as usize).min(40_000)];
        assert_eq!(access_read(&mut e, h, at, 40_000), want, "paso {step}");
        assert_eq!(access_read(&mut memory, m, at, 40_000), want);
    }
    assert_eq!(read(&mut e, &["f"]), model);
}

#[test]
fn a_file_taken_from_a_page_is_no_longer_read_once_it_changes() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["f"], b"uno");
    let before = chosen(&mut e, &["f"]);
    assert_eq!(whole(&before).unwrap(), b"uno");
    let h = open(&mut e, &["f"], 0);
    access_write(&mut e, h, 3, b"mas");
    assert!(whole(&before).is_err());
    found(&mut e, FsCall::AccessClose { handle: h });
    let second = chosen(&mut e, &["f"]);
    assert_eq!(whole(&second).unwrap(), b"unomas");
    save(&mut e, &["f"], b"dos");
    assert!(whole(&second).is_err());
}

#[test]
fn only_files_with_our_exact_shape_are_ever_removed() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["f"], b"uno");
    drop(e);
    let origin = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
    let foreign = ["notes.dat", "0ff.dat", "EF.dat", "ff.dat.bak", "ff", "ff.txt", ".dat"];
    for name in foreign {
        std::fs::write(origin.join(name), b"ajeno").unwrap();
    }
    std::fs::create_dir(origin.join("ee.dat")).unwrap();
    std::fs::write(origin.join("ee.dat").join("dentro"), b"ajeno").unwrap();
    for name in ["ff.dat", "ff.sh", "ff.tmp", "index.tmp"] {
        std::fs::write(origin.join(name), b"nuestro").unwrap();
    }
    let outside = dir.0.join("otra-cosa");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("1.dat"), b"ajeno").unwrap();
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["f"]), b"uno");
    let there = |name: &str| origin.join(name).exists();
    assert!(foreign.iter().all(|n| there(n)) && there("ee.dat"));
    assert!(!there("ff.dat") && !there("ff.sh") && !there("ff.tmp") && !there("index.tmp"));
    // Borrar todo se lleva lo nuestro y deja lo demas.
    e.clear_all();
    assert!(foreign.iter().all(|n| there(n)) && there("ee.dat") && !there("index"));
    assert!(outside.join("1.dat").exists());
}

#[test]
fn clearing_with_things_open_leaves_nothing() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["a"], &pattern(2 * BLOCK));
    save(&mut e, &["b"], b"b");
    let h = open(&mut e, &["a"], 0);
    access_write(&mut e, h, 0, b"x");
    let w = writer(&mut e, &["b"], true);
    write(&mut e, w, 0, b"y");
    // Uno con la copia a medias y otro cerrandose, en otro hilo.
    e.call(ME, &key("https://a.test"), 1, FsCall::Writer { root: 0, path: names(&["a2"]), keep: true, exclusive: false });
    e.out.clear();
    save(&mut e, &["c"], &pattern(BLOCK));
    e.call(ME, &key("https://a.test"), 2, FsCall::Writer { root: 0, path: names(&["c"]), keep: true, exclusive: false });
    e.call(ME, &key("https://a.test"), 3, FsCall::AccessFlush { handle: h });
    let jobs = std::mem::take(&mut e.jobs);
    assert_eq!(jobs.len(), 2);
    e.out.clear();
    e.forget(&key("https://a.test"));
    for (host, job) in jobs {
        let done = job();
        e.finish(host, done);
    }
    // Lo pedido antes se contesta igual.
    e.out.clear();
    let left: Vec<_> = std::fs::read_dir(&dir.0).unwrap().map(|d| d.unwrap().path()).filter(|p| p.is_dir()).collect();
    assert!(left.is_empty(), "{left:?} {:?}", files(&dir.0));
    for call in [FsCall::AccessSize { handle: h }, FsCall::Commit { writer: w }] {
        assert_eq!(failed(&mut e, call), FsError::InvalidState);
    }
    assert_eq!(list(&mut e, &[]), []);
}

#[test]
fn a_hostile_renderer_cannot_open_without_end() {
    let mut e = Engine::memory(Limits::default());
    let ask = |e: &mut Engine, client: Client, i: usize| {
        let call = FsCall::Writer { root: 0, path: names(&[&format!("f{}", i % 50)]), keep: false, exclusive: false };
        matches!(run(e, client, call)[0].answer, Answer::Msg(FsAnswer::Writer { .. }))
    };
    let opened = (0..5000).filter(|&i| ask(&mut e, ME, i)).count();
    assert_eq!(opened, 256);
    // Mas documentos del mismo proceso no multiplican sin fin.
    let more = (2..40).flat_map(|doc| (0..256).map(move |i| (Client { doc, ..ME }, i))).filter(|&(c, i)| ask(&mut e, c, i)).count();
    assert_eq!(more, 768);
    assert!(ask(&mut e, OTHER, 0), "otro renderer no lo nota");
}

#[test]
fn a_renderer_that_floods_and_never_reads_does_not_stop_the_others() {
    let mut hub = crate::Hub::new();
    let key = key("https://a.test");
    assert!(hub.call(false, ME, key.clone(), 1, create(&[], "f", false)));
    // Miles de manejadores sin recoger ninguna respuesta: los que no caben se rechazan.
    let flood = (0..20_000).filter(|&i| hub.call(false, ME, key.clone(), i, FsCall::AccessOpen { path: names(&["f"]), mode: 2 })).count();
    assert!(flood > 0);
    assert!(hub.call(false, OTHER, key.clone(), 7, FsCall::Grant { root: 0 }));
    let start = std::time::Instant::now();
    let mut opened = 0;
    loop {
        let replies = hub.replies();
        opened += replies.iter().filter(|r| r.client == ME && matches!(r.answer, Answer::Msg(FsAnswer::Access { .. }))).count();
        if replies.iter().any(|r| r.client == OTHER) {
            break;
        }
        assert!(start.elapsed().as_secs() < 120, "el otro renderer no se atiende");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(opened <= 256, "{opened}");
}

#[test]
fn a_renderer_that_writes_without_waiting_has_a_cap_of_bytes_and_of_calls() {
    let mut hub = crate::Hub::new();
    let key = key("https://a.test");
    assert!(hub.call(false, ME, key.clone(), 0, create(&[], "f", false)));
    let start = std::time::Instant::now();
    while hub.replies().is_empty() {
        assert!(start.elapsed().as_secs() < 120, "sin respuesta");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // El hilo del navegador, parado mirando que origenes borrar: hace de disco que no contesta.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    hub.clear(false, Some(Box::new(move |_, _, _| held.lock().is_ok_and(|h| h.recv().is_ok() && false))));
    let write = |len| FsCall::AccessWrite { handle: 1, offset: 0, data: Bytes(vec![1; len]) };
    // Con el disco parado esperan 32 MiB; el siguiente se rechaza en el momento.
    let taken = (0..100).take_while(|&i| hub.call(false, ME, key.clone(), i, write(1 << 20))).count();
    assert_eq!(taken, 32);
    assert!(!hub.call(false, ME, key.clone(), 100, write(1)));
    // Y 4096 peticiones, aunque no lleven bytes.
    let taken = (0..10_000).take_while(|&i| hub.call(false, ME, key.clone(), i, FsCall::AccessSize { handle: 1 })).count();
    assert_eq!(taken, 4096 - 32);
    // El tope es de cada renderer.
    assert!(hub.call(false, OTHER, key.clone(), 1, write(1 << 20)));
    drop(release);
    let mut answered = 0;
    while answered < 4097 {
        answered += hub.replies().len();
        assert!(start.elapsed().as_secs() < 120, "{answered} respuestas");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(hub.call(false, ME, key, 1, write(1 << 20)), "atendidas, vuelve a caber");
}

/// Las carpetas de origen de `root`.
fn folders(root: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(root).unwrap().map(|d| d.unwrap().path()).filter(|p| p.is_dir()).collect();
    out.sort();
    out
}

#[test]
fn two_origins_with_the_same_folder_name_do_not_touch_each_other() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["mio"], b"de a");
    let mine = folders(&dir.0).remove(0);
    for call in [create(&[], "suyo", false), create(&[], "otro", true)] {
        e.call(OTHER, &key("https://b.test"), 1, call);
    }
    drop(e);
    // Como si los dos nombres coincidieran: la de b es la de numero mayor de la base de a.
    let theirs = folders(&dir.0).into_iter().find(|d| *d != mine).unwrap();
    let clash = PathBuf::from(format!("{}-1", mine.display()));
    std::fs::rename(&theirs, &clash).unwrap();
    let held = std::fs::read(clash.join("index")).unwrap();
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["mio"]), b"de a");
    e.forget(&key("https://a.test"));
    assert_eq!(folders(&dir.0), std::slice::from_ref(&clash), "solo se borra lo de a");
    assert_eq!(std::fs::read(clash.join("index")).unwrap(), held);
    // Y lo que a guarde despues va a una carpeta suya.
    save(&mut e, &["mio"], b"otra vez");
    assert_eq!(std::fs::read(clash.join("index")).unwrap(), held);
}

/// Donde empieza cada registro del indice tras la cabecera.
fn frames(index: &[u8]) -> Vec<usize> {
    let mut at = 9;
    let mut out = Vec::new();
    while at < index.len() {
        out.push(at);
        at += 8 + u32::from_le_bytes(index[at..at + 4].try_into().unwrap()) as usize;
    }
    out.split_off(1)
}

#[test]
fn an_index_broken_in_the_middle_is_set_aside_and_nothing_of_it_is_removed() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    save(&mut e, &["f"], b"uno");
    save(&mut e, &["g"], b"dos");
    drop(e);
    let origin = folders(&dir.0).remove(0);
    let index = origin.join("index");
    let whole = std::fs::read(&index).unwrap();
    let data = files(&dir.0);
    assert_eq!(frames(&whole).len(), 2);
    let first = frames(&whole)[0];
    // Un bit cambiado en un registro que no es el ultimo.
    let mut bad = whole.clone();
    bad[first + 8] ^= 1;
    std::fs::write(&index, &bad).unwrap();
    for _ in 0..2 {
        let mut e = disk(&dir.0);
        list(&mut e, &[]);
        drop(e);
    }
    assert_eq!(std::fs::read(&index).unwrap(), bad, "se aparta tal como esta");
    assert!(data.iter().all(|f| origin.join(f).exists()), "{:?}", files(&dir.0));
    // Una longitud estropeada que pasa del final no se distingue de un corte: antes de recortar
    // se guarda una copia y sus datos no se tocan.
    let mut long = whole.clone();
    long[first..first + 4].copy_from_slice(&(whole.len() as u32).to_le_bytes());
    for d in folders(&dir.0).into_iter().filter(|d| *d != origin) {
        std::fs::remove_dir_all(d).unwrap();
    }
    std::fs::write(&index, &long).unwrap();
    for _ in 0..2 {
        let mut e = disk(&dir.0);
        list(&mut e, &[]);
        drop(e);
    }
    assert_eq!(std::fs::read(origin.join("index.cola")).unwrap(), long);
    assert!(data.iter().all(|f| origin.join(f).exists()), "{:?}", files(&dir.0));
    // Borrar los datos del origen se lo lleva todo.
    disk(&dir.0).forget(&key("https://a.test"));
    assert_eq!(folders(&dir.0), Vec::<PathBuf>::new());
}

#[test]
fn a_stray_second_copy_does_not_join_the_file_that_takes_its_number() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    found(&mut e, create(&[], "f", false));
    let w = writer(&mut e, &["f"], false);
    write(&mut e, w, 0, b"dos");
    let temp = only(&dir.0, "tmp");
    std::fs::write(temp.with_extension("sh"), vec![0; 3 * RECORD]).unwrap();
    found(&mut e, FsCall::Commit { writer: w });
    drop(e);
    let mut e = disk(&dir.0);
    assert_eq!(read(&mut e, &["f"]), b"dos");
}

#[test]
fn what_a_flush_reported_safe_survives_a_cut_in_a_later_write() {
    use crate::sealed::{Key, Sealed};
    let dir = Dir::new();
    let key = Key::random().unwrap();
    let paths = [dir.0.join("1.dat"), dir.0.join("1.sh")];
    drop(Sealed::create(&paths[0], 1, key, RECORD).unwrap());
    let mut s = Sealed::open(&dir.0, 1, key, RECORD, true).unwrap();
    s.write(0, b"AAAA").unwrap();
    s.sync().unwrap();
    s.write(0, b"BBBB").unwrap();
    // Otro manejador escribe mientras este flush esta en marcha.
    let flushing = s.sync_begin().unwrap();
    s.write(0, b"CCCC").unwrap();
    flushing.iter().for_each(|f| f.sync_data().unwrap());
    s.sync_end(true);
    let before = paths.clone().map(|p| std::fs::read(p).unwrap_or_default());
    s.write(0, b"DDDD").unwrap();
    drop(s);
    // El corte deja a medias lo ultimo que se escribio.
    for (path, old) in paths.iter().zip(before) {
        let mut now = std::fs::read(path).unwrap_or_default();
        if now != old {
            now[30..40].fill(0xee);
            std::fs::write(path, now).unwrap();
        }
    }
    let mut s = Sealed::open(&dir.0, 1, key, RECORD, false).unwrap();
    let mut out = [0; 4];
    s.read(0, &mut out, true).unwrap();
    assert!(out == *b"BBBB" || out == *b"CCCC", "{:?}", String::from_utf8_lossy(&out));
}

#[test]
fn what_could_hold_the_thread_up_is_left_to_others() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    // Los datos son dispersos: escribir muy lejos del final no llena de ceros lo de en medio.
    save(&mut e, &["f"], b"uno");
    assert!(sillar_sys::system::testing::is_sparse(&only(&dir.0, "dat")).unwrap());
    // Un manejador que va a escribir se da cuando lo que habia esta en disco, desde otro hilo.
    let call = FsCall::AccessOpen { path: names(&["f"]), mode: 0 };
    e.call(ME, &key("https://a.test"), 1, call.clone());
    assert!(e.out.is_empty() && e.jobs.len() == 1);
    let (host, job) = e.jobs.pop().unwrap();
    e.finish(host, job());
    let h = match e.out.pop().map(|r| r.answer) {
        Some(Answer::Msg(FsAnswer::Access { handle, size: 3 })) => handle,
        other => panic!("{other:?}"),
    };
    // Y acortar con algo escrito sin llevar a disco, lo mismo.
    access_write(&mut e, h, 0, b"cuatro");
    e.call(ME, &key("https://a.test"), 2, FsCall::AccessTruncate { handle: h, size: 2 });
    assert!(e.out.is_empty() && e.jobs.len() == 1);
    let (host, job) = e.jobs.pop().unwrap();
    e.finish(host, job());
    assert!(matches!(e.out.pop().map(|r| r.answer), Some(Answer::Msg(FsAnswer::Size { size: 2 }))));
    assert_eq!(access_read(&mut e, h, 0, 10), b"cu");
    found(&mut e, FsCall::AccessClose { handle: h });
    // La apertura siguiente tiene que volver a llevar a disco; borrado el origen antes de que
    // acabe, no hay manejador que dar.
    e.call(ME, &key("https://a.test"), 3, call);
    let (host, job) = e.jobs.pop().unwrap();
    e.forget(&key("https://a.test"));
    e.finish(host, job());
    assert!(matches!(&e.out[..], [Reply { answer: Answer::Msg(FsAnswer::Failed { why: FsError::InvalidState }), .. }]));
}

#[test]
fn an_index_of_many_small_records_is_packed() {
    let dir = Dir::new();
    let mut e = disk(&dir.0);
    for i in 0..900 {
        found(&mut e, create(&[], &format!("d{i}"), true));
    }
    drop(e);
    // Cada registro se abre aparte al cargar: no se acumulan.
    let index = std::fs::read(folders(&dir.0)[0].join("index")).unwrap();
    assert!(frames(&index).len() <= 300, "{}", frames(&index).len());
    let mut e = disk(&dir.0);
    found(&mut e, FsCall::Child { root: 0, path: vec![], name: "d899".into(), directory: true });
    found(&mut e, FsCall::Child { root: 0, path: vec![], name: "d0".into(), directory: true });
}
