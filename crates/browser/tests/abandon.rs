//! Dejar atras una pagina cuyo script no acaba, de extremo a extremo: el navegador entero con el
//! renderer real. Las tareas de estos renderers no tienen un tope que llegue, asi que un bucle solo
//! lo para `Abandon`: sin el, las esperas se agotan. Lo que no debe cortarse son bucles que acaban
//! solos pasado el plazo que tendrian, y que dicen que han acabado.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn engine_child_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::renderer::page::set_test_task_time(Duration::from_secs(3600));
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

/// La pagina que se cuelga: antes del bucle deja escrito y pedido lo que no se puede perder.
/// `k`: con que se cuelga; con `unload`, ademas lo anuncia al irse (y no entra en la cache). Al
/// volver a ella no se cuelga.
const STUCK: &str = r#"<!doctype html><title>cargando</title><script>
const q = new URLSearchParams(location.search), k = q.get('k');
const log = what => navigator.sendBeacon('/log?' + what + '-' + k);
// La que ha de poder guardarse para volver no pide nada: con algo en curso no se guardaria.
const quiet = k === 'atras';
if (!quiet) addEventListener('pagehide', () => log('pagehide'));
addEventListener('pageshow', e => { if (e.persisted) document.title = 'guardada'; });
if (q.has('unload')) addEventListener('unload', () => log('unload'));
function loop() {
  localStorage.setItem('guardado', 'si');
  if (!quiet) { log('baliza'); fetch('/log?keepalive-' + k, { keepalive: true }); }
  sessionStorage.setItem('s', 'colgada');
  if (k === 'wasm') {
    const code = [0,97,115,109,1,0,0,0, 1,4,1,96,0,0, 3,2,1,0, 7,5,1,1,102,0,0, 10,9,1,7,0,3,64,12,0,11,11];
    new WebAssembly.Instance(new WebAssembly.Module(new Uint8Array(code))).exports.f();
  }
  if (k === 'xhr') for (;;) { try { const x = new XMLHttpRequest(); x.open('GET', '/lenta', false); x.send(); } catch (e) {} }
  for (;;) { try { for (;;) {} } catch (e) {} }
}
if (sessionStorage.getItem('vuelta')) document.title = 'nueva';
else if (k === 'clic') { onclick = loop; document.title = 'listo'; }
else { sessionStorage.setItem('vuelta', '1'); if (k === 'marco') parent.postMessage('colgando', '*'); setTimeout(loop, 0); }
</script>"#;

/// Gira `ms` y dice que ha acabado.
const SPIN: &str = "const spin = ms => { const t = Date.now(); while (Date.now() - t < ms) {} };";

struct Sites {
    a: u16,
    b: u16,
}

/// Dos sitios (127.0.0.1 y 127.0.0.2) con un registro comun de lo que llega a `/log`.
fn sites() -> Sites {
    let log = Arc::new(Mutex::new(Vec::new()));
    let la = TcpListener::bind("127.0.0.1:0").unwrap();
    let lb = TcpListener::bind("127.0.0.2:0").unwrap();
    let (a, b) = (la.local_addr().unwrap().port(), lb.local_addr().unwrap().port());
    for l in [la, lb] {
        let log = log.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let log = log.clone();
                std::thread::spawn(move || serve(&mut s, b, &log));
            }
        });
    }
    Sites { a, b }
}

