//! La descarga contra servidores HTTPS de 127.0.0.1, con la carpeta en una temporal. Nada se
//! instala ni se ejecuta.

use crate::download::{LOCK, MANIFEST, RECORD, lock, paths};
use crate::engine::{Engine, Setup, is_installed};
use crate::tests::{Server, answer, keys, now, redirecting};
use crate::view::{Stage, Status};
use crate::{Updates, View};
use sillar_update::{Artifact, DAY, Manifest, PRODUCT, STABLE, Sha256, Version, WINDOWS_X64, sign_manifest};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SIZE: usize = 300_000;

/// El instalador de mentira.
fn package() -> Vec<u8> {
    (0..SIZE).map(|i| (i * 31 % 251) as u8).collect()
}

fn version() -> Version {
    Version::parse("9.9.9").unwrap()
}

fn signed(serial: u64, url: &str, content: &[u8], stopped: bool) -> Vec<u8> {
    let issued = now() - 3600 + serial;
    let artifact = Artifact { platform: WINDOWS_X64.into(), size: content.len() as u64, sha256: Sha256::digest(content), url: url.into() };
    let m = Manifest {
        product: PRODUCT.into(),
        channel: STABLE.into(),
        serial,
        issued,
        expires: issued + 60 * DAY,
        version: version(),
        published: issued,
        windows_min: Version::parse("10.0.22000").unwrap(),
        rollout_hours: 0,
        urgent: false,
        stopped,
        notes: "https://example.test/notas".into(),
        artifacts: vec![artifact],
    };
    sign_manifest(&m.to_body(), &keys().auth, &keys().publisher).unwrap()
}

