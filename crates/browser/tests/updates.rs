//! La interfaz de las actualizaciones en el navegador entero, con lo que se ensena fingido (una
//! prueba nunca pregunta a nadie): el aviso de la primera vez, la entrada del menu que abre la web en
//! una pestana y los ajustes. El mismo binario hace de renderer; servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar::strings as s;
use sillar_sys::sandbox;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Instant;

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

fn args(entry: &str) -> Vec<OsString> {
    [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()
}

/// Cada pagina pone en el titulo su ruta.
fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let mut b = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut b) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&b[..n]),
                    }
                }
                let text = String::from_utf8_lossy(&buf);
                let path = text.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_string();
                let page = format!("<!doctype html><title>{path}</title><body>");
                let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
                let _ = s.write_all(out.as_bytes());
            });
        }
    });
    port
}

/// Titulo `<nombre> <alto de la pagina en DIP>`: el aviso le quita a la pagina lo que mide.
fn height(name: &str) -> String {
    format!("esperar 500\njs document.title = '{name} ' + innerHeight\nesperar_titulo {name} 120\ntitulo titulos.txt\n")
}

/// Para mirarlas: las capturas, a la carpeta que diga `SILLAR_CAPTURAS`.
fn keep_captures(dir: &std::path::Path) {
    if let Some(keep) = std::env::var_os("SILLAR_CAPTURAS") {
        for name in ["aviso.png", "menu.png", "ajustes.png", "bajando.png", "lista.png", "medida.png", "sin_claves.png"] {
            let _ = std::fs::copy(dir.join(name), std::path::Path::new(&keep).join(name));
        }
    }
}

