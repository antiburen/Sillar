//! `cargo x ensayo-actualizacion`: una actualizacion entera, de la version A a la B, con el navegador de
//! verdad compilado para ensayar (`sillar-rehearsal`). Las claves son de usar y tirar y no salen de la
//! memoria de este proceso; el manifiesto y el paquete los sirve 127.0.0.1; todo se instala en carpetas
//! temporales con un registro de mentira, y ninguna ventana llega a mostrarse. Ver
//! `docs/estado/actualizaciones.md`.

use crate::proceso;
use sillar_crypto::eddsa;
use sillar_rehearsal::{Fail, MARK, ROOT_FILE, Stamp};
use sillar_sys::process::{Process, ProcessAccess};
use sillar_update::{Artifact, Authorization, DAY, Manifest, PRODUCT, Root, STABLE, Sha256, Version, WINDOWS_X64, sign_manifest};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const A: &str = "0.1.0";
const B: &str = "0.2.0";
/// Lo que se espera como mucho a que acabe un arranque con todo lo que lance.
const LIMIT: Duration = Duration::from_secs(150);
const TITLE: &str = "sesion-ensayo";
const PAGE: &str = "<!doctype html><title>sesion-ensayo</title><p>La pestana que ha de volver.";

/// Los pasos de `sillar-upgrade` en los que se corta, a la ida y a la vuelta.
const STEPS: [&str; 9] = ["Copied", "Tried", "Saved", "Marked", "Launched", "Waited", "Renamed", "Recorded", "Registered"];
const WAY_BACK: [&str; 6] = ["Marked", "Launched", "Waited", "Renamed", "Recorded", "Registered"];

/// Si el ejecutable es una compilacion de ensayo, tambien con el texto en UTF-16.
pub fn marcado(program: &[u8]) -> bool {
    let has = |mark: &[u8]| program.windows(mark.len()).any(|w| w[0] == mark[0] && w == mark);
    let wide: Vec<u8> = MARK.encode_utf16().flat_map(u16::to_le_bytes).collect();
    has(MARK.as_bytes()) || has(&wide)
}

type Check<T = ()> = Result<T, String>;

fn ensure(ok: bool, what: impl Into<String>) -> Check {
    if ok { Ok(()) } else { Err(what.into()) }
}

fn io<T>(what: &str, result: std::io::Result<T>) -> Check<T> {
    result.map_err(|e| format!("{what}: {e}"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

// --- El servidor -----------------------------------------------------------------------------

#[derive(Clone, Copy, Default, PartialEq)]
enum Cut {
    #[default]
    None,
    /// Cierra a la mitad.
    Close,
    /// Manda la mitad y no dice mas.
    Stall,
}

#[derive(Default)]
struct Served {
    manifest: Vec<u8>,
    package: Arc<Vec<u8>>,
    /// Vale para la siguiente descarga.
    cut: Cut,
    requests: Vec<String>,
}

#[derive(Clone)]
struct Server {
    port: u16,
    served: Arc<Mutex<Served>>,
}

impl Server {
    fn start() -> Check<Server> {
        let listener = io("escuchar en 127.0.0.1", TcpListener::bind("127.0.0.1:0"))?;
        let port = io("puerto", listener.local_addr())?.port();
        let served: Arc<Mutex<Served>> = Arc::default();
        let shared = served.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let served = shared.clone();
                std::thread::spawn(move || serve(stream, &served));
            }
        });
        Ok(Server { port, served })
    }

    fn get(&self) -> std::sync::MutexGuard<'_, Served> {
        self.served.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set(&self, manifest: Vec<u8>, package: &Arc<Vec<u8>>) {
        *self.get() = Served { manifest, package: package.clone(), ..Served::default() };
    }

    fn asked(&self, path: &str) -> usize {
        self.get().requests.iter().filter(|r| r.starts_with(path)).count()
    }
}