/// Como contesta el servidor del instalador a cada peticion, numerada desde 0.
enum Say {
    /// 200 entero.
    Whole(Vec<u8>),
    /// Lo que diga, con las cabeceras de mas que se pidan.
    Reply(&'static str, String, Vec<u8>),
    /// La cabecera promete todo y solo llegan `usize` bytes.
    Cut(&'static str, String, Vec<u8>, usize),
    /// Sin `Content-Length`: el cuerpo acaba al cerrar.
    Endless(Vec<u8>),
}

fn download_server(say: impl Fn(usize, &str) -> Say + Send + Sync + 'static) -> Server {
    let count = AtomicUsize::new(0);
    Server::start(true, move |head, s| match say(count.fetch_add(1, SeqCst), head) {
        Say::Whole(body) => answer(s, "200 OK", "ETag: \"uno\"\r\n", &body),
        Say::Reply(status, headers, body) => answer(s, status, &headers, &body),
        Say::Cut(status, headers, body, sent) => {
            let head = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(&body[..sent]));
        }
        Say::Endless(body) => {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").and_then(|()| s.write_all(&body));
        }
    })
}

fn url(server: &Server) -> String {
    format!("https://127.0.0.1:{}/sillar-9.9.9.exe", server.port)
}

/// `raiz/Sillar/Actualizaciones`, como en el equipo, dentro de una temporal que se borra al soltarla.
struct Root(PathBuf);

impl Root {
    fn new(tag: &str) -> Root {
        let root = std::env::temp_dir().join(format!("sillar-descarga-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Root(root)
    }

    fn dir(&self) -> PathBuf {
        self.0.join("Sillar").join("Actualizaciones")
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup(source: &Server, root: &Root) -> Setup {
    Setup {
        sources: vec![source.url()],
        trust: keys().trust,
        dir: Some(root.dir()),
        current: Version::parse("0.1.0").unwrap(),
        os: Version { major: 10, minor: 0, patch: 26100 },
        publication: true,
        test_mode: false,
        own_tls13: true,
        timeout: Duration::from_secs(60),
        installed: true,
        metered: Box::new(|| None),
        space: Box::new(|_| None),
    }
}

/// Un servidor del manifiesto que anuncia `content` en `server`.
fn announcing(server: &Server, content: &[u8]) -> Server {
    let body = signed(1, &url(server), content, false);
    Server::start(true, move |_, s| answer(s, "200 OK", "", &body))
}

/// Con el aviso visto y la consulta hecha: solo falta descargar.
fn announced(setup: Setup) -> Engine {
    let engine = Engine::new(setup, now(), 0).unwrap();
    engine.edit(now(), |s| s.announced = true);
    assert!(engine.check(now(), true));
    engine
}

fn fetch(engine: &Engine, at: u64) -> Status {
    engine.fetch_update(at, true, &mut || {});
    engine.view(at).status
}

fn stage(stage: Stage) -> Status {
    Status::Download { version: "9.9.9".into(), urgent: false, stage }
}

fn assert_ready(root: &Root, engine: &Engine, at: u64) {
    assert_eq!(fetch(engine, at), stage(Stage::Ready));
    let [partial, done, old] = paths(&root.dir(), version());
    assert_eq!(std::fs::read(done).unwrap(), package());
    assert!(!partial.exists() && !old.exists() && !root.dir().join(RECORD).exists());
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|l| l.split_once(": ").filter(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1))
}

#[test]
fn descarga_comprueba_y_no_repite() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    let root = Root::new("bien");
    let engine = announced(setup(&manifest, &root));
    assert_eq!(engine.view(now()).status, Status::Available { version: "9.9.9".into(), urgent: false });
    let mut seen = Vec::new();
    engine.fetch_update(now(), true, &mut || seen.push(engine.view(now()).status));
    assert_eq!(seen.first(), Some(&stage(Stage::Downloading(0))), "{seen:?}");
    assert!(seen.contains(&stage(Stage::Downloading(100))), "{seen:?}");
    assert_eq!(seen.last(), Some(&stage(Stage::Ready)));
    assert_ready(&root, &engine, now());
    assert!(root.dir().join(MANIFEST).exists());
    let requests = files.requests();
    assert_eq!(requests.len(), 1);
    let head = &requests[0];
    assert_eq!(header(head, "user-agent"), Some("SillarUpdate"), "{head}");
    for name in ["cookie", "referer", "accept-language", "range", "if-range", "authorization", "sec-ch-ua"] {
        assert_eq!(header(head, name), None, "{head}");
    }
    assert_eq!(engine.download_in(now()), None);
    // Otro arranque: se comprueba lo que hay sin pedir nada, aun sin red.
    let engine = Engine::new(setup(&manifest, &root), now(), 0).unwrap();
    engine.fetch_update(now(), false, &mut || {});
    assert_eq!(engine.view(now()).status, stage(Stage::Ready));
    assert_eq!(files.requests().len(), 1);
}

#[test]
fn lo_que_no_se_descarga() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    // Una copia suelta solo avisa, y no guarda ni el manifiesto.
    let root = Root::new("suelta");
    let engine = announced(Setup { installed: false, ..setup(&manifest, &root) });
    assert_eq!(fetch(&engine, now()), Status::Available { version: "9.9.9".into(), urgent: false });
    assert!(!root.dir().join(MANIFEST).exists() && engine.download_in(now()).is_none());
    // Apagado, aunque el usuario haya buscado con el boton.
    let root = Root::new("apagado");
    let engine = announced(setup(&manifest, &root));
    engine.edit(now(), |s| s.enabled = false);
    assert_eq!(fetch(&engine, now()), Status::Available { version: "9.9.9".into(), urgent: false });
    // Sin raices, fuera de una publicacion o en pruebas no hay ni motor.
    let mut none = setup(&manifest, &root);
    none.trust = sillar_update::TRUST;
    assert!(Engine::new(none, now(), 0).is_none());
    assert!(Engine::new(Setup { test_mode: true, ..setup(&manifest, &root) }, now(), 0).is_none());
    assert_eq!(files.connections(), 0);
    // Un manifiesto guardado que otro programa ha cambiado no vale: se verifica siempre.
    let engine = announced(setup(&manifest, &root));
    engine.edit(now(), |s| s.enabled = true);
    let mine = std::fs::read(root.dir().join(MANIFEST)).unwrap();
    let text = String::from_utf8(mine).unwrap().replace(&url(&files), &format!("https://127.0.0.1:{}/otro", files.port));
    std::fs::write(root.dir().join(MANIFEST), text).unwrap();
    assert_eq!(fetch(&engine, now()), Status::Available { version: "9.9.9".into(), urgent: false });
    assert_eq!(files.connections(), 0);
}

#[test]
fn se_corta_y_se_reanuda() {
    let files = download_server(|n, head| match n {
        0 => Say::Cut("200 OK", "ETag: \"uno\"\r\n".into(), package(), SIZE / 3),
        _ => {
            let from: usize = header(head, "range").unwrap().trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap();
            let range = format!("ETag: \"uno\"\r\nContent-Range: bytes {from}-{}/{SIZE}\r\n", SIZE - 1);
            Say::Reply("206 Partial Content", range, package()[from..].to_vec())
        }
    });
    let manifest = announcing(&files, &package());
    let root = Root::new("corte");
    let engine = announced(setup(&manifest, &root));
    let at = now();
    assert_eq!(fetch(&engine, at), stage(Stage::Failed));
    let [partial, ..] = paths(&root.dir(), version());
    let have = std::fs::metadata(&partial).unwrap().len();
    assert!(have > 0 && have <= SIZE as u64 / 3, "{have}");
    // No se repite en seguida.
    assert_eq!(engine.download_in(at), Some(3600));
    assert_ready(&root, &engine, at + 3600);
    let second = &files.requests()[1];
    assert_eq!(header(second, "range"), Some(format!("bytes={have}-").as_str()), "{second}");
    assert_eq!(header(second, "if-range"), Some("\"uno\""));
    assert_eq!(header(second, "accept-encoding"), Some("identity"));
}

/// Deja un `.parcial` a medias y devuelve lo que pasa en el segundo intento, contestado con `then`.
fn resumed(tag: &str, then: impl Fn() -> Say + Send + Sync + 'static) -> (Status, Root, Server) {
    let files = download_server(move |n, _| match n {
        0 => Say::Cut("200 OK", "ETag: \"uno\"\r\n".into(), package(), SIZE / 2),
        _ => then(),
    });
    let manifest = announcing(&files, &package());
    let root = Root::new(tag);
    let engine = announced(setup(&manifest, &root));
    let at = now();
    assert_eq!(fetch(&engine, at), stage(Stage::Failed));
    (fetch(&engine, at + 3600), root, files)
}

#[test]
fn si_no_admite_rangos_se_empieza_de_cero() {
    let (status, root, files) = resumed("sin-rango", || Say::Whole(package()));
    assert_eq!(status, stage(Stage::Ready));
    assert_eq!(std::fs::read(&paths(&root.dir(), version())[1]).unwrap(), package());
    assert_eq!(files.requests().len(), 2);
}

#[test]
fn contenido_cambiado_a_mitad() {
    let rest = |headers: &'static str, body: u8| {
        move || {
            let from = SIZE / 2;
            let range = format!("{headers}Content-Range: bytes {from}-{}/{SIZE}\r\n", SIZE - 1);
            Say::Reply("206 Partial Content", range, vec![body; SIZE - from])
        }
    };
    // Con otro validador, o sin decirlo y con otros bytes (lo ve el resumen).
    for (tag, then) in [("otro-etag", rest("ETag: \"dos\"\r\n", 1)), ("sin-etag", rest("", 2))] {
        let (status, root, _) = resumed(tag, then);
        assert_eq!(status, stage(Stage::Failed), "{tag}");
        assert!(paths(&root.dir(), version()).iter().all(|p| !p.exists()), "{tag}");
    }
    // Un 206 de otro trozo no se pega.
    let (status, root, _) = resumed("otro-trozo", || Say::Reply("206 Partial Content", "Content-Range: bytes 0-9/300000\r\n".into(), vec![0; 10]));
    assert_eq!(status, stage(Stage::Failed));
    assert!(!paths(&root.dir(), version())[0].exists());
}

#[test]
fn de_mas_o_con_otro_resumen_dos_veces_al_dia() {
    let files = download_server(|n, _| match n {
        0 => {
            let mut long = package();
            long.extend_from_slice(&[0; 5000]);
            Say::Endless(long)
        }
        1 => Say::Whole(vec![7; SIZE]),
        2 => Say::Reply("200 OK", String::new(), vec![0; SIZE + 1]),
        _ => Say::Whole(package()),
    });
    let manifest = announcing(&files, &package());
    let root = Root::new("malo");
    let engine = announced(setup(&manifest, &root));
    // A una hora fija del dia, para que las horas de mas no lo cambien.
    let at = now() / DAY * DAY + 1;
    for n in 0..2 {
        assert_eq!(fetch(&engine, at + n * 3600), stage(Stage::Failed));
        assert!(paths(&root.dir(), version()).iter().all(|p| !p.exists()));
    }
    assert_eq!(files.requests().len(), 2);
    // La tercera del dia no sale, tampoco en otro arranque.
    assert_eq!(fetch(&engine, at + 3 * 3600), stage(Stage::Failed));
    let other = Engine::new(setup(&manifest, &root), now(), 0).unwrap();
    assert_eq!(fetch(&other, at + 4 * 3600), stage(Stage::Failed));
    assert_eq!(files.requests().len(), 2);
    // Al dia siguiente se vuelve a intentar: otra mala (mas larga de lo dicho) y despues la buena.
    assert_eq!(fetch(&engine, at + DAY), stage(Stage::Failed));
    assert_ready(&root, &engine, at + DAY + 3600);
}

#[test]
fn sin_sitio_en_el_disco_no_se_pide() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    let root = Root::new("lleno");
    let free = Arc::new(Mutex::new((3 * SIZE + (200 << 20) - 1) as u64));
    let told = free.clone();
    let engine = announced(Setup { space: Box::new(move |_| Some(*told.lock().unwrap())), ..setup(&manifest, &root) });
    let at = now();
    assert_eq!(fetch(&engine, at), stage(Stage::NoSpace));
    assert_eq!(files.connections(), 0);
    *free.lock().unwrap() += 1;
    assert_ready(&root, &engine, at + 3600);
}

