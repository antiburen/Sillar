//! Lo comun de las pruebas de extremo a extremo en Linux: un servidor de `127.0.0.1` y el navegador
//! en modo de prueba contra el compositor de mentira.
//!
//! No se saltan: necesitan que el sistema deje crear espacios de usuario al navegador (ver
//! `linux_page`).
// Cada prueba usa una parte.
#![allow(dead_code)]

use sillar_compositor::{Compositor, Fake, Memory, Request, Script, Seen};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(600);

/// Lo que contesta el servidor a una peticion (su linea y sus cabeceras): estado, cabeceras de mas
/// (cada una con su fin de linea) y cuerpo.
pub type Site = Arc<dyn Fn(&str, &str) -> (&'static str, String, Vec<u8>) + Send + Sync>;

pub fn page(body: impl Into<String>) -> (&'static str, String, Vec<u8>) {
    ("200 OK", "Content-Type: text/html\r\n".into(), body.into().into_bytes())
}

pub fn not_found() -> (&'static str, String, Vec<u8>) {
    ("404 Not Found", String::new(), Vec::new())
}

fn answer(mut s: TcpStream, site: &Site) {
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 && matches!(s.read(&mut byte), Ok(1)) {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head);
    let target = head.split(' ').nth(1).unwrap_or_default();
    let (status, headers, body) = site(target, &head);
    let head = format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nCache-Control: max-age=60\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(&body));
}

pub fn serve(site: Site) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let site = Arc::clone(&site);
            std::thread::spawn(move || answer(s, &site));
        }
    });
    port
}

/// Las carpetas de una prueba: `run` (los sockets), `casa` y `salida`.
pub struct Sandbox(pub PathBuf);

impl Sandbox {
    pub fn new(name: &str) -> Sandbox {
        if let Some(refusal) = sillar_sys::sandbox::refusal() {
            panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
        }
        let dir = std::env::temp_dir().join(format!("sillar-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["run", "casa", "salida"] {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
        }
        Sandbox(dir)
    }

    pub fn out(&self, name: &str) -> PathBuf {
        self.0.join("salida").join(name)
    }

    pub fn text(&self, name: &str) -> String {
        std::fs::read_to_string(self.out(name)).unwrap_or_default()
    }

    /// Corre el navegador con `guion` sobre un compositor que ofrece `globals` y hace `script`, con
    /// `env` de mas en su entorno. Falla si no acaba bien; lo visto, sin errores de protocolo.
    pub fn browse(&self, url: &str, guion: &str, globals: &'static [&'static str], script: Script, env: &[(&str, String)]) -> Seen {
        std::fs::write(self.out("guion.txt"), guion).unwrap();
        let socket = self.0.join("run/wayland-prueba");
        let compositor = Compositor::scripted(&socket, globals, script).unwrap();
        let errors = std::fs::File::create(self.out("errores.txt")).unwrap();
        let arg = |name: &str, path: &Path| format!("--{name}={}", path.display());
        // Es el navegador entero, no un proceso suyo: `sandbox::launch` no sirve para arrancarlo.
        #[allow(clippy::disallowed_methods)]
        let mut browser = Command::new(env!("CARGO_BIN_EXE_sillar"))
            .args([arg("perfil", &self.0.join("perfil")), arg("prueba", &self.out("guion.txt"))])
            .args(["--tamano=1000x700", "--lang=es"])
            .arg(url)
            .env_clear()
            .env("HOME", self.0.join("casa"))
            .env("XDG_RUNTIME_DIR", self.0.join("run"))
            .env("WAYLAND_DISPLAY", &socket)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stderr(errors)
            .spawn()
            .unwrap();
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
        let why = format!("{status:?}\n{}\n{}", self.text("errores.txt"), self.text("prueba.log"));
        assert_eq!(status.and_then(|s| s.code()), Some(0), "{why}");
        assert_eq!(seen.violations, Vec::<String>::new());
        seen
    }
}

/// Teclas de evdev: las letras desde `LETTERS`.
const ESCAPE: u32 = 1;
const TAB: u32 = 15;
const ENTER: u32 = 28;
const LETTERS: u32 = 40;
/// F9, la tecla del sondeo de `receives()`.
const PROBE: u32 = 67;

fn keymap() -> Vec<u8> {
    let named = [(ESCAPE, "Escape".to_string()), (TAB, "Tab".to_string()), (ENTER, "Return".to_string()), (PROBE, "F9".to_string())];
    let keys: Vec<(u32, String)> = named.into_iter().chain((0..26).map(|i| (LETTERS + i, char::from(b'a' + i as u8).to_string()))).collect();
    let codes: String = keys.iter().map(|(c, _)| format!("<K{c}> = {};", c + 8)).collect();
    let symbols: String = keys.iter().map(|(c, s)| format!("key <K{c}> {{ [ {s} ] }};")).collect();
    format!(
        "xkb_keymap {{ xkb_keycodes \"k\" {{ minimum = 8; maximum = 255; {codes} }}; \
         xkb_types \"t\" {{ type \"ONE_LEVEL\" {{ modifiers = none; level_name[Level1] = \"Any\"; }}; }}; \
         xkb_compatibility \"c\" {{ }}; xkb_symbols \"s\" {{ {symbols} }}; }};\0"
    )
    .into_bytes()
}

