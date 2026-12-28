//! La linea de ordenes cuando pide algo de pruebas, de medida o de diagnostico: hace falta decir el
//! perfil y que se entienda todo lo pedido. Un argumento mal escrito no puede acabar escribiendo en
//! el perfil de quien usa el equipo.

use std::path::PathBuf;
use std::time::Duration;

/// Opciones de linea de ordenes.
#[derive(Default, Clone, Debug)]
pub struct Options {
    pub profile_dir: Option<PathBuf>,
    pub custom_profile: bool,
    pub test_script: Option<PathBuf>,
    pub scale: Option<f32>,
    pub incognito: bool,
    pub urls: Vec<String>,
    pub log_console: bool,
    /// `--lang=en|es`: idioma de la interfaz en esta sesion, por encima del ajuste y de Windows.
    pub lang: Option<sillar_strings::Lang>,
    pub window_size: Option<(u32, u32)>,
    /// Sin proceso de GPU en esta sesion, se diga lo que se diga en la configuracion.
    pub no_gpu: bool,
    /// Pruebas que ejecutan la aplicacion dentro de su propio binario: como relanzarlo para
    /// cada clase de proceso aislado.
    pub child_launch: Option<ChildLaunch>,
    /// Pruebas: comportamiento del proceso de GPU (ver [`crate::gpu::ENV_TEST`]) y fabricante
    /// que se anade a la lista de bloqueo.
    pub gpu_test: Option<String>,
    pub gpu_block_vendor: Option<u32>,
    /// Pruebas: CPU que puede gastar el arranque del proceso de GPU (por omision, la de siempre).
    pub gpu_start_cpu: Option<Duration>,
    /// Pruebas: cuanto cuentan las caidas de la GPU para desactivarla (por omision, lo de siempre).
    pub gpu_crash_window: Option<Duration>,
    /// Pruebas: cuanto se espera a que la pagina confirme la entrada antes de comprobar si
    /// responde (por omision, lo de siempre).
    pub input_hang_timeout: Option<Duration>,
    /// `--sin-webgl2`: desactiva WebGL 2 (`getContext('webgl2')` da null).
    pub no_webgl2: bool,
    /// Pruebas: variables de entorno de mas para los renderers.
    pub renderer_env: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    /// Pruebas (con la caracteristica `pruebas`): los primeros lanzamientos de renderers que
    /// fallan con un error que el aislamiento no reconoce como pasajero.
    pub renderer_launch_failures: u32,
    /// Pruebas: este arranque, aun con guion, le pasa lo pedido al navegador que ya tenga el
    /// perfil.
    pub handoff_in_test: bool,
    /// Pruebas: lo que responde el usuario si el perfil esta ocupado (cerrar el navegador colgado,
    /// reintentar). Con guion nunca se ensena el aviso: sin esto, no.
    pub profile_answer: Option<bool>,
    /// `--ua=chrome|propio|minimo` (oculta, para medir): agente de usuario de la red y de las
    /// paginas. Sin ella, el de siempre.
    pub user_agent: Option<crate::identity::UaVariant>,
    /// `--window-chrome=si|no` (oculta, para medir): `window.chrome` vacio o ausente.
    pub window_chrome: Option<bool>,
    /// `--client-hints=sillar|sillar-chromium` (oculta, para medir): `Sec-CH-UA*` y
    /// `navigator.userAgentData` con esas marcas. Sin ella, las que van con el agente de usuario
    /// ([`crate::identity::default_client_hints`]).
    pub client_hints: Option<crate::identity::ClientHints>,
    /// `--registro-red=<archivo>`: registro de red de diagnostico, solo con `--prueba=`
    /// (ver [`crate::testmode::net_log`]).
    pub net_log: Option<PathBuf>,
    /// `--client-hints=no` (oculta, para medir): sin Client Hints.
    pub no_client_hints: bool,
    /// `--con-service-workers` (oculta, solo con `--prueba=`): los service workers, que para las
    /// webs siguen apagados, para probarlos y medir lo que cuestan.
    pub service_workers: bool,
    /// `--con-documento-flotante` (oculta, solo con `--prueba=`): `documentPictureInPicture`, que
    /// para las webs sigue apagado mientras no se pueda mover a su ventana un video ya cargado.
    pub document_pip: bool,
}

