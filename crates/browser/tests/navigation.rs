//! Historial y Navigation API de extremo a extremo con el navegador entero y dos sitios
//! (127.0.0.1 y 127.0.0.2): que ve cada documento tras redirecciones y reemplazos a otro origen
//! y al volver de la cache de ida y vuelta, el boton de atras contra una pagina que cancela
//! `navigate`, los estados al volver a un documento, marcos aislados (origen opaco) y una
//! ventana de incognito. Todo se espera por llegada (titulos), no por plazos.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;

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

fn read_request(s: &mut TcpStream) -> Option<String> {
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

/// `r(tag)` deja en el titulo `tag`, las entradas que ve el documento, la actual y
/// `history.length`.
const PAGE: &str = "<!doctype html><title>cargando</title><body><div style='height:600px'>pagina</div><script>
const here = () => location.pathname + location.search + location.hash;
const path = u => { const p = new URL(u); return p.pathname + p.search + p.hash; };
function r(tag) {
  const c = navigation.currentEntry;
  document.title = tag + '_' + navigation.entries().map(e => path(e.url)).join(',') + ' @' + (c ? c.index : -1) + ' n' + history.length;
}
onload = () => document.title = 'listo_' + here();
onpageshow = e => { if (e.persisted) document.title = 'vuelta_' + here(); };
onpopstate = () => document.title = 'pop_' + here();
</script>";

/// Cancela todo recorrido que se le deje, y anota si podia.
const TRAP: &str = "<!doctype html><title>cargando</title><body style='margin:0'><div style='height:400px'>trampa</div><script>
let n = 0;
onclick = () => { history.pushState(null, '', '#one'); document.title = 'clic_' + ++n; };
navigation.onnavigate = e => {
  if (e.navigationType !== 'traverse') return;
  e.preventDefault();
  document.title = 'visto_' + e.cancelable + '_' + e.userInitiated + '_' + ++n;
};
onload = () => document.title = 'listo_trampa';
</script>";

/// Lo que ve un marco: entradas, si no hay actual y si puede volver.
const INNER: &str = "<!doctype html><script>
history.pushState(null, '', '#dentro');
parent.postMessage(window.name + ':' + navigation.entries().length + ':' + (navigation.currentEntry === null) + ':' + navigation.canGoBack, '*');
</script>";

const FRAMES: &str = "<!doctype html><title>cargando</title><script>
const seen = [];
onmessage = e => { seen.push(e.data); if (seen.length === 2) document.title = 'marcos ' + seen.sort().join(' '); };
</script><iframe name=aislado sandbox='allow-scripts' src='/inner'></iframe><iframe name=propio src='/inner'></iframe>";

/// Una pagina controlada que dice en su titulo lo que le cuenta su worker (y, si es un marco, a
/// la de arriba), con si su referente es el worker.
const CLIENT: &str = "<!doctype html><title>cargando</title><script>
let told = false;
const say = t => { document.title = t; parent !== window && parent.postMessage(t, '*'); };
const ask = what => navigator.serviceWorker.controller.postMessage(what);
navigator.serviceWorker.onmessage = e => { told = true; say(location.pathname + '|' + e.data + '|' + document.referrer.endsWith('/sw.js')); };
(async () => {
  await navigator.serviceWorker.register('/sw.js');
  if (!navigator.serviceWorker.controller) await new Promise(r => navigator.serviceWorker.oncontrollerchange = r);
  if (!told) say('mandada' + location.pathname);
})();
</script>";

const HOLDER: &str = "<!doctype html><title>cargando</title><script>
const ask = what => navigator.serviceWorker.controller.postMessage(what);
onmessage = e => document.title = 'marco_' + e.data;
navigator.serviceWorker.onmessage = onmessage;
</script><iframe src='/marco'></iframe>";

/// `[url, de, a_mi]`: navega a `url` a quien lo pide, o al cliente cuya URL acaba en `de`; lo que
/// salga se le cuenta a ese o, con `a_mi`, a quien lo pidio.
const NAVIGATOR: &str = "let last = 'nada';
onactivate = e => e.waitUntil(clients.claim());
onmessage = e => e.waitUntil((async () => {
  const [url, of, back] = e.data;
  if (url === 'que') return e.source.postMessage(last);
  const c = of ? (await clients.matchAll()).find(x => x.url.endsWith(of)) : e.source;
  let to = c;
  try {
    const r = await c.navigate(url);
    if (r) to = r;
    last = r ? 'ok:' + new URL(r.url).pathname + ':' + (r.id === c.id) + ':' + r.frameType : 'null';
  } catch (err) { last = err.name; }
  (back ? e.source : to).postMessage(last);
})());";

static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `/lenta` no se contesta hasta que alguien pide `/suelta`.
static RELEASED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn serve(mut s: TcpStream, ports: (u16, u16)) {
    while let Some(head) = read_request(&mut s) {
        let target = head.split(' ').nth(1).unwrap_or("/").to_string();
        let (route, query) = target.split_once('?').unwrap_or((&target, ""));
        let (mut status, mut extra) = ("200 OK", String::new());
        let kind = if route == "/sw.js" { "text/javascript" } else { "text/html; charset=utf-8" };
        let body = match route {
            "/p" => PAGE,
            "/lenta" => {
                while !RELEASED.load(std::sync::atomic::Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                PAGE
            }
            // No se contesta nunca; `/pedida` espera a que alguien la pida.
            "/colgada" => {
                ASKED.store(true, std::sync::atomic::Ordering::Release);
                std::thread::sleep(std::time::Duration::from_secs(600));
                return;
            }
            "/pedida" => {
                while !ASKED.load(std::sync::atomic::Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                ""
            }
            "/suelta" => {
                RELEASED.store(true, std::sync::atomic::Ordering::Release);
                ""
            }
            "/trampa" => TRAP,
            "/inner" => INNER,
            "/frames" => FRAMES,
            "/sw.js" => NAVIGATOR,
            "/cn" | "/dos" | "/marco" | "/marco2" => CLIENT,
            "/cnf" => HOLDER,
            "/nada" => {
                status = "204 No Content";
                ""
            }
            // `/redir?b/<ruta>`: a la ruta en el otro sitio.
            "/redir" => {
                status = "302 Found";
                extra = format!("Location: http://127.0.0.2:{}/{query}\r\n", ports.1);
                ""
            }
            _ => "",
        };
        if query.contains("nostore") {
            extra.push_str("Cache-Control: no-store\r\n");
        }
        let out = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len());
        if s.write_all(out.as_bytes()).is_err() {
            return;
        }
    }
}

/// Los dos sitios; devuelve sus origenes.
fn sites() -> (String, String) {
    let a = TcpListener::bind("127.0.0.1:0").unwrap();
    let b = TcpListener::bind("127.0.0.2:0").unwrap();
    let ports = (a.local_addr().unwrap().port(), b.local_addr().unwrap().port());
    for l in [a, b] {
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                std::thread::spawn(move || serve(s, ports));
            }
        });
    }
    (format!("http://127.0.0.1:{}", ports.0), format!("http://127.0.0.2:{}", ports.1))
}

