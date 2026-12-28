//! El cliente contra servidores HTTPS de 127.0.0.1. Las claves se hacen al vuelo y las raices de
//! prueba solo entran por `Setup`, que no sale de este crate.

use crate::engine::{Engine, FILE, SOURCES, Setup};
use crate::view::Status;
use crate::{Updates, net};
use sillar_crypto::fachada::{self, Curve};
use sillar_crypto::{eddsa, prim};
use sillar_net::test_tls_server::{self as tls, Ca, Faults};
use sillar_update::{Artifact, Authorization, DAY, Manifest, PRODUCT, Root, STABLE, State, TRUST, Trust, Version, WINDOWS_X64, sign_manifest};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Plazo que ninguna respuesta buena agota; las pruebas de lo lento ponen el suyo.
const PATIENT: Duration = Duration::from_secs(60);

pub(crate) fn now() -> u64 {
    crate::service::now()
}

fn ca() -> &'static Ca {
    static CA: OnceLock<Ca> = OnceLock::new();
    CA.get_or_init(|| {
        let ca = Ca::new();
        let t = now() as i64;
        sillar_net::test_tls_anchors(Some(vec![ca.certificate(t - DAY as i64, t + 30 * DAY as i64)]));
        ca
    })
}

/// Un servidor HTTPS: `reply` recibe la cabecera de cada peticion y escribe lo que quiera.
pub(crate) struct Server {
    pub(crate) port: u16,
    requests: Arc<Mutex<Vec<String>>>,
    connections: Arc<AtomicUsize>,
}

type Reply = dyn Fn(&str, &mut tls::Stream) + Send + Sync;

impl Server {
    /// `public`: cuenta como de internet; si no, como lo que es, este equipo.
    pub(crate) fn start(public: bool, reply: impl Fn(&str, &mut tls::Stream) + Send + Sync + 'static) -> Server {
        let key = fachada::ec_generate(Curve::P256).unwrap();
        let t = now() as i64;
        let chain = vec![ca().issue(&key, &["127.0.0.1"], t - DAY as i64, t + DAY as i64)];
        let setup = Arc::new(tls::Setup {
            chain,
            key,
            suite: sillar_tls::CipherSuite::AES_128_GCM_SHA256,
            alpn: vec![b"http/1.1".to_vec()],
            faults: Faults::default(),
            http_reply: None,
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        if public {
            sillar_net::test_public_port(port);
        }
        let server = Server { port, requests: Arc::default(), connections: Arc::default() };
        let (requests, connections, reply): (_, _, Arc<Reply>) = (server.requests.clone(), server.connections.clone(), Arc::new(reply));
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                connections.fetch_add(1, SeqCst);
                let (setup, requests, reply) = (setup.clone(), requests.clone(), reply.clone());
                std::thread::spawn(move || {
                    let Ok(mut s) = tls::accept(s, &setup) else { return };
                    let mut head = Vec::new();
                    let mut byte = [0];
                    while !head.ends_with(b"\r\n\r\n") {
                        if s.read(&mut byte).unwrap_or(0) == 0 {
                            return;
                        }
                        head.push(byte[0]);
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    requests.lock().unwrap().push(head.clone());
                    reply(&head, &mut s);
                });
            }
        });
        server
    }

    pub(crate) fn url(&self) -> String {
        format!("https://127.0.0.1:{}/estable.manifest", self.port)
    }

    pub(crate) fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    pub(crate) fn connections(&self) -> usize {
        self.connections.load(SeqCst)
    }
}

pub(crate) fn answer(s: &mut tls::Stream, status: &str, headers: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(body));
}

pub(crate) fn serving(body: Vec<u8>) -> Server {
    Server::start(true, move |_, s| answer(s, "200 OK", "Set-Cookie: rastro=1; Max-Age=600\r\n", &body))
}

pub(crate) fn redirecting(to: String) -> Server {
    Server::start(true, move |_, s| answer(s, "302 Found", &format!("Location: {to}\r\n"), b""))
}

/// Claves de usar y tirar.
pub(crate) struct Keys {
    pub(crate) auth: Authorization,
    pub(crate) publisher: [u8; 32],
    pub(crate) trust: Trust,
}

pub(crate) fn keys() -> &'static Keys {
    static KEYS: OnceLock<Keys> = OnceLock::new();
    KEYS.get_or_init(|| {
        let seed = || {
            let mut s = [0; 32];
            prim::random(&mut s).unwrap();
            s
        };
        let (root, publisher) = (seed(), seed());
        let auth = Authorization::sign(Root::A, &root, 1, eddsa::public_key(&publisher).unwrap()).unwrap();
        Keys { auth, publisher, trust: Trust { roots: [Some(eddsa::public_key(&root).unwrap()), None], min_epoch: 1 } }
    })
}