impl Options {
    /// Client Hints que se anuncian: las pedidas, ninguna con `--client-hints=no` o las del agente.
    pub fn effective_client_hints(&self) -> Option<crate::identity::ClientHints> {
        if self.no_client_hints { None } else { self.client_hints.or_else(|| crate::identity::default_client_hints(self.user_agent)) }
    }
}

/// Argumentos con los que se relanza el binario para cada clase de proceso aislado.
#[derive(Clone, Debug, Default)]
pub struct ChildLaunch {
    pub renderer: Vec<std::ffi::OsString>,
    pub media: Vec<std::ffi::OsString>,
    pub gpu: Vec<std::ffi::OsString>,
}

pub fn parse_args(args: &[String]) -> Options {
    let mut o = Options::default();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if a == SINGLE_ARGUMENT {
            // Asi abre Windows con el navegador una direccion o un archivo. Lo que venga detras no son
            // opciones y en Windows, donde la orden es un texto, solo cuenta lo primero: una direccion
            // con comillas dentro no puede colar ni una opcion ni otra direccion.
            let count = if cfg!(windows) { 1 } else { usize::MAX };
            o.urls.extend(args.take(count).map(|u| address(u)));
            break;
        } else if let Some(v) = a.strip_prefix("--perfil=") {
            o.profile_dir = Some(PathBuf::from(v));
            o.custom_profile = true;
        } else if let Some(v) = a.strip_prefix("--prueba=") {
            o.test_script = Some(PathBuf::from(v));
        } else if let Some(v) = a.strip_prefix("--escala=") {
            o.scale = v.parse::<f32>().ok().filter(|s| (0.5..=4.0).contains(s));
        } else if let Some(v) = a.strip_prefix("--tamano=") {
            o.window_size = v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        } else if let Some(v) = a.strip_prefix("--lang=") {
            o.lang = sillar_strings::Lang::parse(v);
        } else if a == "--incognito" {
            o.incognito = true;
        } else if a == "--sin-gpu" {
            o.no_gpu = true;
        } else if a == "--sin-webgl2" {
            o.no_webgl2 = true;
        } else if a == "--con-service-workers" {
            o.service_workers = true;
        } else if a == "--con-documento-flotante" {
            o.document_pip = true;
        } else if let Some(v) = a.strip_prefix("--ua=") {
            o.user_agent = crate::identity::UaVariant::parse(v);
        } else if let Some(v) = a.strip_prefix("--client-hints=") {
            o.client_hints = crate::identity::ClientHints::parse(v);
            o.no_client_hints = v == "no";
        } else if let Some(v) = a.strip_prefix("--window-chrome=") {
            o.window_chrome = match v {
                "si" => Some(true),
                "no" => Some(false),
                _ => None,
            };
        } else if let Some(v) = a.strip_prefix("--registro-red=") {
            o.net_log = Some(PathBuf::from(v));
        } else if a == "--consola" {
            o.log_console = true;
        } else if a == "--perfil-js" {
            // Diagnostico: perfil por funcion de JS en los renderers (`__sillarPerfilJs()`).
            o.renderer_env.push(("SILLAR_JS_PERFIL".into(), "1".into()));
        } else if !a.starts_with("--") {
            o.urls.push(address(a));
        }
    }
    o
}

/// Lo que sigue a esta opcion son direcciones (la orden que se registra en Windows la lleva).
const SINGLE_ARGUMENT: &str = "--single-argument";

/// La direccion de un argumento: la de una ruta de Windows es la de ese archivo.
fn address(arg: &str) -> String {
    path_url(arg).unwrap_or_else(|| arg.to_string())
}