/// Ejecuta el guion en un perfil nuevo; devuelve las lineas que anoto en `res.txt`. Si `name`
/// empieza por `sw-`, con service workers, que para las webs siguen apagados.
fn run(name: &str, script: &str) -> Vec<String> {
    let dir: PathBuf = std::env::temp_dir().join(format!("sillar-historial-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        service_workers: name.starts_with("sw-"),
        urls: vec!["sillar://ajustes/".into()],
        ..Options::default()
    };
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
    let out = std::fs::read_to_string(dir.join("res.txt")).unwrap_or_default().lines().map(str::to_string).collect();
    let _ = std::fs::remove_dir_all(&dir);
    out
}

/// Las lineas del guion: cada paso espera su titulo.
#[derive(Default)]
struct Script(String);

impl Script {
    fn line(&mut self, l: impl AsRef<str>) -> &mut Script {
        self.0.push_str(l.as_ref());
        self.0.push('\n');
        self
    }
    /// `title`: el principio del titulo, sin espacios (la orden tomaria lo que les sigue como
    /// el plazo).
    fn wait(&mut self, title: &str) -> &mut Script {
        assert!(!title.contains(' '), "{title}");
        self.line(format!("esperar_titulo {title} 120"))
    }
    fn go(&mut self, url: &str, title: &str) -> &mut Script {
        self.line(format!("navegar {url}")).wait(title)
    }
    fn js(&mut self, code: &str, title: &str) -> &mut Script {
        self.line(format!("js {code}")).wait(title)
    }
    /// `r(tag)` en la pagina y su titulo a `res.txt`.
    fn report(&mut self, tag: &str) -> &mut Script {
        self.js(&format!("r('{tag}')"), &format!("{tag}_")).line("titulo res.txt")
    }
}

/// Una pagina solo ve las entradas contiguas de su origen: una redireccion y un reemplazo a otro
/// origen cortan el tramo, tambien al volver por la cache de ida y vuelta.
#[test]
fn each_document_sees_only_its_contiguous_origin() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, b) = sites();
    let mut s = Script::default();
    // Cada espera distingue su pagina.
    s.go(&format!("{a}/p?1"), "listo_/p?1").go(&format!("{a}/p?2"), "listo_/p?2").report("a");
    s.go(&format!("{a}/redir?p?3"), "listo_/p?3").report("b");
    s.go(&format!("{a}/p?4"), "listo_/p?4").report("c");
    // La vuelta solo sale de la cache con las dos paginas ya congeladas (lo confirma su renderer).
    s.line("esperar_cache 2");
    s.line("orden volver").wait("vuelta_/p?3").report("d");
    s.line("orden volver").wait("vuelta_/p?2").report("e");
    s.js(&format!("location.replace('{b}/p?5')"), "listo_/p?5").report("f");
    // La pagina de `p?1` ya salio de la cache (quedan dos por pestana): se carga de nuevo.
    s.line("orden volver").wait("listo_/p?1").report("g");
    s.line("salir");
    assert_eq!(
        run("origen", &s.0),
        ["a_/p?1,/p?2 @1 n3", "b_/p?3 @0 n4", "c_/p?4 @0 n5", "d_/p?3 @0 n5", "e_/p?1,/p?2 @1 n5", "f_/p?5,/p?3 @0 n5", "g_/p?1 @0 n5",]
    );
}

