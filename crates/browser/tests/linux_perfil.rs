//! Linux, de extremo a extremo: el ejecutable del navegador, contra el compositor de mentira y con el mismo perfil,
//! se abre y se cierra varias veces. Lo guardado sigue al volver a abrir; incognito no escribe nada; sin poder usar la
//! clave no se guarda ni se toca nada; borrar datos borra.
//!
//! No se salta: como `linux_page`, necesita que el sistema deje crear espacios de usuario al navegador.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar::profile::Profile;
use sillar_sys::fake_compositor::Compositor;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Solo protege de una prueba colgada.
const PATIENCE: Duration = Duration::from_secs(600);

/// Deja de todo con el valor de la consulta (`7f` sin ella); el titulo dice lo que no se haya podido.
const PUT: &str = "<!doctype html><meta charset=utf-8><title>cargando</title><script>
const v = location.search.slice(1) || '7f';
const idb = () => new Promise((done, fail) => {
  const r = indexedDB.open('d');
  r.onupgradeneeded = () => r.result.createObjectStore('s');
  r.onerror = () => fail(r.error);
  r.onsuccess = () => {
    const db = r.result, t = db.transaction('s', 'readwrite');
    t.objectStore('s').put('idb-' + v, 'k');
    t.oncomplete = () => { db.close(); done(); };
  };
});
let failed = '';
const step = async (name, f) => { try { await f(); } catch (e) { failed += ':sin-' + name; } };
(async () => {
  await step('ls', () => localStorage.setItem('k', 'ls-' + v));
  document.cookie = 'c=galleta-' + v + '; max-age=3600';
  await step('idb', idb);
  await step('cache', async () => (await caches.open('c')).put('/guardado', new Response('cache-' + v)));
  await step('opfs', async () => {
    const file = await (await navigator.storage.getDirectory()).getFileHandle('a', {create: true});
    const out = await file.createWritable();
    await out.write('opfs-' + v);
    await out.close();
  });
  await step('sw', async () => { await navigator.serviceWorker.register('/sw.js'); await navigator.serviceWorker.ready; });
  document.title = 'puesto-' + v + failed;
})();
</script>";

/// Dice en el titulo lo que encuentra, sin crear nada: `e<consulta>:localStorage:cookie:IndexedDB:Cache:archivos:sw`.
const GET: &str = "<!doctype html><meta charset=utf-8><title>cargando</title><script>
const idb = async () => {
  if (!(await indexedDB.databases()).some(d => d.name === 'd')) return null;
  return new Promise((done, fail) => {
    const r = indexedDB.open('d');
    r.onerror = () => fail(r.error);
    r.onsuccess = () => {
      const g = r.result.transaction('s').objectStore('s').get('k');
      g.onsuccess = () => { r.result.close(); done(g.result); };
    };
  });
};
const cache = async () => (await caches.has('c')) ? (await (await caches.open('c')).match('/guardado'))?.text() : null;
const file = async () => {
  try { return await (await (await (await navigator.storage.getDirectory()).getFileHandle('a')).getFile()).text(); }
  catch (e) { if (e.name === 'NotFoundError') return null; throw e; }
};
const or = async f => { try { return (await f()) || 'no'; } catch (e) { return 'error'; } };
(async () => {
  const all = [await or(() => localStorage.getItem('k')), await or(() => document.cookie.match(/c=([^;]*)/)?.[1]),
    await or(idb), await or(cache), await or(file), await or(async () => (await fetch('/desde-sw')).text())];
  document.title = 'e' + location.search.slice(1) + ':' + all.join(':');
})();
</script>";

const WORKER: &str = "addEventListener('fetch', e => { if (e.request.url.endsWith('/desde-sw')) e.respondWith(new Response('sw-7f')); });";

const LOGIN: &str = "<!doctype html><meta charset=utf-8><title>entrar</title><style>body{margin:0}
input,button{position:absolute;left:20px;width:300px;height:60px;box-sizing:border-box;margin:0}
#u{top:20px}#p{top:100px}button{top:180px}</style>
<form action=/dentro method=post><input id=u name=u autocomplete=username>
<input id=p name=p type=password autocomplete=current-password><button>entrar</button></form>";