/// La URL `file:` de una ruta de Windows: con letra de unidad (`C:\x`) o de red (`\\servidor\x`,
/// tambien con `/`, `\\?\` y `\\?\UNC\`), con o sin las comillas de «Copiar como ruta de acceso».
/// Una ruta nunca queda como estaba: iria al buscador o se pediria por HTTP a un servidor con ese
/// nombre. La de otro equipo la rechaza la red sin salir de este. `None`: no es una ruta.
pub(crate) fn path_url(text: &str) -> Option<String> {
    let path = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text);
    let slash = |b: &u8| matches!(b, b'\\' | b'/');
    let drive = |p: &str| matches!(p.as_bytes(), [letter, b':', s, ..] if letter.is_ascii_alphabetic() && slash(s));
    let network = matches!(path.as_bytes(), [a, b, c, ..] if slash(a) && slash(b) && !c.is_ascii_whitespace());
    #[cfg(unix)]
    if let Some(url) = whole_path_url(path) {
        return Some(url);
    }
    if !network && !drive(path) {
        return None;
    }
    let backslashes = path.starts_with('\\');
    let mut path = path.replace('\\', "/");
    // `//?/C:/x` y `//?/UNC/servidor/x` son las mismas rutas escritas largas.
    if let Some(long) = path.strip_prefix("//?/").or_else(|| path.strip_prefix("//./")) {
        if drive(long) {
            path = long.to_string();
        } else if long.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("UNC/")) {
            path = format!("//{}", &long[4..]);
        }
    }
    let path = path.replace('%', "%25").replace('#', "%23").replace('?', "%3F");
    let url = if path.starts_with("//") { format!("file:{path}") } else { format!("file:///{path}") };
    // Lo que no es un servidor (un volumen, un dispositivo, un puerto) va entero en un solo tramo de
    // una ruta sin equipo, que no es de ningun disco: sus `..` no cuentan.
    // Fuera de Windows `//localhost/x` y `\\\x` se leerian como rutas de este disco que nadie ha escrito.
    let here = cfg!(unix) && (path.get(..12).is_some_and(|p| p.eq_ignore_ascii_case("//localhost/")) || backslashes && path.starts_with("///"));
    let url = sillar_url::Url::parse(&url).ok().filter(|_| !here).map_or_else(|| sillar_url::Url::parse(&format!("file:////{}", path.replace('/', "%2F"))), Ok);
    Some(url.map_or_else(|_| "file:////".to_string(), |u| u.as_str().to_string()))
}

/// La URL de una ruta entera de Unix (`/x`) o de la carpeta del usuario (`~/x`), exista o no: mal
/// escrita tampoco va al buscador.
#[cfg(unix)]
fn whole_path_url(path: &str) -> Option<String> {
    let full = match path.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", std::env::var("HOME").ok().filter(|h| h.starts_with('/'))?),
        None => path.to_string(),
    };
    if !full.starts_with('/') || full.starts_with("//") {
        return None;
    }
    let full = full.replace('%', "%25").replace('#', "%23").replace('?', "%3F").replace('\\', "%5C").replace('|', "%7C");
    Some(sillar_url::Url::parse(&format!("file://{full}")).ok()?.as_str().to_string())
}

/// Donde una ruta no se distingue por como se escribe: el argumento que nombra un archivo que existe
/// (desde `cwd`) se cambia por su URL `file:`. Lo que lleva su esquema (`https://`, `file:`) es esa
/// direccion aunque haya un archivo que se llame asi. `Err`: algo que no es texto ni un archivo.
#[cfg(unix)]
pub(crate) fn file_args(args: &[std::ffi::OsString], cwd: Option<&std::path::Path>) -> Result<Vec<String>, String> {
    let mut only_addresses = false;
    args.iter()
        .map(|arg| {
            let text = arg.to_str();
            let option = !only_addresses && arg.as_encoded_bytes().starts_with(b"--");
            only_addresses |= text == Some(SINGLE_ARGUMENT);
            let address = !option && text.is_none_or(|t| crate::app::nav::explicit_url(t.trim()).is_none());
            if let Some(url) = address.then(|| existing_file_url(std::path::Path::new(arg), cwd)).flatten() {
                return Ok(url);
            }
            text.map(str::to_string).ok_or_else(|| format!("sillar: argumento que no es texto UTF-8 ni un archivo: {}", arg.to_string_lossy()))
        })
        .collect()
}

/// La URL del archivo `path`, si existe. Sin resolver sus enlaces: abrir uno tiene sus reglas.
#[cfg(unix)]
fn existing_file_url(path: &std::path::Path, cwd: Option<&std::path::Path>) -> Option<String> {
    let mut full = if path.is_absolute() { path.to_path_buf() } else { cwd?.join(path) };
    if !std::fs::metadata(&full).is_ok_and(|m| m.is_file()) {
        return None;
    }
    // En una URL `..` borra el nombre anterior; en el disco, detras de un enlace, sube desde el
    // destino. Con `..`, la carpeta se resuelve antes.
    if full.components().any(|c| c == std::path::Component::ParentDir) {
        full = std::fs::canonicalize(full.parent()?).ok()?.join(full.file_name()?);
    }
    Some(sillar_net::file_url(&full))
}