fn manifest(serial: u64, version: &str) -> Vec<u8> {
    let issued = now() - 3600;
    let m = Manifest {
        product: PRODUCT.into(),
        channel: STABLE.into(),
        serial,
        issued,
        expires: issued + 60 * DAY,
        version: Version::parse(version).unwrap(),
        published: issued,
        windows_min: Version::parse("10.0.22000").unwrap(),
        rollout_hours: 0,
        urgent: false,
        stopped: false,
        notes: "https://example.test/notas".into(),
        artifacts: vec![Artifact { platform: WINDOWS_X64.into(), size: 1, sha256: [7; 32], url: "https://example.test/s.exe".into() }],
    };
    sign_manifest(&m.to_body(), &keys().auth, &keys().publisher).unwrap()
}

/// Una carpeta de estado que se borra al soltarla.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        let dir = std::env::temp_dir().join(format!("sillar-actualiza-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Dir(dir)
    }

    fn state(&self) -> Option<String> {
        std::fs::read_to_string(self.0.join(FILE)).ok()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn setup(sources: &[&Server], dir: &Dir) -> Setup {
    Setup {
        sources: sources.iter().map(|s| s.url()).collect(),
        trust: keys().trust,
        dir: Some(dir.0.clone()),
        current: Version::parse("0.1.0").unwrap(),
        os: Version { major: 10, minor: 0, patch: 26100 },
        publication: true,
        test_mode: false,
        own_tls13: true,
        timeout: PATIENT,
        installed: false,
        metered: Box::new(|| None),
        space: Box::new(|_| None),
    }
}

fn engine(sources: &[&Server], dir: &Dir) -> Engine {
    Engine::new(setup(sources, dir), now(), 0).unwrap()
}

fn available(version: &str) -> Status {
    Status::Available { version: version.into(), urgent: false }
}

#[test]
fn la_peticion_no_lleva_nada_de_mas() {
    let server = serving(manifest(1, "9.9.9"));
    let dir = Dir::new("cabeceras");
    let e = engine(&[&server], &dir);
    // Dos veces: la segunda no devuelve la cookie que dejo la primera.
    assert!(e.check(now(), true) && e.check(now(), true));
    assert_eq!(e.view(now()).status, available("9.9.9"));
    let expected = [
        "GET /estable.manifest HTTP/1.1".to_string(),
        format!("host: 127.0.0.1:{}", server.port),
        "user-agent: SillarUpdate".into(),
        "accept: */*".into(),
        "sec-fetch-site: same-origin".into(),
        "sec-fetch-mode: no-cors".into(),
        "sec-fetch-dest: empty".into(),
        "accept-encoding: gzip, deflate, br, zstd".into(),
    ];
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    for r in requests {
        let lines: Vec<&str> = r.trim_end().split("\r\n").collect();
        assert_eq!(lines, expected);
    }
}

#[test]
fn los_origenes_del_programa_son_https_y_sin_parametros() {
    for url in SOURCES {
        assert!(url.starts_with("https://") && !url.contains(['?', '#', '@']), "{url}");
    }
    let program = Setup::program(false);
    assert_eq!((program.sources.len(), program.trust, program.own_tls13), (2, TRUST, false));
    assert!(Setup::program(true).test_mode);
}

type Change = fn(&mut Setup);

#[test]
fn sin_claves_fuera_de_publicacion_o_en_prueba_no_hay_peticion() {
    let server = serving(manifest(1, "9.9.9"));
    let dir = Dir::new("apagado");
    let cases: [(&str, Change); 4] = [
        ("sin claves", |s| s.trust = TRUST),
        ("sin ser de publicacion", |s| s.publication = false),
        ("en modo de prueba", |s| s.test_mode = true),
        ("sin carpeta", |s| s.dir = None),
    ];
    for (why, change) in cases {
        let mut s = setup(&[&server], &dir);
        // Las raices de este programa estan sin definir: es el caso de hoy.
        change(&mut s);
        assert!(!s.allowed(), "{why}");
        assert!(Engine::new(setup_again(&server, &dir, change), now(), 0).is_none(), "{why}");
        let updates = Updates::with(s);
        updates.notice_painted();
        updates.set_enabled(true);
        updates.check_now();
        let view = updates.view();
        assert_eq!((view.status, view.can_check, view.notice), (Status::NotThisVersion, false, false), "{why}");
    }
    assert_eq!((server.connections(), dir.state()), (0, None));
}

fn setup_again(server: &Server, dir: &Dir, change: Change) -> Setup {
    let mut s = setup(&[server], dir);
    change(&mut s);
    s
}

#[test]
fn solo_tras_el_aviso_una_vez_al_dia_y_nunca_apagado() {
    let server = serving(manifest(1, "9.9.9"));
    let dir = Dir::new("calendario");
    let start = now();
    // El numero al azar 0: dos minutos.
    let e = Engine::new(setup(&[&server], &dir), start, 0).unwrap();
    assert_eq!((e.due_in(start), e.check(start + 1000, false)), (None, false), "sin aviso");
    e.edit(start, |s| s.announced = true).unwrap();
    assert_eq!(e.due_in(start), Some(120));
    assert!(!e.check(start + 119, false));
    assert!(e.check(start + 120, false));
    // Reiniciar no repite.
    let again = Engine::new(setup(&[&server], &dir), start + 200, 0).unwrap();
    assert!(!again.check(start + 1000, false));
    assert_eq!(again.due_in(start + 120 + DAY), Some(0));
    assert_eq!(server.requests().len(), 1);
    e.edit(start, |s| s.enabled = false).unwrap();
    assert_eq!((e.due_in(start + 2 * DAY), e.check(start + 2 * DAY, false)), (None, false));
    assert_eq!(server.requests().len(), 1, "apagado, ninguna");
    assert!(e.check(start + 2 * DAY, true), "salvo la del boton");
    assert_eq!(server.requests().len(), 2);
}

#[test]
fn el_segundo_origen_cuando_el_primero_falla_o_repite_lo_viejo() {
    let body = Arc::new(Mutex::new(Some(manifest(5, "9.9.9"))));
    let b = body.clone();
    let first = Server::start(true, move |_, s| match b.lock().unwrap().clone() {
        Some(body) => answer(s, "200 OK", "", &body),
        None => answer(s, "404 Not Found", "", b"no"),
    });
    let second = serving(manifest(5, "9.9.9"));
    let dir = Dir::new("origenes");
    let e = engine(&[&first, &second], &dir);
    assert!(e.check(now(), true));
    assert_eq!((first.requests().len(), second.requests().len()), (1, 0));
    for (n, bad) in [None, Some(manifest(4, "10.0.0")), Some(b"basura".to_vec())].into_iter().enumerate() {
        *body.lock().unwrap() = bad;
        assert!(e.check(now(), true));
        assert_eq!(second.requests().len(), n + 1);
        assert_eq!(e.view(now()).status, available("9.9.9"));
        assert_eq!(e.load(now()).0.failures, 0);
    }
}

#[test]
fn una_redireccion_a_otro_servidor_publico_se_sigue_sin_nada_de_mas() {
    let other = serving(manifest(1, "9.9.9"));
    let first = redirecting(format!("{}?firma=abc", other.url()));
    let dir = Dir::new("salto");
    let e = engine(&[&first], &dir);
    assert!(e.check(now(), true));
    assert_eq!(e.view(now()).status, available("9.9.9"));
    let seen = other.requests().concat();
    assert!(seen.starts_with("GET /estable.manifest?firma=abc ") && seen.contains("user-agent: SillarUpdate\r\n"), "{seen}");
    assert!(!seen.contains("referer") && !seen.contains("cookie") && !seen.contains("origin:"), "{seen}");
}

/// Un intento contra `source` que no debe traer nada.
fn refused(source: &Server, tag: &str) {
    let dir = Dir::new(tag);
    let e = engine(&[source], &dir);
    assert!(e.check(now(), true));
    let state = e.load(now()).0;
    assert_eq!((state.failures, state.latest, state.succeeded), (1, None, 0), "{tag}");
}

#[test]
fn una_redireccion_a_http_o_a_la_red_local_no_sale() {
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = plain.local_addr().unwrap().port();
    sillar_net::test_public_port(port);
    plain.set_nonblocking(true).unwrap();
    refused(&redirecting(format!("http://127.0.0.1:{port}/estable.manifest")), "a-http");
    assert_eq!(plain.accept().map(|_| ()).map_err(|e| e.kind()), Err(std::io::ErrorKind::WouldBlock), "nadie llamo");
    // Un servidor bueno, pero de este equipo: visto desde fuera, «otra maquina» de la red local.
    let inside = Server::start(false, {
        let body = manifest(1, "9.9.9");
        move |_, s| answer(s, "200 OK", "", &body)
    });
    refused(&redirecting(inside.url()), "a-local");
    assert_eq!(inside.requests().len(), 0);
}

#[test]
fn una_vuelta_de_redirecciones_se_corta() {
    let server = Server::start(true, |_, s| answer(s, "302 Found", "Location: /estable.manifest\r\n", b""));
    refused(&server, "vueltas");
    assert_eq!(server.requests().len(), net::MAX_HOPS + 1);
}

#[test]
fn una_respuesta_sin_fin_o_demasiado_grande_se_corta() {
    let endless = Server::start(true, |_, s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n");
        while s.write_all(&[b'a'; 4096]).is_ok() {}
    });
    refused(&endless, "sin-fin");
    let chunked = Server::start(true, |_, s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
        while s.write_all(b"4\r\nabcd\r\n").is_ok() {}
    });
    refused(&chunked, "a-trozos");
    let huge = Server::start(true, |_, s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 999999999\r\n\r\nx");
    });
    refused(&huge, "enorme");
}