/// Atras contra una pagina que cancela todo: con un gesto suyo solo una vez, y la siguiente
/// pulsacion la saca de alli. Sin gesto, sus entradas ni se pisan: atras y adelante las saltan.
#[test]
fn a_page_cannot_trap_the_back_button() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, _) = sites();
    let mut s = Script::default();
    s.go(&format!("{a}/p?inicio"), "listo_/p?inicio").go(&format!("{a}/trampa"), "listo_trampa");
    s.line("esperar_cache 1");
    // Con un clic suyo, cancela una vez y se queda; la segunda pulsacion ya no.
    s.line("clic 450 200").wait("clic_1");
    s.line("orden volver").wait("visto_true_true_2").line("titulo res.txt");
    s.js("document.title = 'sigue_' + location.hash + ' ' + n", "sigue").line("titulo res.txt");
    s.line("orden volver").wait("visto_false_true_3").line("titulo res.txt");
    s.js("document.title = 'fuera_' + (location.hash || '-')", "fuera").line("titulo res.txt");
    // Otro gesto, otra oportunidad; y de ahi a otro documento no hay quien lo pare.
    s.line("clic 450 200").wait("clic_4");
    s.line("orden volver").wait("visto_true_true_5");
    s.line("orden volver").wait("visto_false_true_6");
    s.line("orden volver").wait("vuelta_/p?inicio").line("titulo res.txt");
    // Sin gesto, atras salta todo lo que la pagina anadio y el documento entero.
    s.go(&format!("{a}/trampa?sola"), "listo_trampa");
    s.line("esperar_cache 1");
    s.js("history.pushState(null, '', '#solo'); history.pushState(null, '', '#mas'); document.title = 'puestas'", "puestas");
    s.line("orden volver").wait("vuelta_/p?inicio").line("titulo res.txt");
    // Y adelante tampoco se para en lo saltado: va a la ultima, que no se dejo con otra entrada.
    s.line("esperar_cache 1");
    s.line("orden avanzar").js("document.title = 'en_' + location.search + location.hash", "en_").line("titulo res.txt");
    s.line("salir");
    assert_eq!(
        run("trampa", &s.0),
        ["visto_true_true_2", "sigue_#one 2", "visto_false_true_3", "fuera_-", "vuelta_/p?inicio", "vuelta_/p?inicio", "en_?sola#mas"]
    );
}

