//! El navegador entero: lo que un lector de pantalla veria de la interfaz (ventana normal, menu,
//! permiso, ajustes, acceso con contrasena e incognito) y lo que puede y no puede hacer con ella.
//!
//! No se abre ningun lector: el modo de prueba vuelca el arbol y pide cosas por la misma cola.
//! Servidores solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar::strings as s;
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn engine_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::renderer::child_main(sillar::renderer::ENGINE);
    }
}

#[test]
fn media_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::media::child_entry();
    }
}

#[test]
fn gpu_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::gpu::child_entry();
    }
}

fn args(entry: &str) -> Vec<std::ffi::OsString> {
    [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()
}

fn read_head(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) => buf.push(b[0]),
            _ => return None,
        }
        if buf.len() > 65536 {
            return None;
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// `/permiso`, desde donde se pide un permiso, `/acceso`, que pide usuario y contrasena, y
/// `/formulario`, que se envia solo; `posts` cuenta los envios.
fn server(posts: Arc<AtomicUsize>) -> u16 {
    server_at("127.0.0.1", posts)
}

fn server_at(ip: &str, posts: Arc<AtomicUsize>) -> u16 {
    let l = TcpListener::bind((ip, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let posts = posts.clone();
            std::thread::spawn(move || {
                while let Some(head) = read_head(&mut s) {
                    if head.starts_with("POST ") {
                        posts.fetch_add(1, Ordering::SeqCst);
                        let length = head.to_ascii_lowercase().split("content-length:").nth(1).and_then(|v| v.lines().next()?.trim().parse().ok());
                        let mut sent = vec![0; length.unwrap_or(0)];
                        if s.read_exact(&mut sent).is_err() {
                            return;
                        }
                    }
                    let path = head.split(' ').nth(1).unwrap_or("/").split('?').next().unwrap_or("/");
                    let signed = head.to_ascii_lowercase().contains("\r\nauthorization:");
                    let (status, extra, body) = match path {
                        "/archivo" => ("200 OK", "Content-Disposition: attachment; filename=\"datos.bin\"\r\n", "datos"),
                        "/acceso" if !signed => ("401 Unauthorized", "WWW-Authenticate: Basic realm=\"sala\"\r\n", "<title>no</title>"),
                        "/acceso" => ("200 OK", "", "<title>dentro</title>"),
                        "/permiso" => ("200 OK", "", "<title>pide</title>"),
                        "/raton" => (
                            "200 OK",
                            "",
                            "<title>listo</title><canvas style='position:fixed;left:0;top:0;width:100%;height:100%' onclick='this.requestPointerLock()'></canvas><script>document.onpointerlockchange=()=>document.title=document.pointerLockElement?'bloqueado':'libre'</script>",
                        ),
                        "/formulario" => (
                            "200 OK",
                            "",
                            "<title>formulario</title><form method=post action=/recibido><input name=a value=1></form><script>document.forms[0].submit()</script>",
                        ),
                        "/recibido" => ("200 OK", "", "<title>recibido</title>"),
                        "/" => ("200 OK", "", "<title>Portada</title><p>texto de la pagina</p>"),
                        _ => ("404 Not Found", "", "<title>nada</title>"),
                    };
                    let body = format!("<!doctype html><meta charset=utf-8>{body}");
                    let out = format!("HTTP/1.1 {status}\r\n{extra}Content-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// Ejecuta `script` y devuelve los volcados `names` y el registro.
fn trees(tag: &str, script: &[String], names: &[&str], setup: &[(&str, String)]) -> (Vec<(String, String)>, String) {
    let dir = std::env::temp_dir().join(format!("sillar-lector-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, body) in setup {
        std::fs::write(dir.join(file), body).unwrap();
    }
    let (code, log) = run(&dir, script);
    if let Ok(keep) = std::env::var("SILLAR_TEST_KEEP") {
        for e in std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "txt" || x == "log")) {
            std::fs::copy(e.path(), Path::new(&keep).join(format!("{tag}-{}", e.file_name().to_string_lossy()))).unwrap();
        }
    }
    let all = names.iter().map(|n| (n.to_string(), std::fs::read_to_string(dir.join(format!("{n}.txt"))).unwrap_or_default())).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}");
    (all, log)
}

/// Ejecuta `script` y devuelve el codigo de salida y el registro.
fn run(dir: &Path, script: &[String]) -> (i32, String) {
    std::fs::write(dir.join("guion.txt"), script.join("\n")).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((1000, 700)),
        scale: Some(1.0),
        lang: Some(s::Lang::Es),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    (code, log)
}

#[test]
fn the_interface_is_told_and_used_like_with_the_mouse() {
    // En Linux WebM se abre en el aislamiento estricto: no hay ajuste que aflojar.
    let webm_setting = !cfg!(target_os = "linux");
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server(Arc::default());
    let dir = std::env::temp_dir().join(format!("sillar-lector-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let at = format!("http://127.0.0.1:{port}");
    let go = |path: &str, title: &str| format!("navegar {at}{path}\nesperar_carga\nesperar_titulo {title} 120");
    let secret = "clave-muy-secreta";
    let script = [
        format!("{}\nesperar 300\narbol normal.txt", go("/", "Portada")),
        format!("lector pulsar button \"{}\"\narbol menu.txt\ntecla escape", s::TIP_MENU.es),
        // La barra de direcciones: el valor se escribe como con el teclado.
        format!("lector valor textbox = {at}/otra\narbol escrito.txt\ntecla escape\ntecla escape"),
        // Un permiso: no se concede desde el lector y negarlo espera su plazo.
        format!(
            "reloj 0\nnavegar {at}/permiso\nesperar_carga\nesperar_titulo pide 120\njs Notification.requestPermission()\nesperar_permiso 120\nreloj 0\narbol permiso.txt"
        ),
        format!("lector pulsar button \"{}\"\nreloj 600\nlector pulsar button \"{}\"\narbol concedido.txt", s::ALLOW.es, s::ALLOW.es),
        format!(
            "{}\nreloj 0\nnavegar {at}/permiso?2\nesperar_carga\nesperar_titulo pide 120\njs Notification.requestPermission()\nesperar_permiso 120\nreloj 0",
            go("/", "Portada")
        ),
        format!("lector pulsar button \"{}\"\narbol pronto.txt\nreloj 600\nlector pulsar button \"{}\"\narbol negado.txt", s::BLOCK.es, s::BLOCK.es),
        // Ajustes: un interruptor.
        "navegar sillar://ajustes/\nesperar 300\narbol ajustes.txt".into(),
        format!("lector pulsar switch \"{}\"\narbol ajustes2.txt", s::SET_HOME_BUTTON.es),
        // Aflojar una proteccion tampoco: quitar JavaScript si, volver a permitirlo no.
        format!("lector pulsar switch \"{}\"\nlector pulsar switch \"{}\"", s::SET_JAVASCRIPT.es, s::SET_JAVASCRIPT.es),
        match webm_setting {
            true => format!("lector pulsar switch \"{}\"\nlector pulsar radio \"{}\"\narbol aflojar.txt", s::SET_WEBM.es, s::SET_THIRD_ALLOW.es),
            false => format!("lector pulsar radio \"{}\"\narbol aflojar.txt", s::SET_THIRD_ALLOW.es),
        },
        // Negado, el foco queda en el control: con el teclado si se puede, pasado un momento.
        "reloj 1100\ntecla intro\narbol teclado.txt".into(),
        // Acceso con contrasena: se escribe y no se lee.
        format!("reloj 0\nnavegar {at}/acceso\nesperar_dialogo 120\nreloj 0"),
        format!("lector valor textbox \"{}\" = ana\nlector valor \"{}\" = {secret}\narbol acceso.txt", s::PW_USERNAME.es, s::PW_PASSWORD.es),
        format!("reloj 600\nlector pulsar button \"{}\"\nesperar_titulo dentro 120\narbol guardar.txt", s::SIGN_IN.es),
        format!("lector pulsar button \"{}\"", s::PW_SAVE.es),
        // Las contrasenas guardadas: ni se muestran ni se copian desde el lector.
        "contrasenas reautenticar si".into(),
        "navegar sillar://contrasenas/\nesperar 300\narbol guardadas.txt".into(),
        format!("lector pulsar button \"{}\"\narbol mostrar.txt", s::PW_SHOW.es),
        format!("lector pulsar button \"{}\"\narbol editando.txt", s::PW_EDIT.es),
        // Una descarga acabada y una pagina que no carga se anuncian.
        format!("navegar {at}/archivo\nesperar_descargas 1 120\nesperar 300\narbol descarga.txt"),
        "navegar http://127.0.0.1:1/\nesperar_carga\narbol error.txt".into(),
        "orden nueva_incognito\nventana 1\nesperar 300\narbol incognito.txt".into(),
        "salir\n".into(),
    ];
    let (code, log) = run(&dir, &script);
    let tree = |name: &str| {
        let t = std::fs::read_to_string(dir.join(name)).unwrap_or_default();
        let dirs = dir.display().to_string();
        t.replace(&format!("127.0.0.1:{port}"), "SERVIDOR").replace(&dirs, "PERFIL")
    };
    if let Ok(keep) = std::env::var("SILLAR_TEST_KEEP") {
        for e in std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "txt" || x == "log")) {
            std::fs::copy(e.path(), Path::new(&keep).join(e.file_name())).unwrap();
        }
    }
    let all: Vec<(String, String)> = [
        "normal",
        "menu",
        "escrito",
        "permiso",
        "concedido",
        "pronto",
        "negado",
        "ajustes",
        "ajustes2",
        "aflojar",
        "teclado",
        "acceso",
        "guardar",
        "guardadas",
        "mostrar",
        "editando",
        "descarga",
        "error",
        "incognito",
    ]
    .into_iter()
    .map(|n| (n.to_string(), tree(&format!("{n}.txt"))))
    .collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}");
    for (name, t) in &all {
        assert!(!t.is_empty(), "{name} sin volcado\n{log}");
        assert!(!t.contains(secret), "{name}: se lee la contrasena\n{t}");
    }
    assert!(!log.contains("lector: no hay"), "{log}");
    let get = |name: &str| all.iter().find(|x| x.0 == name).map(|x| x.1.clone()).unwrap_or_default();
    let has = |name: &str, line: &str| assert!(get(name).contains(line), "{name} sin `{line}`\n{}", get(name));
    let lacks = |name: &str, line: &str| assert!(!get(name).contains(line), "{name} con `{line}`\n{}", get(name));
    // Hasta que se pregunta no se monta nada: la primera vez es el primer montaje.
    has("normal", "montajes 1\n");
    has("menu", "menu \"Menú principal\"");
    lacks("normal", "menuitem");
    has("escrito", "value=\"http://SERVIDOR/otra\"");
    // La pregunta sigue tras intentar permitir, antes y despues de su plazo.
    has("concedido", "alertdialog");
    has("concedido", s::A11Y_ANSWER_KEYS.es);
    // En las preguntas el foco no se mueve.
    lacks("concedido", &format!("button \"{}\" focusable focused", s::ALLOW.es));
    has("pronto", "alertdialog");
    lacks("negado", "alertdialog");
    has("ajustes", &format!("switch {:?} focusable checkable\n", s::SET_HOME_BUTTON.es));
    has("ajustes2", &format!("switch {:?} focusable checkable checked", s::SET_HOME_BUTTON.es));
    for (role, name) in [("switch", s::SET_JAVASCRIPT), ("switch", s::SET_WEBM)] {
        if name.es == s::SET_WEBM.es && !webm_setting {
            // Nada que aflojar: ni el ajuste ni su texto.
            lacks("aflojar", name.es);
            continue;
        }
        has("aflojar", &format!("{role} \"{}\" focusable checkable\n", name.es));
    }
    has("aflojar", &format!("radio \"{}\" focusable checkable focused\n", s::SET_THIRD_ALLOW.es));
    has("aflojar", &format!("announce {:?}", s::A11Y_BY_KEYBOARD.es));
    has("teclado", &format!("radio \"{}\" focusable checkable checked focused\n", s::SET_THIRD_ALLOW.es));
    has("acceso", &format!("secret({})", secret.len()));
    has("acceso", "value=\"ana\"");
    // Detras del dialogo no hay nada que usar.
    lacks("acceso", "switch ");
    has("guardadas", "ana");
    has("mostrar", s::A11Y_BY_KEYBOARD.es);
    // De la contrasena guardada no se dice ni cuanto mide.
    has("editando", "secret(10)");
    lacks("editando", &format!("secret({})", secret.len()));
    has("descarga", &format!("announce \"{}: datos.bin\"", s::A11Y_DOWNLOADED.es));
    has("error", "announce \"127.0.0.1:1. ");
    has("incognito", &format!("text {:?}", s::INCOGNITO.es));
    // Siempre como Sillar.
    for (name, t) in &all {
        assert!(t.contains("document \"Sillar\""), "{name}\n{t}");
    }
}

/// Los usuarios de las contrasenas a la vista, en orden.
fn users(tree: &str) -> Vec<&str> {
    tree.lines().filter_map(|l| l.trim().strip_prefix("text \"")?.strip_suffix('"')).filter(|t| t.starts_with("usuario")).collect()
}

#[test]
fn what_is_pressed_is_what_was_looked_at() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let posts = Arc::new(AtomicUsize::new(0));
    let port = server(posts.clone());
    let at = format!("http://127.0.0.1:{port}");
    let mut csv = String::from("name,url,username,password\n");
    for i in 0..60 {
        csv.push_str(&format!("s,https://sitio{i:02}.example/,usuario{i:02},clave{i}\n"));
    }
    let script = [
        "contrasenas reautenticar si\ncontrasenas importar claves.csv".into(),
        "navegar sillar://contrasenas/\nesperar 300\narbol primero.txt".into(),
        // Un nodo guardado de una fila que ya no esta no es la que ocupa su puesto.
        format!("lector apuntar button \"{0}\"\nlector pulsar button \"{0}\"\nlector apuntado\narbol borrado.txt", s::PW_DELETE.es),
        // La rueda no la deshace el foco que quedo fuera de la vista; al cambiarlo si se va a el.
        format!("lector foco button \"{}\"\narbol foco.txt\nrueda 500 400 -15\narbol rueda0.txt\narbol rueda.txt", s::PW_EDIT.es),
        "tecla tab\narbol tab0.txt\narbol tab.txt".into(),
        // Desplazar hasta lo pedido cambia lo que hay en cada puesto: se pulsa lo mismo que se pidio.
        format!("rueda 500 400 -40\narbol lejos.txt\nlector pulsar button \"{}\"\narbol editando.txt", s::PW_EDIT.es),
        "salir\n".into(),
    ];
    let names = ["primero", "borrado", "rueda", "tab", "lejos", "editando"];
    let (all, log) = trees("filas", &script, &names, &[("claves.csv", csv)]);
    assert!(!log.contains("lector: no hay"), "{log}");
    let get = |name: &str| all.iter().find(|x| x.0 == name).map(|x| x.1.as_str()).unwrap_or_default();
    let (first, gone) = (users(get("primero")), users(get("borrado")));
    assert!(first.len() > 2 && !gone.contains(&first[0]) && gone.first() == first.get(1), "{first:?} {gone:?}");
    assert_ne!(users(get("rueda")), gone, "la rueda volvio atras");
    assert_eq!(users(get("tab")).first(), gone.first(), "al tabular no fue a lo enfocado");
    let asked = users(get("lejos"));
    let field = format!("textbox \"{}\"", s::PW_USERNAME.es);
    let value = format!("value=\"{}\"", asked.first().expect("filas"));
    let edited = get("editando").lines().any(|l| l.contains(&field) && l.contains(&value));
    assert!(edited, "{value}\n{}", get("editando"));

    // Lo demas que se niega.
    let toggle = |role: &str, name: &s::Text| format!("lector pulsar {role} \"{}\"", name.es);
    let twice = |role: &str, name: &s::Text| format!("{0}\n{0}", toggle(role, name));
    let script = [
        "navegar sillar://ajustes/\nesperar 300".into(),
        twice("switch", s::SET_CLEAR_ON_EXIT),
        toggle("radio", s::STARTUP_CONTINUE),
        twice("switch", s::SET_ASK_DOWNLOAD),
        twice("switch", s::SET_OPEN_PDF),
        twice("switch", s::SET_GPU),
        toggle("radio", s::SET_THIRD_INCOGNITO),
        // Una regla de bloquear se pone; ni se quita ni se rebaja.
        // El campo, lejos, solo es texto hasta que la pagina llega a el.
        format!("lector foco button \"{}\"", s::BLOCK_SITE.es),
        format!("lector valor textbox \"{}\" = ejemplo.test\n{}", s::SITE_FIELD_HINT.es, toggle("button", s::BLOCK_SITE)),
        toggle("button", s::REMOVE),
        format!("lector valor textbox \"{}\" = ejemplo.test\n{}", s::SITE_FIELD_HINT.es, toggle("button", s::CLEAR_ON_EXIT_SITE)),
        "arbol reglas.txt".into(),
        // Borrar tambien los ajustes de sitios se llevaria los bloqueos.
        format!(
            "navegar sillar://ajustes/borrar\nesperar 300\n{}\n{}\narbol borrar.txt",
            toggle("checkbox", s::CLEAR_SITE_SETTINGS),
            toggle("button", s::CLEAR_BUTTON)
        ),
        format!("navegar {at}/\nesperar_carga\nesperar_titulo Portada 120"),
        format!(
            "{0}\n{1}\n{0}\n{1}\n{2}\narbol burbuja.txt",
            toggle("button", s::TIP_SITE_INFO),
            toggle("button", s::BLOCK_SITE),
            toggle("button", s::CLEAR_ON_EXIT_SITE)
        ),
        format!("tecla escape\njs window.open('/x')\nesperar 500\n{}\narbol emergente.txt", toggle("button", s::TIP_POPUP_BLOCKED)),
        // Reenviar un formulario: el lector no; el foco queda en el boton y el teclado si.
        format!("navegar {at}/formulario\nesperar_titulo recibido 120\nreloj 0\ntecla f5\nesperar 500\narbol pregunta.txt\nreloj 600"),
        format!("{}\narbol reenvio.txt\nreloj 600\ntecla intro\narbol pronta.txt", toggle("button", s::RESEND)),
        "reloj 1100\ntecla intro\nesperar 500\nesperar_titulo recibido 120\narbol reenviado.txt".into(),
        // La contrasena guardada de un acceso se entrega con el teclado, no con el lector.
        format!("reloj 0\nnavegar {at}/acceso\nesperar_dialogo 120\nreloj 600"),
        format!("lector valor textbox \"{}\" = ana\nlector valor \"{}\" = secreta\n{}", s::PW_USERNAME.es, s::PW_PASSWORD.es, toggle("button", s::SIGN_IN)),
        format!("esperar_titulo dentro 120\n{}", toggle("button", s::PW_SAVE)),
        format!("orden borrar_datos\nesperar 300\nreloj 0\nnavegar {at}/acceso\nesperar_dialogo 120\nreloj 600"),
        format!("{}\narbol guardada.txt\nreloj 600\ntecla intro\nesperar_titulo dentro 120\narbol entrado.txt", toggle("button", s::SIGN_IN)),
        "salir\n".into(),
    ];
    let names = ["reglas", "borrar", "burbuja", "emergente", "pregunta", "reenvio", "pronta", "reenviado", "guardada", "entrado"];
    let (all, log) = trees("negado", &script, &names, &[]);
    assert!(!log.contains("lector: no hay"), "{log}");
    let get = |name: &str| all.iter().find(|x| x.0 == name).map(|x| x.1.as_str()).unwrap_or_default();
    let has = |name: &str, line: &str| assert!(get(name).contains(line), "{name} sin `{line}`\n{}", get(name));
    let lacks = |name: &str, line: &str| assert!(!get(name).contains(line), "{name} con `{line}`\n{}", get(name));
    let off = |role: &str, name: &s::Text| has("reglas", &format!("{role} \"{}\" focusable checkable\n", name.es));
    let on = |role: &str, name: &s::Text| has("reglas", &format!("{role} \"{}\" focusable checkable checked", name.es));
    on("switch", s::SET_CLEAR_ON_EXIT);
    off("radio", s::STARTUP_CONTINUE);
    on("switch", s::SET_ASK_DOWNLOAD);
    off("switch", s::SET_OPEN_PDF);
    off("switch", s::SET_GPU);
    off("radio", s::SET_THIRD_INCOGNITO);
    has("reglas", &s::site_rule("ejemplo.test", s::COOKIES_BLOCKED));
    lacks("reglas", &s::site_rule("ejemplo.test", s::COOKIES_CLEARED));
    has("borrar", &format!("checkbox \"{}\" focusable checkable checked", s::CLEAR_SITE_SETTINGS.es));
    has("borrar", &format!("button \"{}\" focusable focused", s::CLEAR_BUTTON.es));
    has("burbuja", &s::site_cookies(s::COOKIES_BLOCKED));
    has("burbuja", &format!("announce {:?}", s::A11Y_BY_MOUSE.es));
    assert_eq!(get("emergente").matches("tab \"").count(), 1, "{}", get("emergente"));
    has("pregunta", &format!("button \"{}\"", s::RESEND.es));
    has("reenvio", &format!("button \"{}\" focusable focused", s::RESEND.es));
    has("reenvio", &format!("announce {:?}", s::A11Y_BY_KEYBOARD.es));
    // En un dialogo tampoco basta medio segundo.
    has("pronta", &format!("button \"{}\"", s::RESEND.es));
    lacks("reenviado", &format!("button \"{}\"", s::RESEND.es));
    assert_eq!(posts.load(Ordering::SeqCst), 2);
    has("guardada", "value=\"ana\"");
    // Sigue preguntando, con el teclado donde Intro la acepta.
    has("guardada", &format!("button \"{}\"", s::SIGN_IN.es));
    let field = format!("textbox \"{}\" focusable editable value=\"ana\" focused", s::PW_USERNAME.es);
    has("guardada", &field);
    lacks("entrado", &format!("button \"{}\"", s::SIGN_IN.es));
}

/// La linea de `tree` que contiene `like`.
fn line<'a>(tree: &'a str, like: &str) -> &'a str {
    tree.lines().find(|l| l.contains(like)).unwrap_or_default()
}

#[test]
fn saved_logins_are_not_handed_over_by_the_next_enter() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server(Arc::default());
    let other = server_at("127.0.0.2", Arc::default());
    let at = format!("http://127.0.0.1:{port}");
    let button = |name: &s::Text| format!("lector pulsar button \"{}\"", name.es);
    let (user, pass) = (s::PW_USERNAME.es, s::PW_PASSWORD.es);
    let ask = format!("reloj 0\nnavegar {at}/acceso\nesperar_dialogo 120\nreloj 600");
    let script = [
        // Se guarda un acceso.
        ask.clone(),
        format!("lector valor textbox \"{user}\" = ana\nlector valor \"{pass}\" = secreta\n{}", button(s::SIGN_IN)),
        format!("esperar_titulo dentro 120\n{}\norden borrar_datos\nesperar 300", button(s::PW_SAVE)),
        // Otro sitio lleva a la pagina: la parada es «Cancelar», y el lector no la mueve.
        format!("navegar http://127.0.0.2:{other}/\nesperar_carga\nesperar_titulo Portada 120"),
        format!("reloj 0\njs location.href='{at}/acceso'\nesperar_dialogo 120\nreloj 600\narbol otra.txt"),
        format!("lector foco textbox \"{user}\"\nlector foco \"{pass}\"\nlector pulsar textbox \"{user}\"\nlector pulsar \"{pass}\""),
        format!("lector valor textbox \"{user}\" = eva\nlector valor \"{pass}\" = otra\n{}\narbol quieta.txt", button(s::SIGN_IN)),
        "reloj 1100\ntecla intro\nesperar 500\narbol cancelada.txt".into(),
        // Sin que nadie toque el dialogo, un Intro pronto tampoco lo entrega; uno pensado, si.
        ask.clone(),
        "tecla intro\nesperar 300\narbol recien.txt\nreloj 1100\ntecla intro\nesperar_titulo dentro 120\norden borrar_datos\nesperar 300".into(),
        // Cambiada la contrasena, el usuario guardado sigue siendo dato guardado.
        ask.clone(),
        format!("tecla tab\nteclear x\nreloj 3000\n{}\narbol cambiada.txt", button(s::SIGN_IN)),
        // Entrar con la nueva ofrece actualizarla: tampoco.
        format!("reloj 1100\ntecla intro\nesperar_titulo dentro 120\n{}\narbol actualizar.txt", button(s::PW_UPDATE)),
        button(s::PW_NOT_NOW),
        // Con el puntero bloqueado, lo pedido llega a su boton.
        format!("navegar {at}/raton\nesperar_carga\nesperar_titulo listo 120\nclic 500 400\nesperar_titulo bloqueado 120"),
        format!("{}\narbol raton.txt", button(s::TIP_MENU)),
        "salir\n".into(),
    ];
    let names = ["otra", "quieta", "cancelada", "recien", "cambiada", "actualizar", "raton"];
    let (all, log) = trees("guardado", &script, &names, &[]);
    assert!(!log.contains("lector: no hay"), "{log}");
    let get = |name: &str| all.iter().find(|x| x.0 == name).map(|x| x.1.as_str()).unwrap_or_default();
    let has = |name: &str, line: &str| assert!(get(name).contains(line), "{name} sin `{line}`\n{}", get(name));
    let lacks = |name: &str, line: &str| assert!(!get(name).contains(line), "{name} con `{line}`\n{}", get(name));
    let cancel = format!("button \"{}\" focusable focused", s::CANCEL.es);
    has("otra", &cancel);
    has("quieta", &cancel);
    has("quieta", "value=\"ana\"");
    has("quieta", "secret(10)");
    has("quieta", &format!("announce {:?}", s::A11Y_BY_KEYBOARD.es));
    lacks("cancelada", "alertdialog");
    lacks("cancelada", "document \"dentro\"");
    has("recien", &format!("button \"{}\"", s::SIGN_IN.es));
    has("cambiada", &format!("button \"{}\"", s::SIGN_IN.es));
    has("cambiada", &format!("announce {:?}", s::A11Y_BY_KEYBOARD.es));
    has("actualizar", &format!("button \"{}\"", s::PW_UPDATE.es));
    has("actualizar", &format!("announce {:?}", s::A11Y_BY_MOUSE.es));
    has("raton", "menu \"Menú principal\"");
}

#[test]
fn a_key_meant_for_something_else_does_not_use_what_the_reader_focused() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let button = |verb: &str, name: &s::Text| format!("lector {verb} button \"{}\"", name.es);
    let show = button("foco", s::PW_SHOW);
    let script = [
        "contrasenas reautenticar si\ncontrasenas importar claves.csv\nnavegar sillar://contrasenas/\nesperar 300\nreloj 0".into(),
        // Importar es de quien usa el navegador.
        format!("{}\narbol importar.txt", button("pulsar", s::PW_IMPORT)),
        // A quien esta escribiendo no se le quita el campo.
        format!("lector foco textbox \"{}\"\nteclear a\nreloj 500\n{show}\narbol escribiendo.txt", s::PW_SEARCH.es),
        format!("reloj 1600\n{show}\narbol movido.txt"),
        // Una tecla pronta no vale, ni la pulsacion del lector en otra cosa la libera...
        format!("{}\ntecla intro\narbol pronta.txt\ntecla escape", button("pulsar", s::TIP_SITE_INFO)),
        // ... y cualquier tecla reinicia la cuenta.
        "reloj 600\ntecla f2\nreloj 600\ntecla intro\narbol reiniciada.txt".into(),
        "reloj 1100\ntecla intro\narbol vista.txt".into(),
        // Moverse uno mismo la libera.
        format!("{}\ntecla tab\ntecla shift+tab\ntecla intro\narbol tabulada.txt", button("foco", s::PW_EXPORT)),
        // Pulsar con el raton, tambien.
        format!("tecla intro\n{}\nclic 990 690\ntecla intro\narbol raton.txt", button("foco", s::PW_EXPORT)),
        // Cambiar el usuario de un acceso guardado tampoco es del lector.
        format!("navegar sillar://contrasenas/\nesperar 300\n{}", button("pulsar", s::PW_EDIT)),
        format!("lector valor textbox \"{}\" = eva\n{}\narbol editada.txt", s::PW_USERNAME.es, button("pulsar", s::PW_SAVE_CHANGES)),
        "salir\n".into(),
    ];
    let names = ["importar", "escribiendo", "movido", "pronta", "reiniciada", "vista", "tabulada", "raton", "editada"];
    let csv = "name,url,username,password\ns,https://sitio.example/,ana,secreta\n".to_string();
    let (all, log) = trees("prestado", &script, &names, &[("claves.csv", csv)]);
    assert!(!log.contains("lector: no hay"), "{log}");
    let get = |name: &str| all.iter().find(|x| x.0 == name).map(|x| x.1.as_str()).unwrap_or_default();
    let has = |name: &str, line: &str| assert!(get(name).contains(line), "{name} sin `{line}`\n{}", get(name));
    let lacks = |name: &str, line: &str| assert!(!get(name).contains(line), "{name} con `{line}`\n{}", get(name));
    has("editada", &format!("textbox \"{}\"", s::PW_USERNAME.es));
    has("editada", &format!("announce {:?}", s::A11Y_BY_KEYBOARD.es));
    let focused = |name: &str, what: &s::Text| line(get(name), &format!("button \"{}\"", what.es)).contains("focused");
    has("importar", &format!("announce {:?}", s::A11Y_BY_KEYBOARD.es));
    assert!(focused("importar", s::PW_IMPORT), "{}", get("importar"));
    assert!(!focused("escribiendo", s::PW_SHOW), "{}", get("escribiendo"));
    assert!(line(get("escribiendo"), &format!("\"{}\"", s::PW_SEARCH.es)).contains("focused"), "{}", get("escribiendo"));
    assert!(focused("movido", s::PW_SHOW), "{}", get("movido"));
    lacks("pronta", s::PW_HIDE.es);
    lacks("reiniciada", s::PW_HIDE.es);
    has("vista", s::PW_HIDE.es);
    has("tabulada", s::PW_EXPORT_WARNING.es);
    has("raton", s::PW_EXPORT_WARNING.es);
}