const INSIDE: &str = "<!doctype html><title>dentro</title><p>dentro";

const ALL_THERE: &str = "ls-7f:galleta-7f:idb-7f:cache-7f:opfs-7f:sw-7f";
const NOTHING: &str = "no:no:no:no:no:red";
/// Lo que no puede aparecer en claro en ningun archivo del perfil.
const SECRETS: [&str; 8] = ["ls-7f", "galleta-7f", "idb-7f", "cache-7f", "opfs-7f", "sw-7f", "secreto-7f", "/dentro"];

fn answer(mut s: TcpStream) {
    let (mut head, mut byte) = (Vec::new(), [0u8; 1]);
    while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 && matches!(s.read(&mut byte), Ok(1)) {
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let length = head.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or(0);
    let mut body = vec![0; length.min(4096)];
    let _ = s.read_exact(&mut body);
    let path = head.split(' ').nth(1).unwrap_or_default().split('?').next().unwrap_or_default();
    let (status, kind, body) = match path {
        "/pon" => ("200 OK", "text/html", PUT),
        "/estado" => ("200 OK", "text/html", GET),
        "/sw.js" => ("200 OK", "text/javascript", WORKER),
        "/desde-sw" => ("200 OK", "text/plain", "red"),
        "/entrar" => ("200 OK", "text/html", LOGIN),
        "/dentro" => ("200 OK", "text/html", INSIDE),
        _ => ("404 Not Found", "text/plain", ""),
    };
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    let _ = s.write_all(head.as_bytes()).and_then(|()| s.write_all(body.as_bytes()));
}

fn serve() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            std::thread::spawn(move || answer(s));
        }
    });
    port
}

struct Browser {
    dir: PathBuf,
    port: u16,
    runs: u32,
}

/// Lo que deja un arranque.
struct Run {
    out: PathBuf,
    said: String,
}

impl Run {
    fn text(&self, name: &str) -> String {
        std::fs::read_to_string(self.out.join(name)).unwrap_or_default()
    }

    /// Los titulos anotados, en orden.
    #[track_caller]
    fn titles(&self, want: &[String]) {
        assert_eq!(self.text("titulos.txt").lines().collect::<Vec<_>>(), want, "{}", self.said);
    }
}

