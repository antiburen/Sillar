//! Linux, de extremo a extremo: el ejecutable del navegador en modo de prueba contra el compositor
//! de mentira abre una pagina de `127.0.0.1` y una `file:`, las dibuja un renderer aislado de
//! verdad y se usan (escribir, pulsar, rueda, enlace, atras y adelante, recargar, formulario,
//! pestanas, cerrar).
//!
//! No se salta: necesita que el sistema deje crear espacios de usuario al navegador (en Ubuntu, un
//! perfil de AppArmor que cubra el binario de la prueba, del que lo hereda); sin eso, falla.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar_compositor::Compositor;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(600);

/// PNG de 4x4 de color `10a060`.
const PNG: [u8; 73] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x08, 0x02,
    0x00, 0x00, 0x00, 0x26, 0x93, 0x09, 0x29, 0x00, 0x00, 0x00, 0x10, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0x10, 0x58, 0x90, 0x00, 0x47, 0x0c, 0xc4, 0x71,
    0x00, 0xb5, 0x43, 0x11, 0x01, 0x27, 0x51, 0x91, 0x60, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

const CSS: &str = "body{margin:0;font:20px sans-serif}
input,button,a,img,canvas,#caja{position:absolute;box-sizing:border-box;margin:0}
#campo{left:20px;top:20px;width:300px;height:60px;font:20px sans-serif}
#ir{left:20px;top:100px;width:200px;height:60px;display:block;background:#ddd}
#boton{left:20px;top:180px;width:200px;height:60px}
img{left:400px;top:20px;width:100px;height:100px}
#caja{left:400px;top:140px;width:100px;height:100px;background:#c01080}
canvas{left:400px;top:260px}";

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>cargando</title><link rel=stylesheet href=/e.css>
<form action=/dos><input id=campo name=q autocomplete=off></form>
<a id=ir href=/dos>enlace</a><button id=boton>contar</button>
<img src=/p.png alt=punto><div id=caja></div><canvas id=lienzo width=100 height=100></canvas>
<div style='height:3000px'></div>
<script>
const c = lienzo.getContext('2d'); c.fillStyle = '#e07010'; c.fillRect(0, 0, 100, 100);
let n = 0;
campo.oninput = () => document.title = 'escrito-' + campo.value;
boton.onclick = () => document.title = 'boton-' + ++n;
addEventListener('scroll', () => document.title = scrollY > 0 ? 'bajado' : 'arriba');
onpageshow = e => { if (e.persisted) document.title = 'vuelta-' + campo.value; };
// Sin proceso de GPU no hay contexto de WebGL que dibuje: se dice, no se entrega uno vacio.
const sin_gl = ['webgl', 'webgl2'].every(k => document.createElement('canvas').getContext(k) === null);
onload = () => fetch('/marca').then(() => document.title = sin_gl ? 'listo' : 'webgl sin GPU');
</script>";

const SECOND: &str = "<!doctype html><title>cargando</title><p>segunda<script>onload = () => document.title = 'dos-' + location.search;</script>";

const THIRD: &str = "<!doctype html><title>tres</title><p>tercera";

const LOCAL: &str = "<!doctype html><meta charset=utf-8><title>cargando</title><link rel=stylesheet href=local.css>
<div id=a></div><img src=punto.png width=100 height=100><p id=t>sin script</p><script src=local.js></script>";

/// Lo que ha de tener un renderer para estar aislado, visto desde fuera: filtro de llamadas, sin
/// privilegios nuevos y sus propios espacios de red, usuario, montajes y procesos.
fn isolation(browser: u32) -> Result<usize, String> {
    let mut renderers = 0;
    let entries = std::fs::read_dir("/proc").map_err(|e| e.to_string())?;
    for pid in entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()) {
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else { continue };
        let field = |key: &str| status.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
        let command = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        if field("PPid:") != Some(&browser.to_string()) || !command.split(|&b| b == 0).any(|a| a == b"--renderer") {
            continue;
        }
        renderers += 1;
        if field("Seccomp:") != Some("2") || field("NoNewPrivs:") != Some("1") {
            return Err(format!("renderer {pid} sin filtro:\n{status}"));
        }
        for space in ["net", "user", "mnt", "pid"] {
            let theirs = std::fs::read_link(format!("/proc/{pid}/ns/{space}")).map_err(|e| format!("{space}: {e}"))?;
            if theirs == std::fs::read_link(format!("/proc/self/ns/{space}")).map_err(|e| e.to_string())? {
                return Err(format!("renderer {pid} comparte el espacio {space}"));
            }
        }
    }
    Ok(renderers)
}