#[test]
fn una_respuesta_lentisima_acaba_en_el_plazo() {
    // Manda de uno en uno sin parar: ningun plazo entre bytes salta, solo el total.
    let trickle = Server::start(true, |_, s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n");
        while s.write_all(b"a").is_ok() {
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let silent = Server::start(true, |_, s| {
        let mut b = [0; 16];
        while s.read(&mut b).is_ok_and(|n| n > 0) {}
    });
    for (server, tag) in [(&trickle, "gota"), (&silent, "mudo")] {
        let dir = Dir::new(tag);
        let mut s = setup(&[server], &dir);
        s.timeout = Duration::from_secs(3);
        let e = Engine::new(s, now(), 0).unwrap();
        assert!(e.check(now(), true));
        assert_eq!(e.load(now()).0.failures, 1, "{tag}");
    }
}

#[test]
fn un_estado_de_otra_version_o_danado() {
    let server = serving(manifest(1, "9.9.9"));
    let dir = Dir::new("formato");
    std::fs::create_dir_all(&dir.0).unwrap();
    let newer = "sillar-actualizaciones 2\nalgo\n";
    std::fs::write(dir.0.join(FILE), newer).unwrap();
    assert!(Engine::new(setup(&[&server], &dir), now(), 0).is_none());
    assert_eq!(dir.state().as_deref(), Some(newer), "no se pisa");
    // Danado: apagado, por si lo estaba; encenderlo lo rehace.
    std::fs::write(dir.0.join(FILE), "rotura").unwrap();
    let e = engine(&[&server], &dir);
    assert_eq!((e.due_in(now() + DAY), e.view(now()).enabled), (None, false));
    let state = e.edit(now(), |s| (s.enabled, s.announced) = (true, true)).unwrap();
    assert_eq!(State::decode(dir.state().unwrap().as_bytes()), sillar_update::Stored::State(Box::new(state)));
    assert_eq!(server.connections(), 0);
}

// Windows no deja sustituir un archivo abierto, y el estado se lee mientras se escribe.
#[test]
fn el_estado_se_guarda_aunque_se_este_leyendo() {
    let dir = Dir::new("leido");
    let engine = engine(&[], &dir);
    assert!(engine.edit(now(), |s| s.tried = 1).is_some());
    let reader = std::fs::File::open(dir.0.join(FILE)).unwrap();
    let closing = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(reader);
    });
    assert!(engine.edit(now(), |s| s.tried = 2).is_some());
    closing.join().unwrap();
    assert_eq!(engine.load(now()).0.tried, 2);
}