#[test]
fn en_red_de_uso_medido_solo_con_el_boton() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    let root = Root::new("medida");
    let engine = announced(Setup { metered: Box::new(|| Some(true)), ..setup(&manifest, &root) });
    assert_eq!(fetch(&engine, now()), stage(Stage::Metered));
    assert_eq!(files.connections(), 0);
    let view = engine.view(now());
    assert_eq!((view.dot(), view.menu_item().unwrap().1), (Some(false), false));
    engine.force_download(now());
    assert_ready(&root, &engine, now());
}

#[test]
fn ni_http_ni_la_red_local() {
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    plain.set_nonblocking(true).unwrap();
    let http = plain.local_addr().unwrap().port();
    sillar_net::test_public_port(http);
    let private = Server::start(false, |_, s| answer(s, "200 OK", "", &package()));
    for (tag, to) in [("http", format!("http://127.0.0.1:{http}/a")), ("local", url(&private))] {
        let files = redirecting(to);
        let manifest = announcing(&files, &package());
        let root = Root::new(tag);
        let engine = announced(setup(&manifest, &root));
        assert_eq!(fetch(&engine, now()), stage(Stage::Failed), "{tag}");
        assert_eq!(files.requests().len(), 1);
    }
    assert!(plain.accept().is_err());
    assert_eq!(private.requests().len(), 0);
}