fn read_request(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match s.read(&mut b) {
            Ok(1) if buf.len() < 65536 => buf.push(b[0]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let len = head
        .lines()
        .find_map(|l| l.split_once(':').filter(|(n, _)| n.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok()));
    if let Some(n) = len {
        let mut body = vec![0u8; n.min(1 << 20)];
        s.read_exact(&mut body).ok()?;
    }
    Some(head)
}

fn serve(s: &mut TcpStream, b: u16, log: &Mutex<Vec<String>>) {
    while let Some(head) = read_request(s) {
        let path = head.split(' ').nth(1).unwrap_or("/").to_string();
        let (route, query) = path.split_once('?').unwrap_or((&path, ""));
        // La respuesta llega con la pagina que la pidio ya dentro de su bucle.
        if query.starts_with("tarde") {
            std::thread::sleep(Duration::from_secs(1));
        }
        let body = match route {
            "/log" => {
                log.lock().unwrap().push(query.to_string());
                String::new()
            }
            "/hay" => {
                let log = log.lock().unwrap();
                if query.split(',').filter(|w| !w.is_empty()).all(|w| log.iter().any(|l| l == w)) { "1".into() } else { "0".into() }
            }
            "/colgada" => STUCK.into(),
            // Espera a que llegue lo de `esperar` y lo dice en el titulo, con lo que quedo escrito.
            "/despues" => "<!doctype html><title>cargando</title><script>(async () => { const want = new URLSearchParams(location.search).get('esperar');
                while (await (await fetch('/hay?' + want)).text() !== '1') await new Promise(r => setTimeout(r, 20));
                document.title = 'hecho ' + localStorage.getItem('guardado'); })();</script>"
                .into(),
            "/vacio" => String::new(),
            // Responde tarde.
            "/lenta" => {
                std::thread::sleep(Duration::from_secs(1));
                String::new()
            }
            // Pide irse a otra pagina y, con la peticion ya fuera, sigue un rato mas que el plazo
            // que tendria si la hubiera pedido el usuario.
            "/sigue" => {
                let to = if query == "otro" { format!("http://127.0.0.2:{b}") } else { String::new() };
                format!(
                    "<!doctype html><title>cargando</title><script>{SPIN} setTimeout(() => {{ location.href = '{to}/despues?tarde&esperar=acabo-sigue';
                     setTimeout(() => {{ spin(7000); navigator.sendBeacon('/log?acabo-sigue'); }}, 100); }}, 0);</script>"
                )
            }
            // Un boton que abre una ventana de otro sitio y la cierra cuando su script ya esta en marcha.
            "/abre" => format!(
                "<!doctype html><title>listo</title><button style='position:fixed;left:0;top:0;width:800px;height:500px'>abrir</button><script>
                 onclick = async () => {{ const w = window.open('http://127.0.0.2:{b}/cierra');
                 while (await (await fetch('/hay?pedido')).text() !== '1') await new Promise(r => setTimeout(r, 10));
                 w.close(); location.href = '/despues?esperar=acabo-cierra,unload-cierra'; }};</script>"
            ),
            // Sigue mas que el plazo de un cierre del usuario y despues no acaba.
            "/cierra" => format!(
                "<!doctype html><script>{SPIN} addEventListener('unload', () => navigator.sendBeacon('/log?unload-cierra'));
                 const x = new XMLHttpRequest(); x.open('GET', '/pide', false); try {{ x.send(); }} catch (e) {{}}
                 spin(2500); navigator.sendBeacon('/log?acabo-cierra'); for (;;) {{}}</script>"
            ),
            // Una tarea que acaba dentro del plazo de quien se va, y un `pagehide` de 2 s: entre los
            // dos pasan de el.
            "/dos" => format!(
                "<!doctype html><title>cargando</title><script>{SPIN} addEventListener('pagehide', () => {{ spin(2000); navigator.sendBeacon('/log?pagehide-dos'); }});
                 setTimeout(() => {{ sessionStorage.setItem('s', 'colgada'); spin(4000); }}, 0);</script>"
            ),
            // Quita un marco de otro sitio cuando su script esta a media espera, y le queda por
            // debajo del plazo.
            "/quita_corto" => format!(
                "<!doctype html><title>cargando</title><iframe src='http://127.0.0.2:{b}/marco_corto'></iframe><script>(async () => {{
                 while (await (await fetch('/hay?pedido')).text() !== '1') await new Promise(r => setTimeout(r, 10));
                 document.querySelector('iframe').remove(); location.href = '/despues?esperar=adios-entero'; }})();</script>"
            ),
            // Al despedirse dice si su script llego al final.
            "/marco_corto" => format!(
                "<!doctype html><script>{SPIN} let done = false; addEventListener('pagehide', () => navigator.sendBeacon('/log?adios-' + (done ? 'entero' : 'cortado')));
                 setTimeout(() => {{ const x = new XMLHttpRequest(); x.open('GET', '/pide', false); try {{ x.send(); }} catch (e) {{}} spin(300); done = true; }}, 0);</script>"
            ),
            // Se apunta que ha llegado y responde despues.
            "/pide" => {
                log.lock().unwrap().push("pedido".into());
                std::thread::sleep(Duration::from_millis(300));
                String::new()
            }
            // Una tarea larga de una pestana que no se cierra.
            "/larga" => format!(
                "<!doctype html><title>cargando</title><script>{SPIN} setTimeout(() => {{ sessionStorage.setItem('s', 'colgada'); spin(4000); document.title = 'sigue'; }}, 0);</script>"
            ),
            // Quita un marco de su origen (comparten runtime) y sigue.
            "/quita" => format!(
                "<!doctype html><title>cargando</title><iframe src='/vacio'></iframe><script>{SPIN} onload = () => {{ document.querySelector('iframe').remove();
                 setTimeout(() => {{ spin(3000); document.title = 'sigue'; }}, 0); }};</script>"
            ),
            // Quita el marco de otro sitio que se ha colgado, y espera a que se despida.
            "/quita_colgado" => format!(
                "<!doctype html><title>cargando</title><iframe src='http://127.0.0.2:{b}/colgada?k=marco&unload'></iframe><script>
                 onmessage = () => setTimeout(() => {{ document.querySelector('iframe').remove(); location.href = '/despues?esperar=unload-marco'; }}, 500);</script>"
            ),
            _ => String::new(),
        };
        let body = if route == "/colgada" && query.contains("marcos") { body.replace("<script>", "<iframe src='/vacio'></iframe><script>") } else { body };
        // Sin `no-store`: con el, ninguna pagina se guardaria para volver.
        let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        if s.write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