impl Browser {
    fn new() -> Browser {
        let dir = std::env::temp_dir().join(format!("sillar-perfil-linux-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["run", "casa"] {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir.join(sub)).unwrap();
        }
        Browser { dir, port: serve(), runs: 0 }
    }

    fn profile(&self) -> PathBuf {
        self.dir.join("perfil")
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// Navega a `path`, espera a un titulo que empiece por `title` y lo anota.
    fn see(&self, path: &str, title: &str) -> String {
        format!("navegar {}\nesperar_titulo {title} 300\ntitulo titulos.txt\n", self.url(path))
    }

    /// Un arranque entero: el guion ha de acabar y el navegador salir bien.
    fn run(&mut self, args: &[&str], script: &str) -> Run {
        self.runs += 1;
        let out = self.dir.join(format!("salida-{}", self.runs));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("guion.txt"), script).unwrap();
        let socket = self.dir.join(format!("run/wayland-{}", self.runs));
        let compositor = Compositor::listen(&socket).unwrap();
        let errors = std::fs::File::create(out.join("errores.txt")).unwrap();
        let arg = |name: &str, path: &Path| format!("--{name}={}", path.display());
        // Es el navegador entero, no un proceso suyo: `sandbox::launch` no sirve para arrancarlo.
        #[allow(clippy::disallowed_methods)]
        let mut browser = Command::new(env!("CARGO_BIN_EXE_sillar"))
            .args([arg("perfil", &self.profile()), arg("prueba", &out.join("guion.txt"))])
            .args(["--tamano=1000x700", "--lang=es", "--con-service-workers"])
            .args(args)
            .env_clear()
            .env("HOME", self.dir.join("casa"))
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("WAYLAND_DISPLAY", &socket)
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
        compositor.finish().unwrap();
        let mut run = Run { out, said: String::new() };
        run.said = format!("arranque {}: {status:?}\n{}\n{}", self.runs, run.text("errores.txt"), run.text("prueba.log"));
        assert_eq!(status.and_then(|s| s.code()), Some(0), "{}", run.said);
        assert_eq!(run.text("prueba.log"), "", "{}", run.said);
        run
    }

    /// Todos los archivos del perfil, con sus permisos y su contenido.
    fn files(&self) -> BTreeMap<PathBuf, (u32, Vec<u8>)> {
        let mut out = BTreeMap::new();
        let mut todo = vec![self.profile()];
        while let Some(dir) = todo.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let meta = std::fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    todo.push(path);
                } else {
                    let data = std::fs::read(&path).unwrap_or_default();
                    out.insert(path.strip_prefix(self.profile()).unwrap().to_path_buf(), (meta.permissions().mode() & 0o7777, data));
                }
            }
        }
        out
    }

    fn mode(&self, name: &str) -> u32 {
        std::fs::metadata(self.profile().join(name)).unwrap().permissions().mode() & 0o7777
    }

    fn set_mode(&self, name: &str, mode: u32) {
        std::fs::set_permissions(self.profile().join(name), std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// Lo que dice el archivo de cookies `data`: firma `SILN`, version y lo sellado.
    fn cookies(&self, data: &[u8]) -> String {
        sillar_crypto::seal::open(&self.profile()).unwrap();
        String::from_utf8(sillar_crypto::seal::unprotect(&data[5..], b"sillar-net-cookies-v1").unwrap()).unwrap()
    }

    /// Direcciones del historial y de los marcadores, leidas con la clave del perfil.
    fn history_and_bookmarks(&self) -> (Vec<String>, Vec<String>) {
        let p = Profile::open(&self.profile());
        let history = p.history.entries().iter().map(|e| e.url.clone()).collect();
        (history, p.bookmarks.iter().map(|b| b.url.clone()).collect())
    }
}

/// Escribe usuario y clave en el formulario y lo envia.
fn sign_in(b: &Browser) -> String {
    format!(
        "navegar {}\nesperar_titulo entrar 300\nesperar_carga\nclic 170 138\nteclear ana\nclic 170 218\nteclear secreto-7f\n\
         tecla enter\nesperar_titulo dentro 300\nesperar_carga\n",
        b.url("/entrar")
    )
}

#[test]
fn the_profile_is_kept_between_runs_and_only_with_its_key() {
    if let Some(refusal) = sillar_sys::sandbox::refusal() {
        panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
    }
    let mut b = Browser::new();
    let saved = format!("credencial {} ana longitud=10", b.url(""));

    // Se deja de todo, con dos pestanas en la sesion.
    let script = [
        b.see("/pon", "puesto-7f"),
        sign_in(&b),
        "capturar burbuja.png\ncontrasenas burbuja guardar\n".into(),
        b.see("/estado?1", "e1:"),
        "orden marcador\norden inicio_continuar\ntecla ctrl+t\n".into(),
        b.see("/estado?2", "e2:"),
        "pestanas pestanas.txt\nnavegar sillar://ajustes/\nesperar_carga\nrueda 500 400 -15\nreloj 500\ncapturar ajustes.png\ntecla alt+left\nesperar_titulo e2:\ncerrar_ventana\n".into(),
    ]
    .concat();
    let first = b.run(&[], &script);
    first.titles(&["puesto-7f".into(), format!("e1:{ALL_THERE}"), format!("e2:{ALL_THERE}")]);
    let tabs = first.text("pestanas.txt");
    assert_eq!(tabs.trim(), "1 2*", "{}", first.said);

    assert_eq!((b.mode("llave"), b.mode("llave/clave"), b.mode("llave.marca")), (0o700, 0o600, 0o600));
    for (path, (_, data)) in b.files() {
        for secret in SECRETS {
            assert!(!data.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} en claro en {}", path.display());
        }
    }

    // Cerrado y vuelto a abrir: la sesion, y en cada pestana, todo.
    let script = [
        "pestanas pestanas.txt\ncontrasenas informe contrasenas.txt\ncontrasenas reautenticar si\ncontrasenas exportar claves.csv\n".into(),
        b.see("/estado?3", "e3:"),
        "cerrar_ventana\n".into(),
    ]
    .concat();
    let second = b.run(&[], &script);
    assert_eq!(second.text("pestanas.txt"), tabs, "{}", second.said);
    second.titles(&[format!("e3:{ALL_THERE}")]);
    assert!(second.text("contrasenas.txt").lines().any(|l| l == saved), "{}\n{}", second.text("contrasenas.txt"), second.said);
    assert!(second.text("claves.csv").contains(",ana,secreto-7f"), "{}", second.said);
    let (history, bookmarks) = b.history_and_bookmarks();
    assert!(history.contains(&b.url("/pon")) && history.contains(&b.url("/dentro")), "{history:?}");
    assert_eq!(bookmarks, [b.url("/estado?1")]);

    // Solo incognito: se escribe de todo y en disco no cambia nada.
    let before = b.files();
    let script = [b.see("/pon?inc", "puesto-inc"), sign_in(&b), "cerrar_ventana\n".into()].concat();
    b.run(&["--incognito"], &script).titles(&["puesto-inc".into()]);
    let after = b.files();
    assert_eq!(after.keys().collect::<Vec<_>>(), before.keys().collect::<Vec<_>>());
    for (path, was) in &before {
        let now = &after[path];
        // Las cookies del perfil normal se vuelven a sellar al salir, cada vez con otra sal: cuenta lo que dicen.
        if path == Path::new("red/cookies.bin") {
            assert_eq!(b.cookies(&now.1), b.cookies(&was.1), "incognito ha escrito cookies");
            assert!(!b.cookies(&now.1).contains("galleta-inc"));
        } else {
            assert_eq!(now, was, "incognito ha escrito: {}", path.display());
        }
    }

    // Incognito junto a una ventana normal: nada suyo queda.
    let script = [
        "tecla ctrl+shift+n\nventana 1\nesperar 300\n".into(),
        b.see("/pon?inc", "puesto-inc"),
        b.see("/estado?4", "e4:"),
        "cerrar_ventana\nventana 0\ncerrar_ventana\n".into(),
    ]
    .concat();
    let mixed = b.run(&[], &script);
    assert!(mixed.text("titulos.txt").contains("e4:ls-inc:galleta-inc:idb-inc:"), "{}", mixed.said);
    let (history, _) = b.history_and_bookmarks();
    assert!(!history.iter().any(|u| u.contains("?inc") || u.contains("?4")), "{history:?}");
    let script = [b.see("/estado?5", "e5:"), "cerrar_ventana\n".into()].concat();
    b.run(&[], &script).titles(&[format!("e5:{ALL_THERE}")]);

    // Sin poder usar la clave (permisos de mas, no esta, o faltan ella y su marca): se dice, se sigue sin guardar y no
    // se toca nada.
    let good = b.files();
    let gone: [&[&str]; 3] = [&[], &["llave/clave"], &["llave/clave", "llave.marca"]];
    let aside = |name: &str| b.dir.join(name.replace('/', "-"));
    let (profile, aside) = (b.profile(), [aside("llave/clave"), aside("llave.marca")]);
    for gone in gone {
        for (name, to) in gone.iter().zip(&aside) {
            std::fs::rename(profile.join(name), to).unwrap();
        }
        if gone.is_empty() {
            b.set_mode("llave/clave", 0o640);
        }
        let before = b.files();
        let script = [
            "contrasenas informe contrasenas.txt\n".into(),
            b.see("/estado?6", "e6:"),
            // Lo de ahora vive mientras dure el proceso.
            b.see("/pon?mem", "puesto-mem"),
            b.see("/estado?7", "e7:"),
            sign_in(&b),
            "capturar burbuja.png\ncontrasenas burbuja guardar\norden marcador\ntecla escape\nnavegar sillar://ajustes/\nesperar_carga\nrueda 500 400 -15\nreloj 500\ncapturar ajustes.png\ncerrar_ventana\n".into(),
        ]
        .concat();
        let broken = b.run(&[], &script);
        let titles = broken.text("titulos.txt");
        assert!(titles.starts_with(&format!("e6:{NOTHING}\n")), "{titles}\n{}", broken.said);
        assert!(titles.contains("e7:ls-mem:galleta-mem:idb-mem:"), "{titles}\n{}", broken.said);
        assert!(!broken.text("contrasenas.txt").contains("credencial"), "{}", broken.said);
        assert!(broken.text("errores.txt").contains("no se puede usar la clave del perfil"), "{}", broken.said);
        let after = b.files();
        for (path, was) in &before {
            // Los ajustes no van sellados y se siguen guardando.
            if !path.to_string_lossy().starts_with("ajustes") {
                assert_eq!(after.get(path), Some(was), "tocado sin la clave: {}", path.display());
            }
        }
        let new: Vec<&PathBuf> = after.keys().filter(|k| !before.contains_key(*k) && !k.to_string_lossy().starts_with("ajustes")).collect();
        assert!(new.is_empty(), "creado sin la clave: {new:?}");
        for (name, from) in gone.iter().zip(&aside) {
            std::fs::rename(from, profile.join(name)).unwrap();
        }
        if gone.is_empty() {
            assert_eq!(b.mode("llave/clave"), 0o640);
            b.set_mode("llave/clave", 0o600);
        }
    }
    assert_eq!(b.files().get(Path::new("llave/clave")), good.get(Path::new("llave/clave")));

    // Con la clave otra vez, lo de antes.
    let script = ["contrasenas informe contrasenas.txt\n".into(), b.see("/estado?8", "e8:"), "cerrar_ventana\n".into()].concat();
    let back = b.run(&[], &script);
    back.titles(&[format!("e8:{ALL_THERE}")]);
    assert!(back.text("contrasenas.txt").lines().any(|l| l == saved), "{}", back.said);

    // Borrar: los datos de navegacion, la contrasena y el marcador.
    let script = [
        b.see("/estado?9", "e9:"),
        "orden borrar_datos\nesperar 1000\ncontrasenas abrir\ncontrasenas accion borrar 0\n".into(),
        b.see("/estado?1", "e1:"),
        "orden marcador\ncerrar_ventana\n".into(),
    ]
    .concat();
    b.run(&[], &script).titles(&[format!("e9:{ALL_THERE}"), format!("e1:{NOTHING}")]);
    let script = ["contrasenas informe contrasenas.txt\n".into(), b.see("/estado?10", "e10:"), "cerrar_ventana\n".into()].concat();
    let last = b.run(&[], &script);
    last.titles(&[format!("e10:{NOTHING}")]);
    assert!(!last.text("contrasenas.txt").contains("credencial"), "{}", last.text("contrasenas.txt"));
    let (history, bookmarks) = b.history_and_bookmarks();
    assert!(!history.iter().any(|u| u.contains("/pon") || u.contains("/dentro") || u.contains("?9")), "{history:?}");
    assert_eq!(bookmarks, Vec::<String>::new());

    // Las capturas del aviso, para mirarlas.
    if let Some(keep) = std::env::var_os("SILLAR_CAPTURAS") {
        for run in 1..=b.runs {
            for png in ["burbuja.png", "ajustes.png"] {
                let _ = std::fs::copy(b.dir.join(format!("salida-{run}/{png}")), Path::new(&keep).join(format!("{run}-{png}")));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&b.dir);
}