fn serve(mut stream: TcpStream, served: &Mutex<Served>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") && head.len() < 16384 && stream.read_exact(&mut byte).is_ok() {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let path = head.split(' ').nth(1).unwrap_or("").to_string();
    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|h| h.0.eq_ignore_ascii_case(name)).map(|h| h.1.trim().to_string()));
    let range = header("range");
    let (body, cut) = {
        let mut s = served.lock().unwrap_or_else(|e| e.into_inner());
        s.requests.push(format!("{path} {}", range.as_deref().unwrap_or("")));
        match path.as_str() {
            "/estable.manifest" => (Some(Arc::new(s.manifest.clone())), Cut::None),
            "/pagina" => (Some(Arc::new(PAGE.as_bytes().to_vec())), Cut::None),
            "/paquete" => (Some(s.package.clone()), std::mem::take(&mut s.cut)),
            _ => (None, Cut::None),
        }
    };
    let Some(body) = body else {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    let from = range.as_deref().and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok()).filter(|&n| n < body.len());
    let kind = if path == "/pagina" { "text/html" } else { "application/octet-stream" };
    let (status, extra) = match from {
        Some(n) => ("206 Partial Content", format!("Content-Range: bytes {n}-{}/{}\r\n", body.len() - 1, body.len())),
        None => ("200 OK", String::new()),
    };
    let rest = &body[from.unwrap_or(0)..];
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nETag: \"ensayo\"\r\n{extra}Connection: close\r\n\r\n", rest.len());
    let sent = if cut == Cut::None { rest.len() } else { rest.len() / 2 };
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&rest[..sent])).and_then(|()| stream.flush());
    if cut == Cut::Stall {
        // Hasta que el otro lado se vaya.
        let _ = stream.set_read_timeout(Some(Duration::from_secs(600)));
        let _ = stream.read(&mut byte);
    }
}

// --- Las claves y lo firmado -----------------------------------------------------------------

struct Keys {
    roots: [[u8; 32]; 2],
    publisher: [u8; 32],
    authorization: Authorization,
}

impl Keys {
    fn new() -> Check<Keys> {
        let mut seeds = [[0u8; 32]; 3];
        for seed in &mut seeds {
            io("azar", sillar_sys::random::bytes(seed))?;
        }
        let public = |seed: &[u8; 32]| eddsa::public_key(seed).map_err(|_| "clave".to_string());
        let authorization = Authorization::sign(Root::A, &seeds[0], 1, public(&seeds[2])?).map_err(|e| e.to_string())?;
        Ok(Keys { roots: [public(&seeds[0])?, public(&seeds[1])?], publisher: seeds[2], authorization })
    }

    /// El manifiesto firmado que anuncia `package` como `version`, emitido hace `age` segundos.
    fn manifest(&self, server: &Server, version: &str, package: &[u8], age: u64) -> Check<Vec<u8>> {
        let issued = now() - age;
        let version = Version::parse(version).ok_or("version")?;
        let url = format!("https://127.0.0.1:{}/paquete", server.port);
        let artifact = Artifact { platform: WINDOWS_X64.into(), size: package.len() as u64, sha256: Sha256::digest(package), url };
        let manifest = Manifest {
            product: PRODUCT.into(),
            channel: STABLE.into(),
            serial: issued,
            issued,
            expires: issued + 30 * DAY,
            version,
            published: issued,
            windows_min: Version { major: 10, minor: 0, patch: 0 },
            rollout_hours: 0,
            urgent: false,
            stopped: false,
            notes: "https://example.test/notas".into(),
            artifacts: vec![artifact],
        };
        sign_manifest(&manifest.to_body(), &self.authorization, &self.publisher).map_err(|e| e.to_string())
    }
}

// --- La carpeta de un ensayo -----------------------------------------------------------------

/// Lo comun a todos: el programa compilado, las claves, el servidor y las licencias.
struct Bench {
    base: PathBuf,
    program: Vec<u8>,
    texts: Vec<u8>,
    keys: Keys,
    server: Server,
}

impl Bench {
    /// El instalador de una version: el programa, su sello y las licencias, como en la publicacion.
    fn package(&self, root: &Path, version: &str, fail: Fail) -> Arc<Vec<u8>> {
        let stamp = Stamp { version: version.into(), roots: self.keys.roots, port: self.server.port, root: root.into(), fail };
        let mut out = self.program.clone();
        out.extend(stamp.encode());
        out.extend_from_slice(&self.texts);
        Arc::new(out)
    }

    /// Una carpeta nueva con la A instalada por su instalador y el servidor anunciando la B.
    fn scene(&self, name: &str, fail: Fail) -> Check<Scene<'_>> {
        let root = self.base.join(name);
        let scene = Scene { a: self.package(&root, A, Fail::None), b: self.package(&root, B, fail), root, bench: self };
        for folder in ["temp", "descargas", "home/AppData/Local", "home/AppData/Roaming", "home/Desktop"] {
            io("carpeta", std::fs::create_dir_all(scene.root.join(folder)))?;
        }
        io("marca de la carpeta", std::fs::write(scene.root.join(ROOT_FILE), ""))?;
        let setup = scene.root.join("descargas").join("sillar-setup-ensayo.exe");
        io("instalador", std::fs::write(&setup, scene.a.as_slice()))?;
        let code = scene.run(&setup, &["--install".into(), "--silent".into()])?;
        ensure(code == Some(0) && scene.installed() == "A", format!("instalar la A: codigo {code:?}, instalado {}", scene.installed()))?;
        scene.serve(&scene.b)?;
        Ok(scene)
    }
}