/// Ejecuta el guion en un perfil nuevo y devuelve los titulos que anoto. Las esperas del guion son
/// topes contra cuelgues: ninguna decide nada por cuanto tarde.
fn run(name: &str, script: &str) -> Vec<String> {
    let dir = std::env::temp_dir().join(format!("sillar-abandono-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), format!("{script}titulo titulos.txt\nsalir\n")).unwrap();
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
    let titles = std::fs::read_to_string(dir.join("titulos.txt")).unwrap_or_default().lines().map(str::to_string).collect();
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(code, 0, "{log}");
    titles
}

/// Cierra la pestana que esta a la vista, abriendo antes otra para que quede alguna.
const CLOSE: &str = "tecla ctrl+t\ntecla ctrl+1\ntecla ctrl+w\n";

/// El bucle se traga todo lo que puede y el marco comparte su runtime: se cortan al cerrar la
/// pestana, corren sus oyentes de salida y llega lo que ya habia mandado.
#[test]
fn closing_a_tab_cuts_its_script_and_keeps_what_it_sent() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/colgada?k=catch&unload&marcos\nesperar_almacen colgada 120\n{CLOSE}\
         navegar http://127.0.0.1:{a}/despues?esperar=baliza-catch,keepalive-catch,pagehide-catch,unload-catch\nesperar_titulo hecho 120\n"
    );
    assert_eq!(run("cierre", &script), ["hecho si"]);
}

/// Como pasa de verdad: se cuelga al pulsar en ella. Con la pulsacion, al cerrar se le pregunta
/// antes por lo escrito en sus formularios, y no contesta: eso tampoco retiene el cierre.
#[test]
fn closing_a_tab_that_hung_on_a_click_cuts_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/colgada?k=clic&unload\nesperar_titulo listo 120\nclic 200 300\nesperar_almacen colgada 120\n{CLOSE}\
         navegar http://127.0.0.1:{a}/despues?esperar=baliza-clic,pagehide-clic,unload-clic\nesperar_titulo hecho 120\n"
    );
    assert_eq!(run("clic", &script), ["hecho si"]);
}

/// El usuario se va a otra pagina del sitio (mismo renderer): se corta, y lo que quedo a medias no
/// se guarda para volver, aunque nada mas lo impida: al ir atras se carga de nuevo.
#[test]
fn leaving_cuts_the_script_and_going_back_loads_the_page_again() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/colgada?k=atras\nesperar_almacen colgada 120\n\
         navegar http://127.0.0.1:{a}/despues?esperar=\nesperar_titulo hecho 120\n\
         orden volver\nesperar_titulo nueva 120\n"
    );
    assert_eq!(run("atras", &script), ["nueva"]);
}

#[test]
fn reloading_cuts_the_script() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!("navegar http://127.0.0.1:{a}/colgada?k=recarga&unload\nesperar_almacen colgada 120\norden recargar\nesperar_titulo nueva 120\n");
    assert_eq!(run("recarga", &script), ["nueva"]);
}

