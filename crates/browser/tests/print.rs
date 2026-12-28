//! «Guardar como PDF» de extremo a extremo: Ctrl+P, la pregunta y el archivo que queda. El dialogo
//! de Windows no se abre: lo «elegido» lo pone la orden `elegir`.
//!
//! Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::TcpListener;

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

const PAGE: &str = "<!doctype html><title>Factura</title><body style='background:green'><p>Hola</p>";

/// Pide imprimirse al cargar; lleva un marco azul y otro aislado que tambien lo pide.
const SCRIPTED: &str = r#"<!doctype html><title>Recibo</title><body style='background:green'>
<script>
let n = 0;
onafterprint = () => { n++; document.title = 'tras' + n };
onmessage = () => { window.quiet = true };
print();
</script>
<iframe srcdoc="<title>Marco</title><body style='background:blue'><p>dentro"></iframe>
<iframe sandbox=allow-scripts srcdoc="<script>print(); parent.postMessage(1, '*')</script>"></iframe>"#;

fn serve() -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in server.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut head = [0u8; 4096];
                let n = s.read(&mut head).unwrap_or(0);
                if n == 0 {
                    return;
                }
                let asked = String::from_utf8_lossy(&head[..n]);
                let body = match asked.split(['?', ' ']).nth(1) {
                    Some("/solo") => SCRIPTED,
                    Some("/teclas") => KEYS,
                    _ => PAGE,
                };
                let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                let _ = s.write_all(out.as_bytes());
            });
        }
    });
    port
}

/// Con Ctrl+P, se imprime ella (sin anular la tecla) o, con `?anula`, solo la anula.
const KEYS: &str = r#"<!doctype html><title>Teclas</title><script>
addEventListener('keydown', e => {
  if (!e.ctrlKey || e.key !== 'p') return;
  if (location.search) { e.preventDefault(); document.title = 'anulado' }
  else { print(); document.title = 'impreso' }
});
</script>"#;

/// Lo que pintan las hojas: el contenido de los flujos comprimidos.
fn drawn(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut rest = pdf;
    while let Some(at) = rest.windows(7).position(|w| w == b"stream\n") {
        rest = &rest[at + 7..];
        let Some(end) = rest.windows(10).position(|w| w == b"\nendstream") else { break };
        if let Ok(data) = sillar_codec::zlib_decompress(&rest[..end], 1 << 24) {
            out.push_str(&String::from_utf8_lossy(&data));
        }
        rest = &rest[end + 10..];
    }
    out
}

#[test]
fn ctrl_p_saves_the_page_as_a_pdf() {
    let port = serve();
    let dir = std::env::temp_dir().join(format!("sillar-imprimir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Cancelar; guardar sin los graficos de fondo, que es lo marcado; y con ellos.
    let script = "esperar_titulo Factura 120\nreloj 0\n\
                  elegir cancelado.pdf\ntecla ctrl+p\nesperar_dialogo 120\nreloj 500\ninforme informe.txt\ntecla escape\n\
                  tecla ctrl+p\nesperar_dialogo 120\nreloj 500\ntecla enter\nesperar_impresion 120\n\
                  elegir con.pdf\ntecla ctrl+p\nesperar_dialogo 120\nreloj 500\ntecla tab\ntecla tab\ntecla espacio\ntecla enter\n\
                  esperar_impresion 120\n";
    // Irse a otra pagina con el PDF a medias: se escribe igualmente.
    let leaving = format!(
        "elegir yendose.pdf\ntecla ctrl+p\nesperar_dialogo 120\nreloj 500\ntecla enter\n\
         navegar http://127.0.0.1:{port}/otra\nesperar_carga\nesperar_impresion 120\nsalir\n"
    );
    std::fs::write(dir.join("guion.txt"), format!("{script}{leaving}")).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec![format!("http://127.0.0.1:{port}/")],
        ..Options::default()
    };
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let report = std::fs::read_to_string(dir.join("informe.txt")).unwrap_or_default();
    // Escape no gasta lo elegido: lo usa el primer «Guardar».
    let without = std::fs::read(dir.join("cancelado.pdf")).unwrap_or_else(|e| panic!("{e}\n{report}{log}"));
    let with = std::fs::read(dir.join("con.pdf")).unwrap_or_else(|e| panic!("{e}\n{report}{log}"));
    let left_behind = std::fs::read(dir.join("yendose.pdf")).unwrap_or_else(|e| panic!("{e}\n{log}"));
    let mark = std::fs::read_to_string(dir.join("con.pdf:Zone.Identifier")).unwrap_or_default();
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).filter(|n| n.to_string_lossy().ends_with(".tmp")).collect();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(report.contains("dialogo=true"), "{report}");
    for pdf in [&without, &with, &left_behind] {
        assert!(pdf.starts_with(b"%PDF-1.") && pdf.trim_ascii_end().ends_with(b"%%EOF"), "{log}");
    }
    // El verde de la pagina solo sale con los graficos de fondo.
    assert!(!drawn(&without).contains("0 0.502 0 rg"));
    assert!(drawn(&with).contains("0 0.502 0 rg"), "{}", drawn(&with));
    // La marca de venido de internet es de Windows: donde no la hay no se inventa otra.
    assert_eq!(mark.contains("ZoneId=3"), cfg!(windows), "la marca de internet: {mark:?}");
    assert!(left.is_empty(), "quedan temporales: {left:?}");
}