#[derive(Default)]
struct Served {
    browser: u32,
    requests: Vec<String>,
    /// Cuantos renderers aislados habia mientras la pagina pedia `/marca`.
    isolated: Option<Result<usize, String>>,
}

fn answer(mut s: TcpStream, served: &Mutex<Served>) {
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 && matches!(s.read(&mut byte), Ok(1)) {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let target = head.split(' ').nth(1).unwrap_or_default().to_string();
    let (status, kind, body): (&str, &str, &[u8]) = match target.split('?').next().unwrap_or_default() {
        "/" => ("200 OK", "text/html", PAGE.as_bytes()),
        "/e.css" => ("200 OK", "text/css", CSS.as_bytes()),
        "/p.png" => ("200 OK", "image/png", &PNG),
        "/dos" => ("200 OK", "text/html", SECOND.as_bytes()),
        "/tres" => ("200 OK", "text/html", THIRD.as_bytes()),
        "/marca" => ("200 OK", "text/plain", b"ok"),
        _ => ("404 Not Found", "text/plain", b""),
    };
    {
        let mut served = served.lock().unwrap();
        served.requests.push(target.clone());
        if target == "/marca" {
            served.isolated = Some(isolation(served.browser));
        }
    }
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(body));
}

fn serve(served: Arc<Mutex<Served>>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let served = Arc::clone(&served);
            std::thread::spawn(move || answer(s, &served));
        }
    });
    port
}

/// Coordenadas de la ventana: la pagina empieza 88 puntos por debajo (pestanas y barra).
fn script(port: u16, local: &str) -> String {
    format!(
        "esperar_titulo listo 300\n\
         esperar_color c01080 9000\nesperar_color 10a060 9000\nesperar_color e07010 9000\n\
         capturar uno.png\nmemoria memoria.txt\ninforme informe.txt\n\
         clic 170 138\nteclear hola\nesperar_titulo escrito-hola\n\
         clic 120 298\nesperar_titulo boton-1\n\
         rueda 700 400 -3\nesperar_titulo bajado\n\
         rueda 700 400 30\nesperar_titulo arriba\n\
         clic 120 218\nesperar_titulo dos-\n\
         tecla alt+left\nesperar_titulo vuelta-hola\n\
         tecla alt+right\nesperar_titulo dos-\n\
         tecla f5\nesperar_carga\nesperar_titulo dos-\n\
         tecla alt+left\nesperar_titulo vuelta-hola\n\
         clic 170 138\ntecla enter\nesperar_titulo dos-?q=hola\n\
         tecla ctrl+t\nnavegar http://127.0.0.1:{port}/tres?t=3\nesperar_titulo tres\n\
         pestanas pestanas.txt\n\
         tecla ctrl+w\nesperar_titulo dos-?q=hola\n\
         navegar {local}\nesperar_titulo local-ok\nesperar_color 2040e0 9000\nesperar_color 10a060 9000\n\
         capturar dos.png\n\
         tecla ctrl+p\nesperar_dialogo 120\nreloj 500\n\
         tecla enter\nesperar_dialogo 120\nreloj 500\n\
         tecla enter\ninforme cerrado.txt\nesperar_color 2040e0 9000\nesperar 300\ncerrar_ventana\n"
    )
}