/// Una union (no pide permisos, al contrario que un enlace simbolico).
fn junction(link: &Path, target: &Path) {
    #[allow(clippy::disallowed_methods, reason = "prueba: mklink crea la union; no hay renderer que herede nada")]
    let mut mklink = std::process::Command::new("cmd");
    let done = mklink.args(["/d", "/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(done.status.success(), "{done:?}");
}

#[test]
fn una_union_en_la_carpeta_no_se_sigue() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    for (tag, inner) in [("union-propia", "Sillar/Actualizaciones"), ("union-encima", "Sillar")] {
        let root = Root::new(tag);
        let target = root.0.join("ajena");
        std::fs::create_dir_all(&target).unwrap();
        let link = root.0.join(inner.replace('/', "\\"));
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        junction(&link, &target);
        // El estado no es de esta prueba: se escribe donde diga la carpeta, y aqui no se mira.
        let engine = announced(setup(&manifest, &root));
        fetch(&engine, now());
        let written: Vec<String> = walk(&target).into_iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).filter(|n| n != "estado").collect();
        assert!(written.iter().all(|n| n == "Actualizaciones"), "{tag}: {written:?}");
        assert_eq!(files.connections(), 0);
        std::fs::remove_dir(&link).unwrap();
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        if entry.path().is_dir() {
            all.extend(walk(&entry.path()));
        }
        all.push(entry.path());
    }
    all
}