/// Codigo de salida del arranque que se rechaza.
pub(crate) const REFUSED: i32 = 2;

pub(crate) const NO_PROFILE: &str = "sillar: en modo de prueba hace falta --perfil=<carpeta>; el perfil por defecto no se usa";

/// Opciones solo de pruebas, de medida o de diagnostico.
const FOR_TESTS: [&str; 8] =
    ["--prueba", "--registro-red", "--ua", "--client-hints", "--window-chrome", "--perfil-js", "--con-service-workers", "--con-documento-flotante"];
/// Las que se entienden (ver [`crate::app::parse_args`]): con `=valor` y sin el. Una que falte aqui
/// se rechaza en modo de prueba.
const WITH_VALUE: [&str; 9] = ["--perfil", "--prueba", "--escala", "--tamano", "--lang", "--ua", "--client-hints", "--window-chrome", "--registro-red"];
const ALONE: [&str; 7] = ["--incognito", "--sin-gpu", "--sin-webgl2", "--consola", "--perfil-js", "--con-service-workers", "--con-documento-flotante"];

/// Por que no se arranca con estos argumentos; `None` si se puede. Sin ninguna opcion de pruebas
/// no se rechaza nada: Windows y otros programas pasan argumentos que no se conocen.
pub(crate) fn refusal(args: &[String]) -> Option<String> {
    let args = &args[..args.iter().position(|a| a == SINGLE_ARGUMENT).unwrap_or(args.len())];
    let name = |a: &str| a.split_once('=').map_or(a.len(), |(n, _)| n.len());
    if !args.iter().any(|a| FOR_TESTS.contains(&&a[..name(a)])) {
        return None;
    }
    let known = |a: &String| match a.split_once('=') {
        Some((n, _)) => WITH_VALUE.contains(&n),
        None => ALONE.contains(&a.as_str()),
    };
    if let Some(a) = args.iter().find(|a| a.starts_with('-') && !known(a)) {
        return Some(format!("sillar: argumento desconocido en modo de prueba: {a}"));
    }
    let profile = args.iter().any(|a| a.strip_prefix("--perfil=").is_some_and(|v| !v.is_empty()));
    (!profile).then(|| NO_PROFILE.into())
}