/// `precommitHandler` en un recorrido: el documento no cambia hasta que cumple y, si falla, la
/// pestana vuelve donde estaba. Y al irse a otro documento desde la interfaz, `navigate` sin
/// poder impedirlo, con la entrada de destino.
#[test]
fn deferred_traversals_and_leaving_for_another_document() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, _) = sites();
    let mut s = Script::default();
    // Ninguna de las dos se cachea: asi la que vuelve usa la misma pagina, con su `sessionStorage`.
    s.go(&format!("{a}/p?antes&nostore"), "listo_/p?antes");
    s.js("navigation.updateCurrentEntry({state: 'dato'}); document.title = 'puesto'", "puesto");
    s.go(&format!("{a}/p?pre&nostore"), "listo_/p?pre");
    s.js(
        "let n = 0; onclick = () => { if (!location.hash) history.pushState(null, '', '#uno'); document.title = 'clic_' + ++n; }; document.title = 'armado'",
        "armado",
    );
    s.line("clic 450 200").wait("clic_1");
    s.js(
        "navigation.onnavigate = e => e.intercept({precommitHandler: () => new Promise((ok, no) => { window.ok = ok; window.no = no; document.title = 'antes_' + location.hash; })}); navigation.onnavigateerror = () => document.title = 'rechazado_' + location.hash; document.title = 'listos'",
        "listos",
    );
    s.line("orden volver").wait("antes_#uno").line("titulo res.txt");
    s.js("no(new Error('no'))", "rechazado_").line("titulo res.txt");
    // La pestana volvio a `#uno`: con otro gesto, atras pide lo mismo otra vez.
    s.line("clic 450 200").wait("clic_2");
    s.line("orden volver").wait("antes_#uno").line("titulo res.txt");
    s.js("ok()", "pop_").report("hecho");
    // A otro documento.
    s.js(
        "navigation.onnavigate = e => sessionStorage.n = [e.navigationType, e.cancelable, e.canIntercept, e.userInitiated, e.destination.sameDocument, path(e.destination.url), e.destination.index, e.destination.getState()].join(); document.title = 'oye'",
        "oye",
    );
    s.line("orden volver").wait("listo_/p?antes");
    s.js("document.title = 'dato_' + sessionStorage.n", "dato_").line("titulo res.txt");
    s.line("salir");
    assert_eq!(
        run("aplazado", &s.0),
        [
            "antes_#uno",
            "rechazado_#uno",
            "antes_#uno",
            "hecho_/p?antes&nostore,/p?pre&nostore,/p?pre&nostore#uno @1 n4",
            "dato_traverse,false,false,true,false,/p?antes&nostore,0,dato",
        ]
    );
}

