//! Las cabeceras `Sec-Fetch-*` de lo que se pide: `location.reload()` no es un gesto del usuario y
//! un `<audio>` no pide como un `<video>`. Con el navegador entero; servidor solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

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

/// La cabecera de una peticion.
fn read(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn header<'a>(head: &'a str, name: &str) -> &'a str {
    head.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or("-", |(_, v)| v.trim())
}

/// El servidor apunta el `Sec-Fetch-Dest` de cada ruta, para `/seen`.
fn server() -> u16 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let seen: Arc<Mutex<std::collections::BTreeMap<String, String>>> = Arc::default();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let seen = seen.clone();
            std::thread::spawn(move || {
                while let Some(head) = read(&mut s) {
                    let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                    let (ty, body) = match path.as_str() {
                        "/reload" => ("text/html", RELOAD.replace("{user}", header(&head, "sec-fetch-user"))),
                        "/media" => ("text/html", MEDIA.to_string()),
                        "/seen" => ("text/plain", seen.lock().unwrap().iter().map(|(p, d)| format!("{p}={d}")).collect::<Vec<_>>().join(" ")),
                        "/sound" | "/film" => {
                            seen.lock().unwrap().insert(path.clone(), header(&head, "sec-fetch-dest").to_string());
                            ("application/octet-stream", "nada".to_string())
                        }
                        _ => ("text/plain", String::new()),
                    };
                    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: {ty}\r\nCache-Control: no-store\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

const RELOAD: &str = r#"<script>
if (!sessionStorage.first) { sessionStorage.first = '{user}'; location.reload(); }
else document.title = 'reload;' + sessionStorage.first + ';{user}';
</script>"#;

const MEDIA: &str = r#"<audio src=/sound preload=auto></audio><video src=/film preload=auto></video><script>
const wait = async () => {
  const seen = await (await fetch('/seen')).text();
  if (seen.split(' ').length < 2) return setTimeout(wait, 50);
  document.title = 'media;' + seen;
};
wait();
</script>"#;

fn folder() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sillar-fetch-metadata-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_page_reload_is_not_a_gesture_and_audio_asks_as_audio() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server();
    let visit = |path: &str, title: &str| format!("navegar http://127.0.0.1:{port}{path}\nesperar_titulo {title} 120\ntitulo titulos.txt\n");
    let script = [visit("/reload", "reload"), visit("/media", "media"), "salir\n".into()].concat();
    let dir = folder();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec!["sillar://ajustes/".into()],
        ..Options::default()
    };
    let code = sillar::app::run(opts, std::time::Instant::now());
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let (titles, log) = (read("titulos.txt"), read("prueba.log"));
    assert_eq!(code, 0, "{log}");
    let _ = std::fs::remove_dir_all(&dir);
    // La primera visita la pide el usuario; la recarga, la pagina.
    assert_eq!(titles.lines().collect::<Vec<_>>(), ["reload;?1;-", "media;/film=video /sound=audio"], "{log}");
}