/// `window.print()`: al cargar, cancelado no se repite sin un gesto; el de un marco imprime el
/// marco, y el de uno aislado no hace nada.
#[test]
fn a_page_prints_itself_and_cannot_insist() {
    let port = serve();
    let dir = std::env::temp_dir().join(format!("sillar-imprimir-script-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // El titulo solo cambia a `rechazado` si `print()` vuelve sin preguntar.
    let script = "esperar_dialogo 120\nreloj 500\ntecla escape\nesperar_titulo tras1 120\n\
                  js print(); document.title = 'rechazado'\nesperar_titulo rechazado 120\n\
                  elegir recibo.pdf\nclic 600 500\njs print()\nesperar_dialogo 120\nreloj 500\ntecla enter\n\
                  esperar_impresion 120\nesperar_titulo tras2 120\n\
                  elegir marco.pdf\nclic 600 500\njs frames[0].print()\nesperar_dialogo 120\nreloj 500\n\
                  tecla tab\ntecla tab\ntecla espacio\ntecla enter\nesperar_impresion 120\nsalir\n";
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec![format!("http://127.0.0.1:{port}/solo")],
        ..Options::default()
    };
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let whole = std::fs::read(dir.join("recibo.pdf")).unwrap_or_else(|e| panic!("{e}\n{log}"));
    let frame = std::fs::read(dir.join("marco.pdf")).unwrap_or_else(|e| panic!("{e}\n{log}"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(log.is_empty(), "{log}");
    assert!(whole.starts_with(b"%PDF-1.") && whole.trim_ascii_end().ends_with(b"%%EOF"));
    // El marco, con sus graficos de fondo: su azul y no el verde de la pagina.
    let drawn = drawn(&frame);
    assert!(drawn.contains("0 0 1 rg") && !drawn.contains("0 0.502 0 rg"), "{drawn}");
}

/// Ctrl+P pasa antes por la pagina: si lo anula no se abre nada, y si ella misma imprime se abre
/// un solo dialogo.
#[test]
fn ctrl_p_taken_by_the_page_opens_at_most_its_own_dialog() {
    let port = serve();
    let dir = std::env::temp_dir().join(format!("sillar-imprimir-teclas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Cada orden tras la tecla espera a que la pagina diga que hizo con ella.
    let script = format!(
        "esperar_titulo Teclas 120\ntecla ctrl+p\nesperar_dialogo 120\nreloj 500\ninforme abierto.txt\ntecla escape\n\
         esperar_titulo impreso 120\ninforme propia.txt\n\
         navegar http://127.0.0.1:{port}/teclas?anula\nesperar_titulo Teclas 120\ntecla ctrl+p\nesperar_titulo anulado 120\n\
         informe anula.txt\nsalir\n"
    );
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec![format!("http://127.0.0.1:{port}/teclas")],
        ..Options::default()
    };
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (open, own, cancelled) = (read("abierto.txt"), read("propia.txt"), read("anula.txt"));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(log.is_empty(), "{log}");
    assert!(open.contains("dialogo=true"), "{open}");
    assert!(own.contains("dialogo=false"), "{own}");
    assert!(cancelled.contains("dialogo=false"), "{cancelled}");
}