#[test]
fn lo_que_otro_puso_en_la_carpeta_no_se_fia_ni_se_escribe() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    let root = Root::new("puestos");
    let engine = announced(setup(&manifest, &root));
    let dir = root.dir();
    let [partial, done, old] = paths(&dir, version());
    // Un `.parcial` que es otro nombre de un archivo del usuario, un `.paquete` con otra cosa, un
    // `.anterior` que es una union, y un apunte que dice que hay algo que reanudar.
    let victim = root.0.join("del-usuario.txt");
    std::fs::write(&victim, b"no se toca").unwrap();
    std::fs::hard_link(&victim, &partial).unwrap();
    std::fs::write(&done, vec![1; SIZE]).unwrap();
    std::fs::create_dir(root.0.join("ajena")).unwrap();
    junction(&old, &root.0.join("ajena"));
    let record = sillar_update::Record { sha256: Sha256::digest(&package()), etag: Some("\"uno\"".into()), day: 0, bad: 0 };
    std::fs::write(dir.join(RECORD), record.encode()).unwrap();
    // El primer intento pide el resto y el servidor manda entero.
    assert_eq!(fetch(&engine, now()), stage(Stage::Ready));
    assert_eq!(std::fs::read(&victim).unwrap(), b"no se toca");
    assert_eq!(std::fs::read(&done).unwrap(), package());
    assert!(std::fs::read_dir(root.0.join("ajena")).unwrap().next().is_none());
}

#[test]
fn los_restos_se_quitan_y_lo_ajeno_no() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    let root = Root::new("restos");
    let engine = announced(setup(&manifest, &root));
    let dir = root.dir();
    let others = ["sillar-1.0.0.paquete", "sillar-1.0.0.parcial", "sillar-9.9.9.anterior"].map(|n| dir.join(n));
    let foreign = ["nota.txt", "sillar-x.paquete", "sillar-1.0.0.exe"].map(|n| dir.join(n));
    for file in others.iter().chain(&foreign) {
        std::fs::write(file, b"x").unwrap();
    }
    assert_ready(&root, &engine, now());
    assert!(others.iter().all(|f| !f.exists()) && foreign.iter().all(|f| f.exists()));
    // Retirada: se va lo descargado y ya no se ofrece.
    engine.edit(now(), |s| s.latest.as_mut().unwrap().stopped = true);
    engine.tidy(now());
    assert!(!paths(&dir, version())[1].exists());
    assert_eq!(engine.view(now()).status, Status::UpToDate);
    // Ya puesta.
    engine.edit(now(), |s| s.latest.as_mut().unwrap().stopped = false);
    std::fs::write(&paths(&dir, version())[1], package()).unwrap();
    engine.tidy(now());
    assert!(paths(&dir, version())[1].exists());
    let newer = Engine::new(Setup { current: version(), ..setup(&manifest, &root) }, now(), 0).unwrap();
    newer.tidy(now());
    assert!(!paths(&dir, version())[1].exists() && foreign.iter().all(|f| f.exists()));
}

/// Un servidor que manda la mitad y espera a que le digan de seguir.
fn halfway() -> (Server, Sender<()>) {
    let (go, wait) = channel::<()>();
    let wait = Mutex::new(wait);
    let count = AtomicUsize::new(0);
    let files = Server::start(true, move |head, s| {
        if count.fetch_add(1, SeqCst) > 0 {
            let from: usize = header(head, "range").unwrap().trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap();
            let range = format!("Content-Range: bytes {from}-{}/{SIZE}\r\n", SIZE - 1);
            return answer(s, "206 Partial Content", &range, &package()[from..]);
        }
        let head = format!("HTTP/1.1 200 OK\r\nETag: \"uno\"\r\nContent-Length: {SIZE}\r\nConnection: close\r\n\r\n");
        let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(&package()[..SIZE / 2]));
        let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(60));
        let _ = s.write_all(&package()[SIZE / 2..]);
    });
    (files, go)
}