#[test]
fn notice_menu_entry_and_get_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server();
    let dir = std::env::temp_dir().join(format!("sillar-actualizaciones-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("perfil")).unwrap();
    let preview = format!("disponible 9.9.9\naviso\nweb http://127.0.0.1:{port}/obtener\n");
    std::fs::write(dir.join("perfil/actualizaciones.prueba"), preview).unwrap();
    let script = [
        format!("navegar http://127.0.0.1:{port}/inicio\nesperar_carga\n"),
        height("con_aviso"),
        // La de incognito no lleva el aviso.
        format!("tecla ctrl+shift+n\nventana 1\nesperar 500\nnavegar http://127.0.0.1:{port}/privada\nesperar_carga\n"),
        height("incognito"),
        "cerrar_ventana\nventana 0\nesperar 500\n".into(),
        "capturar aviso.png\nclic_pregunta entendido\n".into(),
        height("sin_aviso"),
        "clic_pregunta menu\nesperar_menu\ncapturar menu.png\n".into(),
        format!("clic_menu 127.0.0.1:{port}\nesperar_carga\nesperar_titulo obtener 120\ntitulo titulos.txt\npestanas pestanas.txt\n"),
        "ventana 0\nnavegar sillar://ajustes/\nesperar_carga\nrueda 450 400 -48\nesperar 500\ncapturar ajustes.png\nclic_pregunta obtener\nesperar_carga\nesperar_titulo obtener 120\ntitulo titulos.txt\npestanas pestanas2.txt\nsalir\n".into(),
    ]
    .concat();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        scale: Some(1.0),
        // Como las demas de este archivo: el idioma es del proceso y corren a la vez.
        lang: Some(sillar_strings::Lang::Es),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        ..Options::default()
    };
    if cfg!(target_os = "linux") {
        updates_come_from_the_system(&dir, opts, port);
        return;
    }
    let code = sillar::app::run(opts.clone(), Instant::now());
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (titles, tabs, log) = (read("titulos.txt"), read("pestanas.txt"), read("prueba.log"));
    let again = read("pestanas2.txt");
    assert_eq!(code, 0, "{log}");
    let lines: Vec<&str> = titles.lines().collect();
    assert_eq!(lines.len(), 5, "{titles} {log}");
    let number = |line: &str| line.rsplit(' ').next().unwrap().parse::<i32>().unwrap();
    assert_eq!(number(lines[1]) - number(lines[0]), 36, "en incognito no hay aviso: {titles}");
    assert_eq!(number(lines[2]) - number(lines[0]), 36, "el aviso se quita al darlo por leido: {titles}");
    // «Obtener» abre la web en otra pestana.
    assert_eq!(lines[3], "obtener", "{log}");
    assert_eq!(tabs.matches("127.0.0.1").count(), 2, "{tabs}");
    // El boton de los ajustes abre otra (la primera de la web ya se habia ido a los ajustes).
    // (Su nombre va en el idioma de Windows.)
    assert_eq!((lines[4], again.trim().replace("settings", "ajustes").as_str()), ("obtener", "127.0.0.1 ajustes 127.0.0.1*"), "{log}");

    // La copia instalada: bajando, lista y, en una red de uso medido, con su boton (fingido: sin
    // claves no hay nada que bajar).
    for (preview, button) in [("bajando 9.9.9", None), ("lista 9.9.9", Some("obtener")), ("medida 9.9.9", Some("descargar"))] {
        let name = preview.split(' ').next().unwrap();
        std::fs::write(dir.join("perfil/actualizaciones.prueba"), preview).unwrap();
        let click = button.map_or_else(String::new, |b| format!("clic_pregunta {b}\nesperar 300\n"));
        let script = format!("navegar sillar://ajustes/\nesperar_carga\nrueda 450 400 -48\nesperar 500\ncapturar {name}.png\n{click}salir\n");
        std::fs::write(dir.join("guion.txt"), script).unwrap();
        let code = sillar::app::run(opts.clone(), Instant::now());
        let log = read("prueba.log");
        assert_eq!(code, 0, "{log}");
        assert!(!log.contains("no hay pregunta"), "{preview}: {log}");
    }

    // Sin nada fingido, que es lo de cualquier compilacion sin claves: ni aviso ni nada que ofrecer.
    std::fs::remove_file(dir.join("perfil/actualizaciones.prueba")).unwrap();
    let script = [
        format!("navegar http://127.0.0.1:{port}/sin\nesperar_carga\n"),
        height("sin_claves"),
        "navegar sillar://ajustes/\nesperar_carga\nrueda 450 400 -48\nesperar 500\ncapturar sin_claves.png\nsalir\n".into(),
    ]
    .concat();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    std::fs::remove_file(dir.join("titulos.txt")).unwrap();
    let code = sillar::app::run(opts, Instant::now());
    keep_captures(&dir);
    let (titles, log) = (read("titulos.txt"), read("prueba.log"));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}");
    assert_eq!(titles.trim().rsplit(' ').next().unwrap().parse::<i32>().unwrap(), number(lines[0]) + 36, "{titles} {log}");
}