/// Hacia otro sitio (otro proceso), con el bucle dentro de WebAssembly: el renderer que se deja
/// sigue hasta despedirse.
#[test]
fn leaving_for_another_site_cuts_a_loop_inside_wasm() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let (a, b) = (s.a, s.b);
    let script = format!(
        "navegar http://127.0.0.1:{a}/colgada?k=wasm&unload\nesperar_almacen colgada 120\n\
         navegar http://127.0.0.2:{b}/despues?esperar=baliza-wasm,pagehide-wasm,unload-wasm\nesperar_titulo hecho 120\n"
    );
    assert_eq!(run("wasm", &script), ["hecho null"]);
}

/// Un bucle de peticiones sincronas, que pasa casi todo el tiempo esperando, se corta igual.
#[test]
fn leaving_cuts_a_loop_of_synchronous_requests() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/colgada?k=xhr\nesperar_almacen colgada 120\n\
         navegar http://127.0.0.1:{a}/despues?esperar=pagehide-xhr\nesperar_titulo hecho 60\n"
    );
    assert_eq!(run("xhr", &script), ["hecho si"]);
}

/// La navegacion que pide la propia pagina no corta nada, ni a otro sitio (la pagina se cierra) ni
/// dentro del suyo (se congela): puede estar guardando despues de pedirla.
#[test]
fn a_navigation_the_page_asks_for_does_not_cut_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    for (name, query) in [("sigue-otro", "otro"), ("sigue-mismo", "")] {
        let script = format!("navegar http://127.0.0.1:{a}/sigue?{query}\nesperar_titulo hecho 120\n");
        assert_eq!(run(name, &script).len(), 1, "{name}");
    }
}

/// Lo que cierra un script (`close()`) puede estar acabando lo que hacia: tiene el plazo de quien
/// se va, no el de un cierre del usuario, y pasado ese se corta.
#[test]
fn a_window_closed_by_script_has_time_to_finish_but_not_forever() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!("navegar http://127.0.0.1:{a}/abre\nesperar_titulo listo 120\nclic 200 300\nesperar_titulo hecho 120\n");
    assert_eq!(run("guion", &script), ["hecho null"]);
}

/// Solo se corta lo que corria al saber que se va: si acaba a tiempo, sus oyentes de salida corren
/// con su tope de siempre aunque para entonces haya pasado el plazo. Aqui un `pagehide` de 2 s de
/// una pagina sana que se deja.
#[test]
fn a_two_second_pagehide_of_a_healthy_page_that_is_left_finishes() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/dos\nesperar_almacen colgada 120\n\
         navegar http://127.0.0.1:{a}/despues?esperar=pagehide-dos\nesperar_titulo hecho 120\n"
    );
    assert_eq!(run("dos", &script), ["hecho null"]);
}

/// Cerrar una pestana no corta lo que corre en otra del mismo proceso.
#[test]
fn closing_a_tab_leaves_the_others_running() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    let script = format!(
        "navegar http://127.0.0.1:{a}/vacio\nesperar_carga\ntecla ctrl+t\nnavegar http://127.0.0.1:{a}/larga\nesperar_almacen colgada 120\n\
         tecla ctrl+1\ntecla ctrl+w\nesperar_titulo sigue 120\n"
    );
    assert_eq!(run("otra", &script), ["sigue"]);
}

/// El marco que se quita comparte runtime con quien lo quita, que se queda: no se le corta. El de
/// otro sitio que se colgo si se corta, y se despide. El que acaba a tiempo llega al final de su
/// script aunque ya no este.
#[test]
fn removing_a_frame_cuts_only_the_frame() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let a = s.a;
    assert_eq!(run("quita", &format!("navegar http://127.0.0.1:{a}/quita\nesperar_titulo sigue 120\n")), ["sigue"]);
    assert_eq!(run("quita-colgado", &format!("navegar http://127.0.0.1:{a}/quita_colgado\nesperar_titulo hecho 120\n")), ["hecho null"]);
    assert_eq!(run("quita-corto", &format!("navegar http://127.0.0.1:{a}/quita_corto\nesperar_titulo hecho 120\n")), ["hecho null"]);
}