fn until(what: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !what() {
        assert!(Instant::now() < end, "no llega");
        std::thread::yield_now();
    }
}

#[test]
fn dos_a_la_vez_solo_descarga_uno() {
    let (files, go) = halfway();
    let manifest = announcing(&files, &package());
    let root = Root::new("dos");
    let first = announced(setup(&manifest, &root));
    let second = Engine::new(setup(&manifest, &root), now(), 0).unwrap();
    let started = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let task = scope.spawn(|| first.fetch_update(now(), true, &mut || started.store(true, SeqCst)));
        until(|| started.load(SeqCst));
        assert!(matches!(fetch(&second, now()), Status::Download { stage: Stage::Downloading(_), .. }));
        assert_eq!(files.requests().len(), 1);
        go.send(()).unwrap();
        task.join().unwrap();
    });
    assert_ready(&root, &first, now());
    second.fetch_update(now(), false, &mut || {});
    assert_eq!(second.view(now()).status, stage(Stage::Ready));
    assert_eq!(files.requests().len(), 1);
}

fn wait_view(updates: &Updates, done: impl Fn(&View) -> bool) -> View {
    until(|| done(&updates.view()));
    updates.view()
}

fn downloading(view: &View) -> bool {
    matches!(view.status, Status::Download { stage: Stage::Downloading(_), .. })
}

#[test]
fn cerrar_o_apagar_a_mitad_y_seguir_despues() {
    for tag in ["cerrar", "apagar"] {
        let (files, _go) = halfway();
        let manifest = announcing(&files, &package());
        let root = Root::new(tag);
        drop(announced(setup(&manifest, &root)));
        let updates = Updates::with(setup(&manifest, &root));
        // El boton: la descarga no espera al retraso del arranque.
        updates.check_now();
        wait_view(&updates, downloading);
        let off = tag == "apagar";
        if off {
            updates.set_enabled(false);
            wait_view(&updates, |v| matches!(v.status, Status::Available { .. }));
        } else {
            drop(updates);
        }
        // El cerrojo se suelta y lo descargado queda.
        until(|| lock(&root.dir()).is_ok());
        let [partial, done, _] = paths(&root.dir(), version());
        assert!(std::fs::metadata(&partial).unwrap().len() > 0 && !done.exists(), "{tag}");
        assert!(root.dir().join(LOCK).exists());
        let engine = Engine::new(setup(&manifest, &root), now(), 0).unwrap();
        engine.edit(now(), |s| s.enabled = true);
        assert_ready(&root, &engine, now());
        assert!(header(&files.requests()[1], "range").is_some(), "{tag}");
    }
}

#[test]
fn el_hilo_descarga_tras_el_boton_y_en_red_medida_espera_al_otro() {
    let files = download_server(|_, _| Say::Whole(package()));
    let manifest = announcing(&files, &package());
    let root = Root::new("hilo");
    drop(announced(setup(&manifest, &root)));
    let updates = Updates::with(Setup { metered: Box::new(|| Some(true)), ..setup(&manifest, &root) });
    updates.check_now();
    wait_view(&updates, |v| v.status == stage(Stage::Metered));
    assert_eq!(files.connections(), 0);
    updates.download_now();
    wait_view(&updates, |v| v.status == stage(Stage::Ready));
    assert_eq!(files.requests().len(), 1);
}

#[test]
fn instalada_o_suelta() {
    let root = Root::new("copia");
    let folder = root.0.join("Programs").join("Sillar");
    std::fs::create_dir_all(&folder).unwrap();
    let exe = folder.join("sillar.exe");
    assert!(!is_installed(&exe, &folder));
    std::fs::write(folder.join("install.list"), "sillar-install 1\nfile\tsillar.exe\n").unwrap();
    assert!(is_installed(&exe, &folder));
    assert!(is_installed(&folder.join("SILLAR.EXE"), Path::new(&folder.to_str().unwrap().to_uppercase())));
    // Copiada a otro sitio con su lista, o con otro nombre, es suelta.
    assert!(!is_installed(&root.0.join("sillar.exe"), &folder));
    assert!(!is_installed(&folder.join("otro.exe"), &folder));
}