/// Los estados vuelven con su entrada a un documento que se carga de nuevo, `navigate` a otro
/// documento lleva el suyo, y los recorridos de la pagina (`navigation.back`, `traverseTo`)
/// llegan al navegador.
#[test]
fn state_survives_a_reload_of_the_entry_and_traversals_from_the_page_work() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, _) = sites();
    let mut s = Script::default();
    s.go(&format!("{a}/p?s&nostore"), "listo_/p?s");
    // Con un gesto, para que atras no se salte la entrada que la pagina va a dejar.
    s.line("clic 450 200");
    // `replaceState` borra el estado de la Navigation API: se pone despues.
    s.js("history.replaceState('dos', ''); navigation.updateCurrentEntry({state: 'uno'}); document.title = 'puesto'", "puesto");
    s.js("navigation.navigate('/p?t&nostore', {state: 'viaja'})", "listo_/p?t");
    s.js(
        "document.title = 't_' + navigation.currentEntry.getState() + ' ' + navigation.activation.navigationType + ' ' + path(navigation.activation.from.url)",
        "t_",
    )
    .line("titulo res.txt");
    s.line("orden volver").wait("listo_/p?s");
    s.js("document.title = 's_' + navigation.currentEntry.getState() + ' ' + history.state + ' ' + navigation.canGoForward", "s_").line("titulo res.txt");
    // Dentro del documento: la pagina va y viene, interceptando.
    s.js("history.pushState(3, '', '#x'); document.title = 'x'", "x");
    s.js(
        "onpopstate = null; navigation.onnavigate = e => { if (e.navigationType === 'traverse') e.intercept({handler() { document.title = 'atras ' + here() + ' ' + e.userInitiated; }}); }; navigation.back()",
        "atras",
    )
    .line("titulo res.txt");
    s.js("onpopstate = () => document.title = 'pop_' + here(); navigation.onnavigate = null; navigation.traverseTo(navigation.entries()[navigation.currentEntry.index + 1].key)", "pop_").line("titulo res.txt");
    // A otro documento desde la pagina.
    s.go(&format!("{a}/p?u&nostore"), "listo_/p?u");
    s.js("navigation.traverseTo(navigation.entries()[0].key)", "listo_/p?s").report("fin");
    s.line("salir");
    let got = run("estado", &s.0);
    assert_eq!(got[..3], ["t_viaja push /p?s&nostore", "s_uno dos true", "atras /p?s&nostore false"]);
    assert_eq!(got[3], "pop_/p?s&nostore#x");
    assert_eq!(got[4], "fin_/p?s&nostore,/p?s&nostore#x,/p?u&nostore @0 n4");
}

/// La primera carga de una pestana ya tiene su `activation`; ir a un fragmento dispara
/// `popstate`; atras y adelante desde la interfaz se pueden interceptar (con `popstate` y sin
/// `hashchange`, como en Chrome); y cada entrada conserva el titulo que se le puso.
#[test]
fn first_load_hash_changes_and_intercepted_traversals() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, _) = sites();
    let mut s = Script::default();
    s.go(&format!("{a}/p?1"), "listo_/p?1");
    s.js("const v = navigation.activation; document.title = 'act_' + (v && v.navigationType) + '_' + (v && v.from) + '_' + (v && v.entry === navigation.currentEntry)", "act_")
        .line("titulo res.txt");
    // Cada entrada que anade la pagina, con un gesto en ella: sin el, atras la saltaria.
    s.line("clic 450 200");
    s.js("location.hash = 'h'", "pop_/p?1#h").line("titulo res.txt");
    s.js(
        "window.seen = []; navigation.onnavigate = e => e.intercept({handler() { seen.push('manejo_' + e.navigationType); }}); onhashchange = () => seen.push('hc'); onpopstate = () => { seen.push('pop'); document.title = 'vino' + navigation.currentEntry.index + '_' + seen.sort().join('_') + '_' + here(); seen = []; }; document.title = 'puesto'",
        "puesto",
    );
    s.line("orden volver").wait("vino0_").line("titulo res.txt");
    s.line("orden avanzar").wait("vino1_").line("titulo res.txt");
    s.line("clic 450 200");
    s.js("navigation.onnavigate = onpopstate = onhashchange = null; document.title = 'uno'; history.pushState(null, '', '#2'); document.title = 'dos'", "dos");
    s.line("orden volver").wait("uno").line("titulo res.txt");
    s.line("salir");
    assert_eq!(run("primera", &s.0), ["act_push_null_true", "pop_/p?1#h", "vino0_manejo_traverse_pop_/p?1", "vino1_manejo_traverse_pop_/p?1#h", "uno"]);
}