/// Lo mismo para quien arranca dentro del proceso: con guion y sin decir el perfil, no.
pub(crate) fn without_profile(opts: &Options) -> Option<i32> {
    (opts.test_script.is_some() && opts.profile_dir.is_none()).then(|| {
        eprintln!("{NO_PROFILE}");
        REFUSED
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(args: &[&str]) -> Option<String> {
        refusal(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn nothing_after_single_argument_is_an_option() {
        let args: Vec<String> =
            ["--incognito", "--single-argument", "http://a.example/x\"y", "--prueba=g", "--perfil=p", "--sin-gpu", "C:\\x.html"].map(String::from).to_vec();
        let o = parse_args(&args);
        assert!(o.incognito && !o.no_gpu && o.test_script.is_none() && o.profile_dir.is_none());
        if cfg!(windows) {
            assert_eq!(o.urls, args[2..3]);
        } else {
            assert_eq!(o.urls[..4], args[2..6]);
        }
        assert_eq!(refusal(&args), None);
    }

    #[test]
    fn a_path_with_a_drive_letter_is_the_address_of_the_file() {
        assert_eq!(path_url("C:\\a#1?100%.html").as_deref(), Some("file:///C:/a%231%3F100%25.html"));
        assert_eq!(address("C:\\Mis cosas\\a #1 ñ?.html"), "file:///C:/Mis%20cosas/a%20%231%20%C3%B1%3F.html");
        assert_eq!(address("d:/100%.pdf"), "file:///d:/100%25.pdf");
        for other in ["http://a.example/", "a.example", "C:", "c:relativa", "file:///C:/x", "?q"] {
            assert_eq!(address(other), other);
        }
    }

    /// Lo que hace el navegador con lo escrito, pegado o pedido por Windows.
    fn asked(text: &str) -> (&'static str, String) {
        use crate::app::nav::{Input, classify};
        match classify(text) {
            Some(Input::Url(u)) => ("url", u.as_str().to_string()),
            Some(Input::Search(q)) => ("busqueda", q),
            None => ("nada", String::new()),
        }
    }

    #[test]
    fn a_network_or_disk_path_is_never_searched_nor_asked_over_http() {
        let cases = [
            (r"\\srv\rrhh\informe salarios.pdf", "file://srv/rrhh/informe%20salarios.pdf"),
            (r"\\srv\docs\a.html", "file://srv/docs/a.html"),
            (r"\\servidor\x", "file://servidor/x"),
            ("//srv/docs/a #1?.html", "file://srv/docs/a%20%231%3F.html"),
            (r"\\?\C:\Mis cosas\a.html", "file:///C:/Mis%20cosas/a.html"),
            (r"\\?\UNC\srv\docs\a.html", "file://srv/docs/a.html"),
            (r"\\.\UNC\srv\docs\a.html", "file://srv/docs/a.html"),
            (r"C:\Mis cosas\a.html", "file:///C:/Mis%20cosas/a.html"),
            // Como lo copia «Copiar como ruta de acceso».
            (r#""\\srv\docs\a b.html""#, "file://srv/docs/a%20b.html"),
            (r#""d:\a.html""#, "file:///d:/a.html"),
        ];
        for (path, url) in cases {
            assert_eq!(asked(path), ("url", url.to_string()), "escrito: {path}");
            assert_eq!(asked(&address(path)), ("url", url.to_string()), "pedido por Windows: {path}");
        }
    }

    /// Lo que no es un archivo de un disco no llega a abrirse: la red rechaza la URL sin tocar el
    /// disco ni salir del equipo. Tampoco lo que no se puede escribir como URL.
    #[test]
    fn what_is_not_a_file_of_this_machine_is_refused_and_never_left_as_typed() {
        for path in [
            r"\\srv\docs\a.html",
            r"\\127.0.0.1\c$\a.html",
            r"\\localhost\c$\a.html",
            r"\\?\Volume{0f0f}\a.html",
            r"\\?\GLOBALROOT\Device\Mup\srv\docs\a.html",
            r"\\.\pipe\x y",
            r"\\srv:80\x",
            r"\\se rver\x y",
            r"\\?\..\..\a.html",
            r"\\\srv\x",
        ] {
            for text in [path.to_string(), address(path)] {
                let (kind, url) = asked(&text);
                assert!(kind == "url" && url.starts_with("file:"), "{path}: {kind} {url}");
                let url = sillar_url::Url::parse(&url).unwrap();
                assert!(sillar_net::file_path(&url).is_err(), "{path}: {}", url.as_str());
            }
        }
    }

    #[test]
    fn what_is_not_a_path_is_read_as_before() {
        for text in ["// pendiente", "//", r"\\ x", "? //srv/a", "\"hola\"", "c:relativa"] {
            assert_eq!(asked(text).0, "busqueda", "{text}");
        }
        assert_eq!(asked("example.org/a b").0, "busqueda");
        assert_eq!(asked("example.org"), ("url", "http://example.org/".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn a_whole_unix_path_is_never_searched_even_if_it_does_not_exist() {
        let cases = [
            ("/no/existe/informe salarios.pdf", "file:///no/existe/informe%20salarios.pdf"),
            ("/no/existe", "file:///no/existe"),
            ("/a/../b#1?%41|c\\d", "file:///b%231%3F%2541%7Cc%5Cd"),
        ];
        for (typed, url) in cases {
            assert_eq!(asked(typed), ("url", url.to_string()), "{typed}");
        }
        assert_eq!(asked("~/no existe").0, "url");
        assert_eq!(asked("~ hola").0, "busqueda");
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_file_is_its_address_and_nothing_else_changes() {
        use std::ffi::{OsStr, OsString};
        use std::os::unix::ffi::OsStrExt;
        let d = std::env::temp_dir().join(format!("sillar-rutas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("otra/sub")).unwrap();
        let d = std::fs::canonicalize(&d).unwrap();
        let given = |args: &[&[u8]]| file_args(&args.iter().map(|a| OsStr::from_bytes(a).to_os_string()).collect::<Vec<OsString>>(), Some(&d));
        let named = |url: &str| sillar_net::file_path(&sillar_url::Url::parse(url).unwrap()).unwrap();
        for name in [&b"pagina.html"[..], b"con espacios.html", b"a\xffb.html", b"--raro.html", b"example.org"] {
            let file = d.join(OsStr::from_bytes(name));
            std::fs::write(&file, "x").unwrap();
            for typed in [&[b"./", name].concat()[..], file.as_os_str().as_bytes()] {
                for args in [vec![typed], vec![b"--single-argument".as_slice(), typed]] {
                    let urls = parse_args(&given(&args).unwrap()).urls;
                    // La URL nombra ese archivo, byte a byte, y el navegador la toma por URL.
                    assert_eq!(named(&urls[0]), file, "{typed:?}: {urls:?}");
                    assert_eq!(asked(&urls[0]), ("url", urls[0].clone()));
                }
            }
        }
        // Sin `./`, tambien lo que parece un servidor. Con `--` delante es una opcion, salvo detras.
        assert!(given(&[b"example.org"]).unwrap()[0].ends_with("/example.org"));
        assert_eq!(given(&[b"--raro.html"]).unwrap(), ["--raro.html"]);
        assert!(given(&[b"--single-argument", b"--raro.html"]).unwrap()[1].starts_with("file:///"));

        // Lo que no es un archivo existente, y lo que lleva su esquema aunque exista, como venia.
        std::fs::create_dir_all(d.join("http:/a.example")).unwrap();
        std::fs::write(d.join("http:/a.example/x"), "x").unwrap();
        assert!(d.join("http://a.example/x").is_file());
        for text in ["", ".", "otra", "noexiste.html", "pagina.html/", "un texto", "http://a.example/x", "file://x", "--perfil=pagina.html"] {
            assert_eq!(given(&[text.as_bytes()]).unwrap(), [text], "{text}");
        }
        // Detras de un enlace, `..` sube desde su destino. El enlace que se abre sigue siendo el.
        std::fs::write(d.join("otra/x.html"), "de otra").unwrap();
        std::fs::write(d.join("x.html"), "de arriba").unwrap();
        std::os::unix::fs::symlink(d.join("otra/sub"), d.join("enlace")).unwrap();
        std::os::unix::fs::symlink(d.join("otra/x.html"), d.join("atajo.html")).unwrap();
        assert_eq!(named(&given(&[b"enlace/../x.html"]).unwrap()[0]), d.join("otra/x.html"));
        assert_eq!(named(&given(&[b"atajo.html"]).unwrap()[0]), d.join("atajo.html"));
        // Lo que no es texto ni un archivo no se cambia por otra cosa: es un error.
        for wrong in [&[b"no\xff".as_slice()][..], &[b"--perfil=p\xff"], &[b"--single-argument", b"http://a.example/\xff"]] {
            assert!(given(wrong).is_err(), "{wrong:?}");
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn asking_for_anything_of_the_tests_needs_a_profile_and_no_unknown_argument() {
        for alone in ["--prueba=g.txt", "--ua=chrome", "--client-hints=no", "--window-chrome=si", "--perfil-js", "--registro-red=r"] {
            assert_eq!(said(&[alone]).as_deref(), Some(NO_PROFILE), "{alone}");
            assert_eq!(said(&["--perfil=p", alone]), None, "{alone}");
        }
        assert_eq!(said(&["--prueba=g.txt", "--perfil="]).as_deref(), Some(NO_PROFILE));
        for wrong in ["--profile=p", "--perfil", "-perfil=p", "--prueba", "--incognito=si"] {
            let why = said(&["--perfil=p", "--prueba=g.txt", wrong]).unwrap_or_default();
            assert!(why.ends_with(wrong), "{wrong}: {why}");
        }
        // Sin `=` sigue siendo pedir una prueba, y el guion no se toma por una direccion.
        assert!(said(&["--prueba", "g.txt"]).is_some());
        let all = ["--perfil=p", "--prueba=g", "--escala=1", "--tamano=8x8", "--lang=es", "--incognito", "--sin-gpu", "--sin-webgl2"];
        assert_eq!(said(&[&all[..], &["--consola", "http://127.0.0.1/"]].concat()), None);
        // Fuera del modo de prueba, como siempre.
        assert_eq!(said(&["--profile=p", "--single-argument", "-x", "--perfil", "--incognito"]), None);
    }
}
