//! El navegador entero, con el renderer real en su sandbox: la etiqueta flotante del `title` de lo
//! que hay bajo el raton (tambien en una sombra, un SVG y un marco de otro sitio) y la de los
//! botones de la interfaz, y lo que la quita.
//!
//! Los plazos se prueban con reloj simulado en las pruebas de unidad; aqui se espera a que la
//! etiqueta este o no.
//!
//! Servidores solo en 127.0.0.1 y 127.0.0.2.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar::strings as s;
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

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

/// Sirve `page` en cualquier ruta de `host`.
fn server(host: &str, page: String) -> u16 {
    let l = TcpListener::bind((host, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let page = page.clone();
            std::thread::spawn(move || {
                while read_head(&mut s).is_some() {
                    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n", page.len());
                    if s.write_all(out.as_bytes()).and_then(|_| s.write_all(page.as_bytes())).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// La pagina: cada caso, en su franja de 40 px.
fn page(frame: u16) -> String {
    format!(
        r##"<!doctype html><meta charset="utf-8"><title>listo</title>
<style>body {{ margin: 0 }} .f {{ position: fixed; left: 10px; width: 200px; height: 40px; overflow: hidden; margin: 0 }}</style>
<div class="f" id="a" style="top: 10px" title="Caja uno&#13;&#10;segunda linea">a</div>
<div class="f" style="top: 60px" title="de fuera"><div title="" style="height: 40px">b</div></div>
<div class="f" id="host" style="top: 110px" title="del anfitrion"></div>
<svg class="f" style="top: 160px"><g><title id="st">un dibujo</title><rect width="200" height="40" fill="#888"/></g></svg>
<iframe class="f" style="top: 210px; border: 0" src="http://127.0.0.2:{frame}/"></iframe>
<input class="f" style="top: 260px" required>
<input class="f" style="top: 310px" type="file">
<a class="f" style="top: 360px" href="/x">un enlace sin nada</a>
<script>document.getElementById('host').attachShadow({{mode: 'open'}}).innerHTML = '<div style="height: 40px">c</div>';</script>"##
    )
}

struct Line {
    rect: (i32, i32, i32, i32),
    bounds: (i32, i32, i32, i32),
    text: String,
}

/// `etiqueta x,y wxh en bx,by bwxbh: texto`, o `sin_etiqueta`.
fn parse(line: &str) -> Option<Line> {
    let rest = line.strip_prefix("etiqueta ")?;
    let (at, text) = rest.split_once(": ")?;
    let n: Vec<i32> = at.split(|c: char| !c.is_ascii_digit() && c != '-').filter(|p| !p.is_empty()).filter_map(|p| p.parse().ok()).collect();
    Some(Line { rect: (n[0], n[1], n[2], n[3]), bounds: (n[4], n[5], n[6], n[7]), text: text.to_string() })
}

#[test]
fn the_title_under_the_mouse_is_shown_and_goes_away() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let frame = server("127.0.0.2", "<!doctype html><meta charset=utf-8><body style=margin:0><div title='dentro del marco' style='height:40px'>m</div>".into());
    let port = server("127.0.0.1", page(frame));
    let dir = std::env::temp_dir().join(format!("sillar-etiquetas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // El contenido empieza en y = 88: la franja n-esima queda en 108 + 50 n.
    let hover = |n: i32| format!("mover 30 {}", 108 + 50 * n);
    let (a, empty_title, shadow, svg, framed, required, file, link) = (hover(0), hover(1), hover(2), hover(3), hover(4), hover(5), hover(6), hover(7));
    let note = "etiqueta vistas.txt";
    // Lo que no debe salir no se puede esperar: se deja mas que el reposo y se anota.
    let never = "esperar 900\netiqueta vistas.txt";
    let (required_text, file_text, back) = (s::FORM_REQUIRED.es, s::FILE_NONE.es, s::BACK.es);
    let script = [
        format!("navegar http://127.0.0.1:{port}/\nesperar_carga\nesperar_titulo listo 120\nesperar 500"),
        // 0: el title, con su salto de linea.
        format!("{a}\nesperar_etiqueta Caja uno\n{note}"),
        // 1: title="" corta el del padre.
        format!("{empty_title}\nesperar_sin_etiqueta\n{never}"),
        // 2 a 4: sombra, SVG y marco de otro sitio.
        format!("{shadow}\nesperar_etiqueta del anfitrion\n{note}"),
        format!("{svg}\nesperar_etiqueta un dibujo\n{note}"),
        format!("{framed}\nesperar_etiqueta dentro del marco\n{note}"),
        format!("mover 500 500\nesperar_sin_etiqueta\n{note}"),
        // 6: un clic la quita y no vuelve sobre lo mismo.
        format!("{a}\nesperar_etiqueta Caja uno\nclic 30 108\n{note}\nmover 60 108\n{never}"),
        // 8: una tecla, la rueda.
        format!("{shadow}\nesperar_etiqueta del anfitrion\ntecla x\n{note}"),
        format!("{a}\nesperar_etiqueta Caja uno\nrueda 30 108 -1\n{note}"),
        // 10: un script cambia el texto a la vista y luego lo quita.
        format!("{svg}\nesperar_etiqueta un dibujo\njs document.getElementById('st').textContent = 'cambiado'\nesperar_etiqueta cambiado\n{note}"),
        format!("js document.getElementById('st').remove()\nesperar_sin_etiqueta\n{note}"),
        // 12: lo que ensenan los controles sin title, y un enlace sin nada.
        format!("{required}\nesperar_etiqueta {required_text}\n{note}"),
        format!("{file}\nesperar_etiqueta {file_text}\n{note}"),
        format!("{link}\nesperar_sin_etiqueta\n{never}"),
        // 15: navegar con una a la vista.
        format!(
            "{a}\nesperar_etiqueta Caja uno\nnavegar http://127.0.0.1:{port}/?otra\nesperar_sin_etiqueta\nesperar_carga\nesperar_titulo listo 120\n{never}"
        ),
        // 16: los botones de la interfaz: atras y la pestana.
        format!("mover 23 65\nesperar_etiqueta {back}\n{note}"),
        format!("mover 60 25\nesperar_etiqueta listo\n{note}"),
        // 18: otra pestana por teclado: nada de la que se deja.
        format!("{a}\nesperar_etiqueta Caja uno\ntecla ctrl+t\n{note}\nesperar_carga\n{never}"),
        "salir\n".to_string(),
    ]
    .join("\n");
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        scale: Some(1.0),
        lang: Some(s::Lang::Es),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let seen = std::fs::read_to_string(dir.join("vistas.txt")).unwrap_or_default();
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}\n{seen}");
    let lines: Vec<&str> = seen.lines().collect();
    let text = |i: usize| lines.get(i).map(|l| parse(l).map_or_else(|| l.to_string(), |p| p.text)).unwrap_or_default();
    let got: Vec<String> = (0..lines.len()).map(text).collect();
    let none = "sin_etiqueta";
    let expected = [
        "Caja uno\\nsegunda linea",
        none,
        "del anfitrion",
        "un dibujo",
        "dentro del marco",
        none,
        none,
        none,
        none,
        none,
        "cambiado",
        none,
        required_text,
        file_text,
        none,
        none,
        back,
        "listo",
        none,
        none,
    ];
    assert_eq!(got, expected, "{log}\n{seen}");
    // Bajo el cursor y dentro del area de la pagina; la de un boton, bajo el.
    let first = parse(lines[0]).unwrap();
    assert_eq!((first.rect.0, first.rect.1), (30, 128), "{seen}");
    for line in lines.iter().take(14).filter_map(|l| parse(l)) {
        let ((x, y, w, h), (bx, by, bw, bh)) = (line.rect, line.bounds);
        assert!(by >= 88 && x >= bx && y >= by && x + w <= bx + bw && y + h <= by + bh, "fuera del area de la pagina: {seen}");
    }
    let button = parse(lines[16]).unwrap();
    assert!(button.rect.1 >= 65, "{seen}");
}

/// Con una pregunta, una burbuja o un aviso del navegador a la vista no sale ninguna etiqueta de la
/// pagina, se quita la que hubiera, y ninguna etiqueta tapa lo que dibuja el navegador.
#[test]
fn nothing_the_browser_asks_or_warns_is_covered_by_a_label() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    // Contenido desde y = 88. `a`, bajo la pregunta; `b`, lejos de todo; `c`, junto a la barra de buscar (que va de x = 504 a la derecha): su etiqueta la taparia.
    let page = r#"<!doctype html><meta charset="utf-8"><title>listo</title>
<style>body { margin: 0 } .f { position: fixed; width: 200px; height: 40px; overflow: hidden }</style>
<div class="f" style="left: 10px; top: 10px" title="Caja uno">a</div>
<div class="f" style="left: 600px; top: 260px" title="Caja lejos">b</div>
<div class="f" style="left: 390px; top: 0" title="junto a la busqueda, y su texto llega debajo de ella">c</div>
<form style="position: fixed; left: 10px; top: 400px"><input name="u" autocomplete="username" value="u">
<input name="p" type="password" autocomplete="current-password" value="clave"></form>
<button style="position: fixed; left: 300px; top: 450px; width: 100px; height: 30px" onclick="document.documentElement.requestFullscreen()">f</button>"#;
    let port = server("127.0.0.1", page.to_string());
    let dir = std::env::temp_dir().join(format!("sillar-etiquetas-avisos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (a, far, under_find, tab) = ("mover 30 108", "mover 620 368", "mover 420 108", "mover 60 25");
    let note = "etiqueta vistas.txt";
    // `reloj` para el reloj de las etiquetas y lo adelanta mas que el reposo: asi lo que no debe
    // salir habria salido ya cuando se anota.
    let rest = "esperar 200\nreloj 600\nesperar 300";
    let script = [
        format!("navegar http://127.0.0.1:{port}/\nesperar_carga\nesperar_titulo listo 120\nesperar 500"),
        // 0: sin nada del navegador, sale.
        format!("{a}\n{rest}\nesperar_etiqueta Caja uno\n{note}"),
        // 1 y 2: llega una pregunta de permiso: se quita, y lejos de ella tampoco sale otra.
        "js Notification.requestPermission()\nesperar_permiso 120\nesperar 300".to_string(),
        format!("{note}\n{far}\n{rest}\n{note}"),
        // 3: el titulo de la pestana lo pone la pagina: tampoco tapa la pregunta.
        format!("js document.title = 'un titulo largo '.repeat(100)\nesperar 500\n{tab}\n{rest}\n{note}"),
        // 4: contestada, vuelven.
        format!("js document.title = 'listo'\nesperar_titulo listo 120\nclic_pregunta bloquear\n{far}\n{rest}\n{note}"),
        // 5 y 6: la burbuja de guardar la contrasena.
        "mover 500 500\nesperar_sin_etiqueta\njs document.forms[0].requestSubmit()\nesperar 1000\nesperar_carga\nesperar_titulo listo 120\ncontrasenas informe informe.txt"
            .to_string(),
        format!("{a}\n{rest}\n{note}\ncontrasenas burbuja ahora_no\n{far}\n{rest}\n{note}"),
        // 7 y 8: la barra de buscar: la que la taparia no sale; lo demas, como siempre.
        format!("tecla ctrl+f\nesperar 300\n{under_find}\n{rest}\n{note}"),
        format!("{a}\n{rest}\n{note}\ntecla escape"),
        // 9 y 10: el aviso de pantalla completa (en prueba la ventana no cambia de tamano) y, pasado, nada.
        "mover 500 500\nesperar_sin_etiqueta\nclic 350 553\nesperar 700".to_string(),
        format!("mover 620 280\n{rest}\n{note}\nreloj 60000\nesperar 300\nmover 640 280\n{rest}\n{note}"),
        "salir\n".to_string(),
    ]
    .join("\n");
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        scale: Some(1.0),
        lang: Some(s::Lang::Es),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let seen = std::fs::read_to_string(dir.join("vistas.txt")).unwrap_or_default();
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let offered = std::fs::read_to_string(dir.join("informe.txt")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}\n{seen}");
    assert!(offered.contains("burbuja guardar"), "sin burbuja no se prueba nada: {offered}\n{log}");
    let got: Vec<String> = seen.lines().map(|l| parse(l).map_or_else(|| l.to_string(), |p| p.text)).collect();
    let none = "sin_etiqueta";
    let expected = ["Caja uno", none, none, none, "Caja lejos", none, "Caja lejos", none, "Caja uno", none, "Caja lejos"];
    assert_eq!(got, expected, "{log}\n{seen}");
}