/// Un marco aislado (origen opaco) no ve entradas; uno del mismo origen ve solo las suyas. En
/// incognito funciona igual.
#[test]
fn sandboxed_frames_and_incognito() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, _) = sites();
    let mut s = Script::default();
    s.go(&format!("{a}/frames"), "marcos").line("titulo res.txt");
    s.line("orden nueva_incognito").line("ventana 1");
    s.go(&format!("{a}/p?i1"), "listo_/p?i1").go(&format!("{a}/p?i2"), "listo_/p?i2").report("i");
    s.line("orden salir_navegador");
    assert_eq!(run("marcos", &s.0), ["marcos aislado:0:true:false propio:2:false:true", "i_/p?i1,/p?i2 @1 n3"]);
}

/// `window.stop()` cancela la navegacion que la pagina habia pedido: si siguiera en curso, la
/// pestana estaria cargando y la respuesta, al soltarla, cambiaria de documento.
#[test]
fn window_stop_cancels_the_navigation_the_page_asked_for() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, _) = sites();
    let mut s = Script::default();
    s.go(&format!("{a}/p?1"), "listo_/p?1");
    s.js("location.href = '/lenta'; window.stop(); fetch('/suelta').then(() => document.title = 'soltada')", "soltada");
    s.line("esperar_carga");
    s.js("document.title = 'en_' + location.pathname + location.search", "en_").line("titulo res.txt");
    s.line("salir");
    assert_eq!(run("stop", &s.0), ["en_/p?1"]);
}

/// `WindowClient.navigate()`: la pestana y un marco van a donde dice su worker, que queda de
/// referente; contesta el cliente nuevo, `null` si es de otro origen y `TypeError` si no hay
/// documento o se quita el marco. A la misma URL no se apunta otra entrada.
#[test]
fn a_worker_navigates_its_window_clients() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (a, b) = sites();
    let mut s = Script::default();
    s.go(&format!("{a}/cn"), "mandada/cn");
    s.js("ask(['/nada'])", "/cn|TypeError|");
    s.js("document.title = 'x'; ask(['/dos'])", "/dos|ok:/dos:false:top-level|true");
    s.js("document.title = 'largo_' + history.length", "largo_").line("titulo res.txt");
    s.js("document.title = 'x'; ask(['/dos'])", "/dos|ok:/dos:false:top-level|true");
    s.js("document.title = 'largo_' + history.length", "largo_").line("titulo res.txt");
    s.js(&format!("ask(['{b}/p?fuera'])"), "listo_/p?fuera");
    s.go(&format!("{a}/cn"), "mandada/cn");
    s.js("ask(['que'])", "/cn|null|");
    s.go(&format!("{a}/cnf"), "marco_mandada/marco");
    s.js("ask(['/marco2', '/marco'])", "marco_/marco2|ok:/marco2:false:nested|true");
    s.js("ask(['/nada', '/marco2'])", "marco_/marco2|TypeError|");
    // El marco que se quita con la navegacion en camino.
    s.js("ask(['/colgada', '/marco2', true]); fetch('/pedida').then(() => document.querySelector('iframe').remove())", "marco_TypeError");
    s.line("salir");
    let lengths = run("sw-navigate", &s.0);
    assert_eq!(lengths.len(), 2, "{lengths:?}");
    assert_eq!(lengths[0], lengths[1]);
}