/// Da al programa el mapa de teclado de mentira.
pub fn give_keymap(fake: &mut Fake<Memory>) {
    let map = keymap();
    fake.keymap(1, &map, map.len() as u32);
}

/// `receives()`, para las paginas: hasta el primer fotograma de un documento, lo que se teclea va al
/// que aun se ve. Titula `sonda:<n>` hasta que le llega la tecla que se contesta con [`probe`].
const RECEIVES: &str = "let probes = 0;
const receives = () => new Promise(done => {
  const ask = () => document.title = 'sonda:' + probes++;
  const again = setInterval(ask, 50);
  const on = x => { if (x.key === 'F9') { clearInterval(again); removeEventListener('keydown', on); done(); } };
  addEventListener('keydown', on);
  ask();
});
";

/// [`page`] con `receives()` al principio de su primer script.
pub fn probing(html: &str) -> (&'static str, String, Vec<u8>) {
    page(html.replacen("<script>", &format!("<script>\n{RECEIVES}"), 1))
}

/// Contesta al titulo `sonda:<n>` de `receives()`.
pub fn probe(fake: &mut Fake<Memory>, title: &str) {
    if title.starts_with("sonda:") {
        fake.key(PROBE, true);
        fake.key(PROBE, false);
    }
}

/// Lo que el metodo de entrada de mentira recibio y lo que se le dijo.
#[derive(Default, Debug)]
pub struct Heard {
    /// Lo que se llevo por tenerlo activado.
    pub taken: String,
    /// Los pasos tecleados, por su numero.
    pub steps: Vec<u32>,
    /// El texto de alrededor que se le dio.
    pub surrounding: Vec<String>,
    /// El que habia puesto al llevarse cada letra.
    pub around_taken: Vec<Option<String>>,
}

/// Un compositor con metodo de entrada que teclea cuando el titulo de la ventana lo pide:
/// `teclea:<paso>:<texto>`, donde `^` es Escape, `>` Tab, `!` Intro y `<` el metodo pidiendo borrar
/// el byte de delante. Mientras esta activado, las letras se las queda el metodo (las escribe como
/// texto confirmado) y las anota.
pub fn input_method(heard: Arc<Mutex<Heard>>) -> Script {
    let (mut mapped, mut enable, mut enabled) = (false, false, false);
    // `again`: falta otra vuelta de `ping` antes de teclear.
    let (mut queue, mut ping, mut again) = (VecDeque::new(), None, true);
    // El texto de alrededor pedido y el que ya vale.
    let (mut pending, mut around) = (None, None);
    Box::new(move |fake| {
        if !mapped && fake.requests.iter().any(|r| matches!(r, Request::Present { .. })) {
            mapped = true;
            give_keymap(fake);
            fake.text_focus(0, true);
        }
        for request in fake.requests.clone() {
            match request {
                Request::ImeEnable => (enable, pending) = (true, None),
                Request::ImeDisable => (enable, pending) = (false, None),
                Request::ImeCommit => (enabled, around) = (enable, pending.clone()),
                Request::ImeSurrounding(text, ..) => {
                    pending = Some(text.clone());
                    heard.lock().unwrap().surrounding.push(text);
                }
                Request::Title(title) => {
                    probe(fake, &title);
                    let Some((step, text)) = title.strip_prefix("teclea:").and_then(|t| t.split_once(':')) else { continue };
                    let step: u32 = step.parse().unwrap();
                    let mut heard = heard.lock().unwrap();
                    if !heard.steps.contains(&step) {
                        heard.steps.push(step);
                        queue.extend(text.split(' ').next().unwrap_or_default().chars());
                    }
                }
                // Todo lo que el navegador pidio antes de contestar ya ha llegado: se puede teclear.
                // El `pong` sale al leer el lote, antes de atender lo que venia en el: con el segundo,
                // ya se ha atendido la tecla anterior.
                Request::Pong(serial) if ping == Some(serial) && again => (ping, again) = (Some(fake.ping()), false),
                Request::Pong(serial) if ping == Some(serial) => {
                    (ping, again) = (None, true);
                    let Some(c) = queue.pop_front() else { continue };
                    if c == '<' {
                        // Aunque no este activado: entonces el navegador no debe hacer caso.
                        fake.compose((1, 0), None, None);
                    } else if c.is_ascii_lowercase() && enabled {
                        let mut heard = heard.lock().unwrap();
                        heard.taken.push(c);
                        heard.around_taken.push(around.clone());
                        drop(heard);
                        fake.compose((0, 0), Some(&c.to_string()), None);
                    } else {
                        let code = match c {
                            '^' => ESCAPE,
                            '>' => TAB,
                            '!' => ENTER,
                            _ => LETTERS + u32::from(c) - u32::from(b'a'),
                        };
                        fake.key(code, true);
                        fake.key(code, false);
                    }
                }
                _ => {}
            }
        }
        if ping.is_none() && !queue.is_empty() {
            ping = Some(fake.ping());
        }
    })
}