/// Espera a que la vista cumpla `done`; el plazo solo evita que la prueba se cuelgue.
fn until(updates: &Updates, done: impl Fn(&crate::View) -> bool) -> crate::View {
    let end = Instant::now() + PATIENT;
    loop {
        let view = updates.view();
        if done(&view) {
            return view;
        }
        assert!(Instant::now() < end, "{view:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn el_hilo_avisa_busca_con_el_boton_y_se_apaga() {
    let server = serving(manifest(1, "9.9.9"));
    let dir = Dir::new("hilo");
    let updates = Updates::with(setup(&[&server], &dir));
    let view = updates.view();
    assert_eq!((view.status, view.notice, view.enabled, view.can_check), (Status::NotYet, true, true, true));
    assert!(updates.take_changed());
    assert!(dir.state().unwrap().contains("avisado no\n"));
    updates.notice_painted();
    assert!(dir.state().unwrap().contains("avisado si\n"));
    updates.dismiss_notice();
    assert!(!updates.view().notice);
    updates.set_enabled(false);
    assert!(!updates.view().enabled);
    assert!(dir.state().unwrap().contains("activado no\n"));
    assert_eq!(server.requests().len(), 0, "antes de los dos minutos y apagado");
    updates.check_now();
    let view = until(&updates, |v| v.status != Status::Checking && v.status != Status::NotYet);
    assert_eq!(view.status, available("9.9.9"));
    assert_eq!(view.dot(), Some(false));
    assert_eq!(view.menu_item().map(|m| m.1), Some(true));
    assert_eq!(server.requests().len(), 1);
}
