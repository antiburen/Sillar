//! «Guardar como PDF» de extremo a extremo: Ctrl+P, la pregunta y el archivo que queda. El dialogo
//! de Windows no se abre: lo «elegido» lo pone la orden `elegir`.
//!
//! Servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use rsm_sys::sandbox;
use rsmium::app::{ChildLaunch, Options};
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
fn engine_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::renderer::child_main(rsmium::renderer::ENGINE);
    }
}

#[test]
fn media_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::media::child_entry();
    }
}

#[test]
fn gpu_child_entry() {
    if sandbox::is_sandboxed_child() {
        rsmium::gpu::child_entry();
    }
}

fn args(entry: &str) -> Vec<std::ffi::OsString> {
    [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()
}

const PAGE: &str = "<!doctype html><title>Factura</title><body style='background:green'><p>Hola</p>";

fn serve() -> u16 {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in server.incoming() {
            let Ok(mut s) = s else { continue };
            std::thread::spawn(move || {
                let mut head = [0u8; 4096];
                if s.read(&mut head).unwrap_or(0) == 0 {
                    return;
                }
                let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{PAGE}", PAGE.len());
                let _ = s.write_all(out.as_bytes());
            });
        }
    });
    port
}

/// Lo que pintan las hojas: el contenido de los flujos comprimidos.
fn drawn(pdf: &[u8]) -> String {
    let mut out = String::new();
    let mut rest = pdf;
    while let Some(at) = rest.windows(7).position(|w| w == b"stream\n") {
        rest = &rest[at + 7..];
        let Some(end) = rest.windows(10).position(|w| w == b"\nendstream") else { break };
        if let Ok(data) = rsm_codec::zlib_decompress(&rest[..end], 1 << 24) {
            out.push_str(&String::from_utf8_lossy(&data));
        }
        rest = &rest[end + 10..];
    }
    out
}

#[test]
fn ctrl_p_saves_the_page_as_a_pdf() {
    let port = serve();
    let dir = std::env::temp_dir().join(format!("rsmium-imprimir-{}", std::process::id()));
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
    assert_eq!(rsmium::app::run(opts, std::time::Instant::now()), 0);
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
    assert!(mark.contains("ZoneId=3"), "sin la marca de internet");
    assert!(left.is_empty(), "quedan temporales: {left:?}");
}