#[test]
fn a_page_from_the_network_and_one_from_disk_are_drawn_isolated_and_used() {
    if let Some(refusal) = sillar_sys::sandbox::refusal() {
        panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
    }
    let dir = std::env::temp_dir().join(format!("sillar-linux-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["run", "casa", "salida", "sitio"] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
    }
    let site = dir.join("sitio");
    let write = |name: &str, data: &[u8]| std::fs::write(site.join(name), data).unwrap();
    write("local.html", LOCAL.as_bytes());
    write("local.css", b"#a{width:100px;height:100px;background:#2040e0}");
    write("local.js", b"t.textContent = 'con script'; onload = () => document.title = 'local-ok';");
    write("punto.png", &PNG);

    let served = Arc::new(Mutex::new(Served::default()));
    let port = serve(Arc::clone(&served));
    let out = dir.join("salida");
    std::fs::write(out.join("guion.txt"), script(port, &format!("file://{}/local.html", site.display()))).unwrap();
    let socket = dir.join("run/wayland-prueba");
    let compositor = Compositor::listen(&socket).unwrap();

    let errors = std::fs::File::create(out.join("errores.txt")).unwrap();
    let arg = |name: &str, path: &Path| format!("--{name}={}", path.display());
    let home = dir.join("casa");
    let mut browser = {
        // Con el cerrojo puesto, la primera peticion no se atiende antes de saber de quien es.
        let mut served = served.lock().unwrap();
        // Es el navegador entero, no un proceso suyo: `sandbox::launch` no sirve para arrancarlo.
        #[allow(clippy::disallowed_methods)]
        let child = Command::new(env!("CARGO_BIN_EXE_sillar"))
            .args([arg("perfil", &dir.join("perfil")), arg("prueba", &out.join("guion.txt"))])
            .args(["--tamano=1000x700", "--lang=es"])
            .arg(format!("http://127.0.0.1:{port}/"))
            .env_clear()
            .env("HOME", &home)
            .env("XDG_RUNTIME_DIR", dir.join("run"))
            .env("WAYLAND_DISPLAY", &socket)
            .stdin(Stdio::null())
            .stderr(errors)
            .spawn()
            .unwrap();
        served.browser = child.id();
        child
    };
    let end = Instant::now() + PATIENCE;
    let status = loop {
        if let Some(status) = browser.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > end {
            let _ = browser.kill();
            let _ = browser.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let seen = compositor.finish().unwrap();

    let text = |name: &str| std::fs::read_to_string(out.join(name)).unwrap_or_default();
    let why = || {
        let served = served.lock().unwrap();
        format!("{status:?}\n{}\n{}\n{}\n{:?}", text("errores.txt"), text("prueba.log"), text("informe.txt"), served.requests)
    };
    assert_eq!(status.and_then(|s| s.code()), Some(0), "{}", why());
    let served = served.lock().unwrap();
    assert!(matches!(served.isolated, Some(Ok(1..))), "{:?}", served.isolated);
    let asked = |target: &str| served.requests.iter().filter(|r| *r == target).count();
    for target in ["/", "/e.css", "/p.png", "/dos?q=hola", "/tres?t=3"] {
        assert!(asked(target) >= 1, "{target}: {:?}", served.requests);
    }
    // El enlace y la recarga.
    assert!(asked("/dos") >= 2, "{:?}", served.requests);
    // La del principio y la nueva, activa.
    assert_eq!(text("pestanas.txt").trim(), "q=hola t=3*", "{}", text("informe.txt"));
    for png in ["uno.png", "dos.png"] {
        assert!(std::fs::read(out.join(png)).unwrap().starts_with(b"\x89PNG"), "{png}");
    }
    // Sin selector de archivos, aceptar «Guardar como PDF» no puede quedarse en nada: sale un aviso
    // (sin el, la segunda `esperar_dialogo` se agota) y al aceptarlo no queda ninguno.
    assert!(text("cerrado.txt").contains("dialogo=false"), "{}", text("cerrado.txt"));

    // Lo que llego al compositor: sin errores de protocolo y con la ultima pagina pintada.
    assert_eq!(seen.violations, Vec::<String>::new());
    assert!(seen.presents > 0 && seen.windows_destroyed == 1, "{} {}", seen.presents, seen.windows_destroyed);
    let pixels = |color: u32| seen.screen.iter().filter(|&&p| p == color).count();
    assert_eq!(seen.size, (1000, 700));
    for color in [0x0020_40E0, 0x0010_A060] {
        assert!(pixels(color) >= 9000, "{color:06x}: {}", pixels(color));
    }
    println!("{}", text("memoria.txt"));
    let _ = std::fs::remove_dir_all(&dir);
}