struct Scene<'a> {
    bench: &'a Bench,
    root: PathBuf,
    a: Arc<Vec<u8>>,
    b: Arc<Vec<u8>>,
}

impl Scene<'_> {
    fn serve(&self, package: &Arc<Vec<u8>>) -> Check {
        let manifest = self.bench.keys.manifest(&self.bench.server, B, package, 60)?;
        self.bench.server.set(manifest, package);
        Ok(())
    }

    fn server(&self) -> &Server {
        &self.bench.server
    }

    fn folder(&self) -> PathBuf {
        self.root.join("programas").join("Sillar")
    }

    fn updates(&self, name: &str) -> PathBuf {
        self.root.join("local").join("Sillar").join("Actualizaciones").join(name)
    }

    fn package_file(&self) -> PathBuf {
        self.updates(&format!("sillar-{B}.paquete"))
    }

    /// Que version es un archivo de la carpeta del programa.
    fn which(&self, name: &str) -> &'static str {
        match std::fs::read(self.folder().join(name)) {
            Err(_) => "falta",
            Ok(data) if data == *self.a => "A",
            Ok(data) if data == *self.b => "B",
            Ok(_) => "otra",
        }
    }

    fn installed(&self) -> &'static str {
        self.which("sillar.exe")
    }

    fn journal(&self) -> String {
        std::fs::read_to_string(self.root.join("arranques.log")).unwrap_or_default()
    }

    /// Cuantos apuntes empiezan por `what`.
    fn logged(&self, what: &str) -> usize {
        self.journal().lines().filter(|l| l.starts_with(what)).count()
    }

    fn state(&self) -> String {
        std::fs::read_to_string(self.folder().join("cambio.estado")).unwrap_or_default()
    }

    /// Lanza un programa de la carpeta y espera a que acabe, con todo lo que el haya lanzado: heredan
    /// su salida, y hasta que no la suelta el ultimo no se cierra.
    fn start(&self, program: &Path, args: &[String]) -> Check<Running> {
        let home = self.root.join("home");
        let mut command = proceso::programa(&program.to_string_lossy());
        command.args(args).current_dir(&self.root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        command.env("USERPROFILE", &home).env("LOCALAPPDATA", home.join("AppData/Local")).env("APPDATA", home.join("AppData/Roaming"));
        command.env("TEMP", self.root.join("temp")).env("TMP", self.root.join("temp"));
        let mut child = io("lanzar", command.spawn())?;
        let mut out = child.stdout.take().ok_or("sin salida")?;
        let (done, wait) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut out, &mut std::io::sink());
            let _ = done.send(child.wait().ok().and_then(|s| s.code()));
        });
        Ok(Running { wait })
    }

    fn finish(&self, running: Running) -> Check<Option<i32>> {
        running.wait.recv_timeout(LIMIT).map_err(|_| {
            self.kill_all();
            format!("sigue en marcha a los {} s; apuntes:\n{}", LIMIT.as_secs(), self.journal())
        })
    }

    fn run(&self, program: &Path, args: &[String]) -> Check<Option<i32>> {
        let running = self.start(program, args)?;
        self.finish(running)
    }

    /// Los procesos apuntados que aun corran desde esta carpeta.
    fn kill_all(&self) {
        let inside = std::fs::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let inside = inside.to_string_lossy().trim_start_matches(r"\\?\").to_lowercase();
        for pid in self.journal().lines().filter_map(|l| l.split(' ').nth(2)?.parse::<u32>().ok()) {
            let Ok(process) = Process::open(pid, ProcessAccess::Manage) else { continue };
            if process.image_path().is_ok_and(|p| p.to_string_lossy().to_lowercase().contains(&inside)) {
                let _ = process.terminate(Duration::from_secs(10));
            }
        }
    }

    fn script(&self, lines: &[&str]) -> Check {
        io("guion", std::fs::write(self.root.join("guion"), lines.join("\n") + "\n"))
    }

    /// El navegador instalado, conducido por el guion.
    fn open(&self, lines: &[&str]) -> Check<Running> {
        self.script(lines)?;
        let args = [
            format!("--perfil={}", self.root.join("perfil").display()),
            format!("--prueba={}", self.root.join("guion").display()),
            "--sin-gpu".into(),
            "--lang=es".into(),
        ];
        self.start(&self.folder().join("sillar.exe"), &args)
    }

    fn browse(&self, lines: &[&str]) -> Check<Option<i32>> {
        let running = self.open(lines)?;
        self.finish(running)
    }

    /// Abre, pinta la primera ventana y sale; `true` si llego a pintar.
    fn paints(&self) -> Check<bool> {
        let shot = self.root.join("abre.png");
        let _ = std::fs::remove_file(&shot);
        self.browse(&["capturar abre.png", "salir"])?;
        Ok(shot.is_file())
    }

    /// Busca y descarga la B sin instalarla.
    fn download(&self) -> Check {
        self.browse(&["capturar uno.png", "esperar_version_lista", "salir"])?;
        ensure(self.package_file().is_file() && self.installed() == "A", format!("no se descargo la B; apuntes:\n{}", self.journal()))
    }

    /// Espera a que exista `name` en la carpeta.
    fn appears(&self, name: &str) -> Check {
        let since = Instant::now();
        while !self.root.join(name).is_file() {
            ensure(since.elapsed() < LIMIT, format!("no aparece {name}; apuntes:\n{}", self.journal()))?;
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// La A abre una pagina, encuentra la B, la descarga y se pulsa «Reiniciar para actualizar». La
    /// que abra despues ha de traer la pestana.
    fn relaunch(&self) -> Check {
        let go = format!("navegar http://127.0.0.1:{}/pagina", self.server().port);
        let title = format!("esperar_titulo {TITLE} 60");
        let running = self.open(&[&go, &title, "capturar uno.png", "esperar_version_lista", "orden reiniciar"])?;
        // Leido ya el guion, se deja el de la que abra despues.
        self.appears("uno.png")?;
        self.script(&[&title, "capturar dos.png", "salir"])?;
        self.finish(running)?;
        Ok(())
    }
}

struct Running {
    wait: mpsc::Receiver<Option<i32>>,
}

// --- Los caminos -----------------------------------------------------------------------------

fn updates(bench: &Bench) -> Check<String> {
    let scene = bench.scene("actualiza", Fail::None)?;
    scene.relaunch()?;
    let journal = scene.journal();
    ensure(scene.installed() == "B", format!("no quedo la B; apuntes:\n{journal}"))?;
    ensure(scene.which("sillar-anterior.exe") == "A", "la A no quedo guardada")?;
    ensure(scene.logged(&format!("ensayo {B}")) == 1 && scene.logged(&format!("arranque {B}")) == 1, format!("apuntes:\n{journal}"))?;
    ensure(scene.root.join("dos.png").is_file(), "la B no trajo la pestana de la sesion")?;
    let registry = io("registro", std::fs::read_to_string(scene.root.join("registro.txt")))?;
    ensure(registry.contains(&format!("DisplayVersion\t{B}")), "el registro no dice la B")?;
    ensure(scene.state().contains("buenos") || !scene.state().is_empty(), "sin estado del cambio")?;
    // Otros dos arranques buenos: la anterior aun se guarda (siete dias).
    ensure(scene.paints()? && scene.paints()? && scene.which("sillar-anterior.exe") == "A", "la B no sigue abriendo")?;
    Ok(format!("A busca, baja, ensaya, reinicia y queda la B con la pestana; A guardada; GET /paquete x{}", scene.server().asked("/paquete")))
}

fn on_start(bench: &Bench) -> Check<String> {
    let scene = bench.scene("al-arrancar", Fail::None)?;
    scene.download()?;
    ensure(scene.paints()? && scene.installed() == "B", format!("no entro al arrancar; apuntes:\n{}", scene.journal()))?;
    Ok("lo descargado se pone al siguiente arranque, antes de abrir".into())
}

fn uninstalls(bench: &Bench) -> Check<String> {
    let scene = bench.scene("desinstalar", Fail::None)?;
    scene.relaunch()?;
    ensure(scene.installed() == "B", "no se llego a actualizar")?;
    let program = scene.folder().join("sillar.exe");
    let code = scene.run(&program, &["--uninstall".into(), "--silent".into(), "--delete-profile".into()])?;
    ensure(code == Some(0), format!("desinstalar salio con {code:?}"))?;
    let registry = std::fs::read_to_string(scene.root.join("registro.txt")).unwrap_or_default();
    ensure(registry.trim().is_empty(), format!("quedan valores del registro:\n{registry}"))?;
    for gone in ["programas/Sillar", "local/Sillar/Actualizaciones", "inicio/Sillar.lnk", "escritorio/Sillar.lnk", "perfil"] {
        ensure(!scene.root.join(gone).exists(), format!("queda {gone}: {}", list(&scene.root.join(gone))))?;
    }
    let aside = list(&scene.root.join("temp"));
    Ok(format!("sin programa, registro, accesos, Actualizaciones ni perfil; en temporales: [{aside}]"))
}

fn list(folder: &Path) -> String {
    let names = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    names.collect::<Vec<_>>().join(", ")
}

fn does_not_start(bench: &Bench) -> Check<String> {
    let scene = bench.scene("no-arranca", Fail::Start)?;
    scene.relaunch()?;
    ensure(scene.installed() == "B", format!("la B tenia que entrar; apuntes:\n{}", scene.journal()))?;
    let mut launches = 0;
    while scene.installed() != "A" {
        launches += 1;
        ensure(launches <= 5, format!("no vuelve a la A; apuntes:\n{}", scene.journal()))?;
        scene.browse(&[&format!("esperar_titulo {TITLE} 60"), "capturar dos.png", "salir"])?;
    }
    let journal = scene.journal();
    let dead = scene.logged(&format!("muere {B}"));
    ensure(scene.logged(&format!("aviso {A}")) == 1, format!("no lo cuenta; apuntes:\n{journal}"))?;
    ensure(scene.root.join("dos.png").is_file(), "la A no trajo la pestana de la sesion")?;
    let notice = journal.lines().find_map(|l| l.strip_prefix(&format!("aviso {A} "))).unwrap_or("").to_string();
    // La mala no se reintenta aunque el manifiesto la siga anunciando.
    let tried = scene.logged(&format!("ensayo {B}"));
    scene.browse(&["capturar tres.png", "esperar 4000", "salir"])?;
    ensure(scene.paints()? && scene.installed() == "A" && scene.logged(&format!("ensayo {B}")) == tried, "vuelve a intentar la mala")?;
    Ok(format!("la B muere {dead} veces, vuelve la A tras {launches} arranques mas y dice: «{notice}»; no la reintenta"))
}

fn fails_trial(bench: &Bench, name: &str, fail: Fail) -> Check<String> {
    let scene = bench.scene(name, fail)?;
    scene.download()?;
    let since = Instant::now();
    ensure(scene.paints()?, "la A no abrio")?;
    let took = since.elapsed().as_secs();
    ensure(scene.installed() == "A" && scene.which("sillar-nuevo.exe") == "falta", format!("apuntes:\n{}", scene.journal()))?;
    ensure(scene.paints()? && scene.logged(&format!("ensayo {B}")) == 1 && scene.installed() == "A", "se vuelve a ensayar enseguida")?;
    Ok(format!("no se instala nada y la A abre ({took} s con el ensayo); no se reintenta en el siguiente arranque"))
}

/// El servidor ofrece algo que no vale: ni se descarga ni se instala.
fn rejected(bench: &Bench, name: &str, downloads: bool, change: impl FnOnce(&Scene<'_>) -> Check) -> Check<String> {
    let scene = bench.scene(name, Fail::None)?;
    change(&scene)?;
    scene.browse(&["capturar uno.png", "esperar 6000", "salir"])?;
    let server = scene.server();
    ensure(server.asked("/estable.manifest") > 0, "no llego a preguntar")?;
    let asked = server.asked("/paquete");
    ensure((asked > 0) == downloads, format!("GET /paquete x{asked}"))?;
    ensure(!scene.package_file().exists(), "quedo un paquete")?;
    ensure(scene.paints()? && scene.installed() == "A" && scene.logged("ensayo ") == 0, format!("apuntes:\n{}", scene.journal()))?;
    Ok(format!("no se instala nada; GET /paquete x{asked}"))
}

fn altered_on_disk(bench: &Bench) -> Check<String> {
    let scene = bench.scene("cambiado-en-disco", Fail::None)?;
    scene.download()?;
    let mut data = io("leer", std::fs::read(scene.package_file()))?;
    let at = data.len() / 2;
    data[at] ^= 1;
    io("cambiar", std::fs::write(scene.package_file(), data))?;
    ensure(scene.paints()? && scene.installed() == "A" && scene.logged("ensayo ") == 0, format!("apuntes:\n{}", scene.journal()))?;
    Ok("el paquete tocado despues de descargado no se ejecuta ni se instala".into())
}

fn half(scene: &Scene<'_>) -> u64 {
    std::fs::metadata(scene.updates(&format!("sillar-{B}.parcial"))).map_or(0, |m| m.len())
}

/// Tras un corte a media descarga: se reanuda con `Range` y la B acaba entrando.
fn resumes(scene: &Scene<'_>, got: u64) -> Check<String> {
    scene.download()?;
    let ranged = scene.server().get().requests.iter().any(|r| r == &format!("/paquete bytes={got}-"));
    ensure(ranged, format!("no reanudo desde {got}: {:?}", scene.server().get().requests))?;
    ensure(scene.paints()? && scene.installed() == "B", "la B no entro")?;
    Ok(format!("quedan {got} B en .parcial, se reanuda con Range y entra la B"))
}

fn network_cut(bench: &Bench) -> Check<String> {
    let scene = bench.scene("corte-red", Fail::None)?;
    scene.server().get().cut = Cut::Close;
    scene.browse(&["capturar uno.png", "esperar 5000", "salir"])?;
    let got = half(&scene);
    ensure(got > 0 && !scene.package_file().exists() && scene.installed() == "A", format!("{got} B descargados"))?;
    resumes(&scene, got)
}

fn killed_downloading(bench: &Bench) -> Check<String> {
    let scene = bench.scene("corte-descargando", Fail::None)?;
    scene.server().get().cut = Cut::Stall;
    let running = scene.open(&["capturar uno.png", "esperar 600000", "salir"])?;
    let since = Instant::now();
    let mut got = 0;
    while got == 0 || got != half(&scene) {
        got = half(&scene);
        ensure(since.elapsed() < LIMIT, "no empieza a descargar")?;
        std::thread::sleep(Duration::from_millis(500));
    }
    scene.kill_all();
    scene.finish(running)?;
    let got = half(&scene);
    ensure(scene.installed() == "A", "se instalo algo")?;
    resumes(&scene, got)
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() { copy_tree(&entry.path(), &target)? } else { std::fs::copy(entry.path(), target).map(drop)? }
    }
    Ok(())
}

fn restore(snapshot: &Path, root: &Path) -> Check {
    let since = Instant::now();
    // Lo recien cerrado puede tardar en soltarse.
    while root.exists() && std::fs::remove_dir_all(root).is_err() {
        ensure(since.elapsed() < Duration::from_secs(20), format!("no se puede rehacer {}", root.display()))?;
        std::thread::sleep(Duration::from_millis(200));
    }
    io("copiar la carpeta", copy_tree(snapshot, root))
}

/// Arranca hasta que quede `expected` abriendo. En cada arranque ha de haber un `sillar.exe` entero.
fn settles(scene: &Scene<'_>, step: &str, expected: &str) -> Check<u32> {
    for launch in 1..=4 {
        let painted = scene.paints()?;
        let is = scene.installed();
        ensure(is == "A" || is == "B", format!("{step}: sillar.exe {is}; apuntes:\n{}", scene.journal()))?;
        if painted && is == expected {
            return Ok(launch);
        }
    }
    Err(format!("{step}: no queda {expected} abriendo; apuntes:\n{}", scene.journal()))
}

/// Como si hubiera pasado el plazo de una version que ha de esperar.
fn time_passes(scene: &Scene<'_>, step: &str) -> Check {
    let state = scene.state();
    let waiting = state.lines().find(|l| l.starts_with(&format!("fallo {B} 1 ")));
    ensure(waiting.is_some(), format!("{step}: la B no quedo esperando:\n{state}"))?;
    let past = state.replace(waiting.unwrap_or_default(), &format!("fallo {B} 1 0"));
    io("estado", std::fs::write(scene.folder().join("cambio.estado"), past))
}

/// Corta el programa en `step` y arranca hasta que se asiente en `expected`.
fn cut_at(scene: &Scene<'_>, step: &str, expected: &str) -> Check<u32> {
    io("cortar", std::fs::write(scene.root.join("cortar"), step))?;
    scene.paints()?;
    ensure(scene.logged(&format!("corte {step} ")) == 1, format!("{step}: no se llego a cortar; apuntes:\n{}", scene.journal()))?;
    let is = scene.installed();
    ensure(is == "A" || is == "B", format!("{step}, tras el corte: sillar.exe {is}"))?;
    settles(scene, step, expected)
}

fn cuts(bench: &Bench, name: &str, steps: &[(&str, bool)], fail: Fail, prepare: impl Fn(&Scene<'_>) -> Check) -> Check<String> {
    let scene = bench.scene(name, fail)?;
    prepare(&scene)?;
    let snapshot = bench.base.join(format!("{name}.copia"));
    restore(&scene.root, &snapshot)?;
    let end = if fail == Fail::Start { "A" } else { "B" };
    let mut launches = Vec::new();
    for &(step, waits) in steps {
        restore(&snapshot, &scene.root)?;
        if waits {
            // Cortado sin saber como acabo: se sigue con la A y la B espera una hora.
            let n = cut_at(&scene, step, "A")?;
            time_passes(&scene, step)?;
            settles(&scene, step, end)?;
            launches.push(format!("{step} {n} (A; pasada la hora, {end})"));
        } else {
            launches.push(format!("{step} {}", cut_at(&scene, step, end)?));
        }
    }
    Ok(format!("cortado en cada paso siempre abre y acaba en {end} (arranques hasta verlo: {})", launches.join(", ")))
}

fn cuts_forward(bench: &Bench) -> Check<String> {
    // Sin el que activa en marcha, o muerto antes de renombrar.
    let steps = STEPS.map(|s| (s, s == "Marked" || s == "Waited"));
    cuts(bench, "cortes-ida", &steps, Fail::None, |scene| scene.download())
}

fn cuts_back(bench: &Bench) -> Check<String> {
    cuts(bench, "cortes-vuelta", &WAY_BACK.map(|s| (s, false)), Fail::Start, |scene| {
        scene.download()?;
        for _ in 0..3 {
            scene.paints()?;
        }
        ensure(scene.installed() == "B" && scene.logged(&format!("muere {B}")) == 3, format!("apuntes:\n{}", scene.journal()))
    })
}

fn bad_signature(bench: &Bench) -> Check<String> {
    rejected(bench, "firma-mala", false, |scene| {
        let mut served = scene.server().get();
        let at = served.manifest.len() - 2;
        served.manifest[at] ^= 1;
        Ok(())
    })
}

fn other_key(bench: &Bench) -> Check<String> {
    let other = Keys::new()?;
    rejected(bench, "otras-claves", false, |scene| {
        let manifest = other.manifest(scene.server(), B, &scene.b, 60)?;
        scene.server().get().manifest = manifest;
        Ok(())
    })
}

fn expired(bench: &Bench) -> Check<String> {
    rejected(bench, "caducado", false, |scene| {
        let manifest = bench.keys.manifest(scene.server(), B, &scene.b, 40 * DAY)?;
        scene.server().get().manifest = manifest;
        Ok(())
    })
}

fn older(bench: &Bench) -> Check<String> {
    rejected(bench, "version-menor", false, |scene| {
        let manifest = bench.keys.manifest(scene.server(), "0.0.9", &scene.b, 60)?;
        scene.server().get().manifest = manifest;
        Ok(())
    })
}

fn altered_package(bench: &Bench) -> Check<String> {
    rejected(bench, "paquete-cambiado", true, |scene| {
        let mut other = scene.b.to_vec();
        let at = other.len() / 2;
        other[at] ^= 1;
        scene.server().get().package = Arc::new(other);
        Ok(())
    })
}

type Path_ = fn(&Bench) -> Check<String>;

const PATHS: [(&str, Path_); 15] = [
    ("actualiza", updates),
    ("al-arrancar", on_start),
    ("no-arranca", does_not_start),
    ("falla-ensayo", |b| fails_trial(b, "falla-ensayo", Fail::Trial)),
    ("ensayo-colgado", |b| fails_trial(b, "ensayo-colgado", Fail::Hang)),
    ("paquete-cambiado", altered_package),
    ("cambiado-en-disco", altered_on_disk),
    ("firma-mala", bad_signature),
    ("otras-claves", other_key),
    ("caducado", expired),
    ("version-menor", older),
    ("corte-red", network_cut),
    ("corte-descargando", killed_downloading),
    ("cortes-ida", cuts_forward),
    ("cortes-vuelta", cuts_back),
];
const LAST: (&str, Path_) = ("desinstalar", uninstalls);

/// Compila el programa de ensayo en su perfil, que no comparte carpeta con lo que se publica.
fn build(raiz: &Path) -> Check<PathBuf> {
    let mut command = proceso::cargo(raiz);
    command.args(["build", "--profile", "ensayo", "-p", "sillar", "--features", "ensayo", "--locked"]).env_remove("SILLAR_PUBLICACION");
    ensure(proceso::ejecutar("compilar la version de ensayo", &mut command).0, "no compila")?;
    Ok(executable(raiz, "ensayo"))
}

/// Donde deja cargo el navegador de un perfil.
pub fn executable(raiz: &Path, profile: &str) -> PathBuf {
    let target = proceso::datos_locales(raiz);
    target.parent().unwrap_or(&target).join(profile).join("sillar.exe")
}

/// `ensayo-actualizacion [--sin-compilar] [--conservar] [--solo <camino,...>]`.
pub fn ejecutar(raiz: &Path, args: &[String]) -> Result<(), String> {
    ensure(cfg!(windows), "el ensayo es de la version de Windows: en Linux las actualizaciones llegan con el sistema")?;
    let tiene = |f: &str| args.iter().any(|a| a == f);
    let only: Vec<&str> = args.iter().position(|a| a == "--solo").and_then(|i| args.get(i + 1)).map(|s| s.split(',').collect()).unwrap_or_default();
    let all: Vec<(&str, Path_)> = PATHS.into_iter().chain([LAST]).collect();
    if let Some(unknown) = only.iter().find(|n| !all.iter().any(|p| p.0 == **n)) {
        return Err(format!("no hay un camino `{unknown}`: {}", all.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")));
    }
    let since = Instant::now();
    let exe = if tiene("--sin-compilar") { executable(raiz, "ensayo") } else { build(raiz)? };
    let compiled = since.elapsed().as_secs();
    let program = io(&exe.display().to_string(), std::fs::read(&exe))?;
    ensure(marcado(&program), "lo compilado no lleva la marca de ensayo")?;

    let base = std::env::temp_dir().join(format!("sillar-ensayo-actualizacion-{}", std::process::id()));
    io("carpeta del ensayo", std::fs::create_dir_all(&base))?;
    let mut texts = io("LICENSE", std::fs::read(raiz.join("LICENSE")))?;
    let notices = io("avisos", std::fs::read(raiz.join("THIRD-PARTY-NOTICES.txt")))?;
    let lengths = [texts.len() as u32, notices.len() as u32];
    texts.extend(notices);
    texts.extend(lengths.iter().flat_map(|n| n.to_le_bytes()));
    texts.extend_from_slice(b"SILLARL1");
    let bench = Bench { base: base.clone(), program, texts, keys: Keys::new()?, server: Server::start()? };

    let mut failed = 0;
    let started = Instant::now();
    for (name, path) in all.iter().filter(|p| only.is_empty() || only.contains(&p.0)) {
        let since = Instant::now();
        let result = path(&bench);
        let took = since.elapsed().as_secs_f64();
        match result {
            Ok(what) => println!("bien   {name} ({took:.1} s): {what}"),
            Err(why) => {
                failed += 1;
                println!("FALLA  {name} ({took:.1} s): {why}");
            }
        }
        if !tiene("--conservar") && base.join(name).exists() {
            let _ = std::fs::remove_dir_all(base.join(name));
            let _ = std::fs::remove_dir_all(base.join(format!("{name}.copia")));
        }
    }
    println!("compilar: {compiled} s; ensayar: {} s", started.elapsed().as_secs());
    if tiene("--conservar") {
        println!("carpetas en {}", base.display());
    } else if std::fs::remove_dir_all(&base).is_err() && base.exists() {
        println!("no se pudo borrar {}", base.display());
    }
    ensure(failed == 0, format!("{failed} camino(s) fallan"))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_marca_se_ve_en_ascii_y_en_utf16() {
        assert!(!marcado(b"un programa cualquiera"));
        assert!(marcado(format!("x{MARK}y").as_bytes()));
        let wide: Vec<u8> = MARK.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(marcado(&[b"MZ".as_slice(), &wide].concat()));
    }

    /// Los guiones de publicacion buscan la misma marca, escrita a mano.
    #[test]
    fn la_publicacion_busca_la_marca_y_no_compila_el_ensayo() {
        let raiz = proceso::raiz();
        for file in [".github/workflows/release.yml", ".github/scripts/package-release.ps1"] {
            let text = std::fs::read_to_string(raiz.join(file)).expect(file);
            assert!(text.contains(MARK), "{file} no busca la marca");
            assert!(!text.contains("--features") && !text.contains("--profile ensayo"), "{file}");
        }
    }
}