/// Con la version nueva fingida como lista para ponerse (`version.prueba`; no se instala nada):
/// reiniciar pregunta a las paginas y avisa de lo que se pierde, un lector no lo hace solo, y la
/// barra cuenta la vuelta atras o la sesion que no se restauro.
#[test]
fn restart_to_update_and_what_the_bar_tells() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server();
    let dir = std::env::temp_dir().join(format!("sillar-reiniciar-ui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let profile = dir.join("perfil");
    std::fs::create_dir_all(&profile).unwrap();
    std::fs::write(profile.join("actualizaciones.prueba"), "lista 9.9.9\n").unwrap();
    let preview = |text: &str| std::fs::write(profile.join("version.prueba"), text).unwrap();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let run = |script: String| {
        std::fs::write(dir.join("guion.txt"), script).unwrap();
        for old in ["titulos.txt", "pestanas.txt", "menu.txt", "lector.txt", "prueba.log"] {
            let _ = std::fs::remove_file(dir.join(old));
        }
        let opts = Options {
            profile_dir: Some(profile.clone()),
            custom_profile: true,
            test_script: Some(dir.join("guion.txt")),
            window_size: Some((900, 600)),
            scale: Some(1.0),
            lang: Some(sillar_strings::Lang::Es),
            child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
            no_gpu: true,
            ..Options::default()
        };
        assert_eq!(sillar::app::run(opts, Instant::now()), 0, "{}", read("prueba.log"));
        let log = read("prueba.log");
        assert!(!log.contains("no hay") && !log.contains("desconocida"), "{log}");
    };
    let restart = sillar_strings::UPDATE_RESTART.es;
    let about = "navegar sillar://ajustes/\nesperar_carga\nrueda 450 400 -48\nesperar 500\n";

    // Un lector de pantalla lo ve, pero ni desde el menu ni desde Configuracion reinicia el solo.
    preview("lista 9.9.9\n");
    run(format!(
        "navegar http://127.0.0.1:{port}/uno\nesperar_carga\nclic_pregunta menu\nesperar_menu\nmenu menu.txt\n\
         lector pulsar menuitem \"{restart}\"\nesperar 500\ntecla escape\n{about}lector pulsar button \"{restart}\"\nesperar 800\narbol lector.txt\n\
         pestanas pestanas.txt\nsalir\n"
    ));
    assert!(read("menu.txt").contains("Page(Restart)"), "{}", read("menu.txt"));
    assert!(!profile.join("reinicio.prueba").exists() && !profile.join("reanudar").exists(), "{}", read("lector.txt"));
    // Cerrado con la ventana pintada: el arranque se da por bueno.
    assert!(profile.join("confirmado.prueba").exists());

    // La pagina con cambios pregunta, y quedarse deja todo como estaba. Con una ventana de incognito,
    // la primera vez solo avisa.
    run(format!(
        "navegar http://127.0.0.1:{port}/antes\nesperar_carga\nnavegar http://127.0.0.1:{port}/cambios\nesperar_carga\njs window.onbeforeunload = e => e.preventDefault()\nclic 450 400\n\
         esperar 500\nsalida cancelar\nclic_pregunta menu\nesperar_menu\nclic_menu Page(Restart)\nesperar 1000\npestanas pestanas.txt\n\
         titulo titulos.txt\nsalida salir\ntecla ctrl+shift+n\nventana 1\nesperar 500\nventana 0\ntecla ctrl+t\n{about}clic_pregunta reiniciar\nesperar 800\n\
         capturar aviso_reinicio.png\ntitulo titulos.txt\nclic_pregunta reiniciar\nesperar 2000\nsalir\n"
    ));
    assert_eq!(read("titulos.txt").lines().count(), 2, "con el primer clic sigue abierto: {}", read("titulos.txt"));
    assert!(profile.join("reinicio.prueba").exists() && profile.join("reanudar").exists(), "{}", read("prueba.log"));

    // Tras el reinicio vuelve la sesion aunque no este puesto «continuar donde lo dejaste», y una vez.
    preview("vuelta 0.3.0 0.2.0\n");
    let after = format!("navegar http://127.0.0.1:{port}/tras\nesperar_carga\n");
    run(format!(
        "esperar 800\npestanas pestanas.txt\n{after}{}capturar vuelta.png\nclic_pregunta entendido\n{}tecla ctrl+1\nesperar 300\ntecla alt+left\nesperar_titulo antes 60\nsalir\n",
        height("con"),
        height("sin")
    ));
    let number = |line: &str| line.rsplit(' ').next().unwrap().parse::<i32>().unwrap();
    let titles = read("titulos.txt");
    let lines: Vec<&str> = titles.lines().collect();
    assert_eq!(number(lines[1]) - number(lines[0]), 36, "la barra se quita: {titles}");
    assert!(!profile.join("reanudar").exists());
    assert_eq!(read("pestanas.txt").trim().replace("settings", "ajustes"), "127.0.0.1 ajustes*", "{}", read("prueba.log"));

    // Dos arranques sin llegar: se abre sin la sesion, y sin contestar no se pierde.
    std::fs::remove_file(profile.join("version.prueba")).unwrap();
    run(format!("orden inicio_continuar\nesperar 300\nnavegar http://127.0.0.1:{port}/guardada\nesperar_carga\nsalir\n"));
    preview("sin-sesion\n");
    // Tampoco al volver a abrir ventana con solo una de incognito.
    let again = "tecla ctrl+shift+n\nventana 1\nesperar 500\nventana 0\ncerrar_ventana\nventana 0\nesperar 300\ntecla ctrl+n\nesperar 500\nventana 1\npestanas otra.txt\n";
    run(format!("esperar 800\npestanas pestanas.txt\ncapturar sin_sesion.png\n{again}salir\n"));
    assert_eq!(read("pestanas.txt").trim(), "nueva-pestana*", "{}", read("prueba.log"));
    assert_eq!(read("otra.txt").trim(), "incognito: nueva-pestana* | nueva-pestana*", "{}", read("prueba.log"));
    // Sigue ofrecida, y al restaurarla vuelve en su ventana.
    run("esperar 800\nclic_pregunta restaurar\nesperar 500\nventana 1\nesperar_titulo guardada 60\ntitulo titulos.txt\nsalir\n".into());
    assert_eq!(read("titulos.txt").trim(), "guardada", "{}", read("prueba.log"));

    if let Some(keep) = std::env::var_os("SILLAR_CAPTURAS") {
        for name in ["aviso_reinicio.png", "vuelta.png", "sin_sesion.png"] {
            let _ = std::fs::copy(dir.join(name), std::path::Path::new(&keep).join(name));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// El ensayo de `--ensayo` con el navegador entero: sale con 0 tras pintar una pagina en un renderizador,
/// sin ventana a la vista, y no deja nada.
#[cfg(windows)]
#[test]
fn the_rehearsal_of_a_new_version_runs_and_leaves_nothing() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let mut folder = None;
    let code = sillar_upgrade::rehearse(|asked| {
        let opts = Options {
            hidden: true,
            lang: Some(sillar_strings::Lang::Es),
            child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
            ..sillar::app::parse_args(asked)
        };
        folder = opts.test_script.as_ref().and_then(|s| s.parent()).map(std::path::Path::to_path_buf);
        sillar::app::run(opts, Instant::now())
    });
    assert_eq!(code, 0);
    assert!(!folder.unwrap().exists());
}

/// En Linux las actualizaciones llegan con el sistema: aun con todo fingido en el perfil no hay
/// aviso, ni entrada en el menu, ni boton en los ajustes, que lo dicen.
fn updates_come_from_the_system(dir: &std::path::Path, opts: Options, port: u16) {
    let script = [
        format!("navegar http://127.0.0.1:{port}/inicio\nesperar_carga\n"),
        height("normal"),
        format!("tecla ctrl+shift+n\nventana 1\nesperar 500\nnavegar http://127.0.0.1:{port}/privada\nesperar_carga\n"),
        height("incognito"),
        "cerrar_ventana\nventana 0\nesperar 500\ncapturar aviso.png\n".into(),
        "clic_pregunta menu\nesperar_menu\nmenu menu.txt\ncapturar menu.png\ntecla escape\n".into(),
        "navegar sillar://ajustes/\nesperar_carga\nrueda 450 400 -48\nesperar 500\ncapturar ajustes.png\narbol ajustes.txt\npestanas pestanas.txt\nsalir\n"
            .into(),
    ]
    .concat();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let code = sillar::app::run(opts, Instant::now());
    keep_captures(dir);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (titles, menu, tree, tabs, log) = (read("titulos.txt"), read("menu.txt"), read("ajustes.txt"), read("pestanas.txt"), read("prueba.log"));
    let _ = std::fs::remove_dir_all(dir);
    assert_eq!(code, 0, "{log}");
    assert!(!log.contains("no hay pregunta"), "{log}");
    let heights: Vec<&str> = titles.lines().filter_map(|l| l.rsplit(' ').next()).collect();
    assert!(heights.len() == 2 && heights[0] == heights[1], "hay aviso: {titles}");
    // La entrada iria la primera y abriria la web o los ajustes.
    assert!(menu.starts_with("Some(NewTab)"), "{menu}");
    assert!(!menu.contains("OpenInNewTab") && menu.matches("Show(Settings)").count() == 1, "{menu}");
    assert!([s::UPDATE_SYSTEM.es, s::UPDATE_SYSTEM.en].iter().any(|t| tree.contains(t)), "{tree}");
    for button in [s::UPDATE_GET, s::UPDATE_DOWNLOAD] {
        assert!(![button.es, button.en].iter().any(|t| tree.contains(&format!("button {t:?}"))), "{tree}");
    }
    assert!(!tree.contains("9.9.9") && !tabs.contains("127.0.0.1"), "{tabs}\n{tree}");
}
