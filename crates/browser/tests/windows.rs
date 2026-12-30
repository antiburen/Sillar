//! Lo que una pagina hace con sus marcos y con las ventanas que abre, de extremo a extremo con el
//! navegador entero y el renderer en su sandbox. Lo que ven los scripts se sabe por lo que piden
//! despues al servidor.
//!
//! Servidores solo en 127.0.0.1 y 127.0.0.2.
#![forbid(unsafe_code)]

use sillar::app::{ChildLaunch, Options};
use sillar_sys::sandbox;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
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

/// `dio(...)` deja en el registro del servidor `/dio/a/b/...`.
const DIO: &str = "const dio = (...x) => fetch('/dio/' + x.map(v => encodeURIComponent(String(v))).join('/'), { keepalive: true });";

struct Sites {
    port: u16,
    /// Las rutas pedidas, por orden, con su `Referer` en `/ref`.
    log: Arc<Mutex<Vec<String>>>,
}

impl Sites {
    /// Lo que dieron los scripts, sin `/dio/`, sin `%xx`.
    fn answers(&self) -> Vec<String> {
        self.log.lock().unwrap().iter().filter_map(|p| p.strip_prefix("/dio/").map(decode)).collect()
    }

    fn requests(&self, path: &str) -> Vec<String> {
        self.log.lock().unwrap().iter().filter(|p| p.split(' ').next() == Some(path)).cloned().collect()
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok())).flatten();
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `when(f)` se resuelve cuando `f()` es cierto; mientras lanza (una ventana ajena), no.
const WHEN: &str = "const when = f => new Promise(r => { const t = setInterval(() => { try { if (f()) { clearInterval(t); r(); } } catch (e) {} }, 20); });";

/// Un enlace o boton que llena la ventana, para pulsarlo en cualquier sitio.
const BIG: &str = "<style>#go{position:fixed;left:0;top:0;width:100%;height:100%}</style>";

/// El documento de cada ruta y sus cabeceras de mas. `a` y `b` son los dos origenes.
fn page(path: &str, a: &str, b: &str) -> (String, &'static str) {
    let name = path.split('?').next().unwrap_or(path);
    let body = match name {
        // Marcos: `src = src`, `location.assign` en el del mismo origen y la `location` ajena.
        "/marcos" => format!(
            r#"<!doctype html><title>cargando</title><body>
<iframe id=f src="/hijo"></iframe><iframe id=g src="{b}/hijo?ajeno"></iframe>
<script>{DIO}
const f = document.getElementById('f'), g = document.getElementById('g');
onload = () => {{
  let n = 0;
  f.onload = () => {{
    n++;
    if (n === 1) {{ f.contentWindow.location.assign('/hijo?asignado'); return; }}
    if (n === 2) {{ f.contentWindow.location.replace('/hijo?sustituido'); return; }}
    let texto, llamada;
    try {{ texto = String(g.contentWindow.location); }} catch (e) {{ texto = e.name; }}
    try {{ llamada = location.toString.call(g.contentWindow.location); }} catch (e) {{ llamada = e.name; }}
    dio('ajena', texto, llamada).then(() => document.title = 'listo');
  }};
  f.src = f.src;
}};
</script>"#
        ),
        "/hijo" => format!("<!doctype html><script>{DIO} dio('hijo', location.search.slice(1));</script>"),
        // Una navegacion de la pagina lleva el referente que diga su politica.
        "/politica" => r#"<!doctype html><title>politica</title><meta name=referrer content=origin><script>location = '/ref?1';</script>"#.into(),
        "/ref" => format!(
            r#"<!doctype html><title>cargando</title>{BIG}<a id=go rel=noreferrer href="/ref?2">seguir</a>
<script>{DIO} dio('referente', location.search.slice(1), document.referrer).then(() => document.title = 'ref' + location.search.slice(1));</script>"#
        ),
        // Un inicio de sesion en una ventana emergente: cruza de origen, vuelve, entrega una
        // ficha a quien la abrio y se cierra.
        "/app" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>entrar</button><script>{DIO}
let w;
onmessage = e => dio('mensaje', e.origin, e.data, e.source === w);
go.onclick = () => {{
  w = window.open('/entrar/inicio', 'entrada', 'popup,width=500,height=600');
  dio('abierta', w !== null, w && w.closed, window.opener);
  const t = setInterval(() => {{ if (w.closed) {{ clearInterval(t); dio('cerrada').then(() => document.title = 'fin'); }} }}, 50);
}};
</script>"#
        ),
        "/entrar/inicio" => format!("<!doctype html><script>location = '{b}/proveedor';</script>"),
        "/proveedor" => format!(
            r#"<!doctype html><script>{DIO}
dio('proveedor', opener !== null, opener && opener.closed, name).then(() => location = '{a}/entrar/hecho');
</script>"#
        ),
        "/entrar/hecho" => format!(
            r#"<!doctype html><script>{DIO}
opener.postMessage('a otro origen', '{b}');
opener.postMessage('ficha', '{a}');
dio('hecho', name, opener !== null, opener.location === opener.window.location).then(() => close());
</script>"#
        ),
        // Sin gesto, con `noopener`, enlaces y nombres.
        "/abre" => format!(
            r#"<!doctype html><title>cargando</title>{BIG}<button id=go>abrir</button><script>{DIO}
dio('sin_gesto', window.open('/nada?sin_gesto'));
let paso = 0, w;
go.onclick = () => {{
  paso++;
  if (paso === 1) dio('noopener', window.open('/dice?noopener', '_blank', 'noopener'));
  if (paso === 2) {{
    w = window.open('/dice?primera', 'n');
    dio('doble', window.open('/nada?doble'));
  }}
  if (paso === 3) dio('mismo', window.open('/dice?segunda', 'n') === w);
  if (paso === 4) {{ w.close(); dio('cerrada', w.closed); }}
}};
onload = () => document.title = 'listo';
</script>"#
        ),
        "/dice" => format!(
            r#"<!doctype html><script>{DIO}
dio('dice', location.search.slice(1), opener !== null, name).then(() => document.title = location.search.slice(1));
</script>"#
        ),
        "/enlaces" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<a id=go target=_blank href="/dice?enlace">abrir</a><script>{DIO}
onmessage = () => 0;
onclick = () => setTimeout(() => {{ go.rel = 'opener'; go.href = '/dice?con_opener'; }});
</script>"#
        ),
        // `Cross-Origin-Opener-Policy` corta la relacion; una pestana no abierta no se cierra.
        "/corta" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
close();
dio('sigo', window.closed);
go.onclick = () => {{
  const w = window.open('/aislada');
  const t = setInterval(() => {{ if (w.closed) {{ clearInterval(t); w.postMessage('hola', '*'); dio('cortada', w.closed).then(() => document.title = 'fin'); }} }}, 50);
}};
</script>"#
        ),
        "/aislada" => format!("<!doctype html><script>{DIO} onmessage = () => dio('recibido'); dio('aislada', opener === null, name).then(() => document.title = 'aislada');</script>"),
        // Emergentes en blanco a las que se mira antes de que tengan pagina.
        "/dormida" => format!(
            r#"<!doctype html><title>listo</title><base href="/base/">{BIG}<button id=go>abrir</button><script>{DIO}
let paso = 0;
go.onclick = () => {{
  if (++paso > 2) return tercera();
  if (paso > 1) return segunda();
  const w = window.open();
  // Lo que hereda es lo que habia al abrirla, no lo del primer acceso.
  document.querySelector('base').href = '/otra/';
  const meta = document.createElement('meta');
  meta.httpEquiv = 'Content-Security-Policy';
  meta.content = "img-src 'none'";
  document.head.append(meta);
  const d = w.document;
  dio('documento', d.readyState, d.compatMode, d.URL, w.location.href, new URL(d.baseURI).pathname, new URL(d.referrer).pathname, w.history.length);
  dio('quien', w === w.window, w.opener === window, w.parent === w, d.defaultView === w, w.origin === origin, Object.getPrototypeOf(w) === w.Window.prototype);
  dio('misma', w.document === d, window.open === w.open);
  let cargas = 0;
  w.onload = d.onreadystatechange = () => cargas++;
  w.hecho = 'variable';
  const img = d.createElement('img');
  img.src = 'pix?hija';
  d.body.append(img);
  w.fetch('/dio/pedido_desde_la_hija');
  const marco = d.createElement('iframe');
  marco.src = 'pix?marco';
  d.body.append(marco);
  w.setTimeout(() => {{ d.title = 'hija'; dio('temporizador', cargas, w.hecho, d.readyState).then(() => document.title = 'fin'); }}, 0);
}};
function segunda() {{
  const w = window.open('about:blank?q#f');
  const abrir = Object.getOwnPropertyDescriptor(w, 'document');
  const d = w.document;
  dio('consulta', d.URL, w.location.search, w.location.hash, abrir.configurable, 'no_esta' in w);
  w.close();
  dio('cerrada', w.closed, w.document === d, d.createElement('p').localName);
}}
function tercera() {{
  // Lo que navega desde el documento inicial sustituye su entrada, tambien un enlace.
  const d = window.open().document;
  const a = d.createElement('a');
  a.href = '/historia';
  d.body.append(a);
  a.click();
}}
</script>"#
        ),
        "/historia" => format!("<!doctype html><script>{DIO} dio('historia', history.length, opener !== null).then(() => document.title = 'historia');</script>"),
        // La cierra el usuario.
        "/mano" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
go.onclick = () => {{
  const w = window.open('/dice?mano');
  const t = setInterval(() => {{ if (w.closed) {{ clearInterval(t); dio('a_mano', w.closed).then(() => document.title = 'fin'); }} }}, 50);
}};
</script>"#
        ),
        // Un marco aislado sin `allow-popups` no abre ventanas.
        "/aislado" => r#"<!doctype html><title>cargando</title><script>onmessage = () => document.title = 'hecho';</script><iframe sandbox="allow-scripts allow-same-origin" src="/dentro"></iframe>"#.into(),
        "/dentro" => format!(
            "<!doctype html><script>{DIO} dio('aislado', window.open('/nada?aislado')).then(() => parent.postMessage('hecho', '*'));</script>"
        ),
        // Marcos sin `allow-popups`, con guiones y sin ellos, con un enlace que llena la pantalla.
        "/aparte" => r#"<!doctype html><title>listo</title><style>iframe{position:fixed;left:0;top:0;width:100%;height:100%;border:0}</style><iframe sandbox="allow-scripts" src="/enlace?guiones"></iframe>"#.into(),
        "/aparte_quieto" => r#"<!doctype html><title>listo</title><style>iframe{position:fixed;left:0;top:0;width:100%;height:100%;border:0}</style><iframe sandbox src="/enlace?quieto"></iframe>"#.into(),
        // El mismo origen: este vive en el proceso de su pagina.
        "/aparte_mismo" => r#"<!doctype html><title>listo</title><style>iframe{position:fixed;left:0;top:0;width:100%;height:100%;border:0}</style><iframe sandbox="allow-same-origin" srcdoc="<a target=_blank href='/quien?mismo' style='position:fixed;left:0;top:0;width:100%;height:100%'>abrir</a>"></iframe>"#.into(),
        "/enlace" => format!(
            r#"<!doctype html><a href="/quien?{}" style="position:fixed;left:0;top:0;width:100%;height:100%">abrir</a>"#,
            path.split_once('?').map_or("", |q| q.1)
        ),
        // Con `allow-popups` y sin escapar, las ventanas que abre heredan su aislamiento.
        "/hereda" => r#"<!doctype html><title>listo</title><style>iframe{position:fixed;left:0;top:0;width:100%;height:100%;border:0}</style><iframe sandbox="allow-scripts allow-popups" src="/botones"></iframe>"#.into(),
        "/botones" => format!(
            r#"<!doctype html>{BIG}<a id=go target=_blank href="/quien?enlace">abrir</a><script>
let n = 0;
onclick = e => {{ if (++n === 1) {{ e.preventDefault(); window.open('/quien?script'); }} }};
</script>"#
        ),
        // `sessionStorage` de las ventanas que abre una pagina.
        "/almacen" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
sessionStorage.setItem('k', 'a');
let n = 0;
const enlace = (rel, q) => {{ const a = document.createElement('a'); a.href = '/ve?' + q; a.target = '_blank'; a.rel = rel; document.body.append(a); a.click(); }};
go.onclick = () => {{
  n++;
  // Lo escrito justo antes de abrirla tambien va en la copia.
  if (n === 1) {{ sessionStorage.setItem('k', 'b'); window.open('/ve?abierta'); }}
  if (n === 2) window.open('/ve?sin', '_blank', 'noopener');
  if (n === 3) enlace('opener', 'rel');
  if (n === 4) enlace('', 'enlace');
  if (n === 5) dio('ve', 'madre', sessionStorage.getItem('k')).finally(() => document.title = 'madre');
}};
</script>"#
        ),
        // Cuenta lo que ve y lo cambia: es una copia, no lo de la madre.
        "/ve" => format!(
            r#"<!doctype html><title>cargando</title><script>{DIO} const q = location.search.slice(1), v = sessionStorage.getItem('k') || 'nada';
sessionStorage.setItem('k', 'hija'); dio('ve', q, v).finally(() => document.title = q + '_' + v);</script>"#
        ),
        "/quien" => format!(
            r#"<!doctype html><script>{DIO} const q = location.search.slice(1); dio('quien', q, origin).finally(() => document.title = q);</script>"#
        ),
        // Un marco aislado sin `allow-top-navigation` no cierra la ventana por la de verdad de su
        // padre (comparten agente); uno sin aislar, si.
        "/cierra" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
let w;
onmessage = e => {{
  if (e.data === 'intentado') w.postMessage('sigues', '*');
  else {{
    dio('viva', w.closed);
    w.postMessage('cierra', '*');
    const t = setInterval(() => {{ if (w.closed) {{ clearInterval(t); dio('cerrada').then(() => document.title = 'fin'); }} }}, 50);
  }}
}};
go.onclick = () => w = window.open('/cerrable');
</script>"#
        ),
        "/cerrable" => r#"<!doctype html><iframe sandbox="allow-scripts allow-same-origin" src="/cierra_aislado"></iframe><script>
onmessage = e => {
  if (e.data === 'hecho') opener.postMessage('intentado', '*');
  else if (e.data === 'sigues') opener.postMessage('sigo', '*');
  else if (e.data === 'cierra') document.body.appendChild(document.createElement('iframe')).src = '/cierra_libre';
};
</script>"#
            .into(),
        "/cierra_aislado" => "<!doctype html><script>parent.close(); top.close(); parent.postMessage('hecho', '*');</script>".into(),
        // `navigator.wakeLock`: se pide al cargar y al volver a la vista; pulsada, se cuelga.
        "/despierta" => format!(
            r#"<!doctype html><title>cargando</title>{BIG}<button id=go>colgar</button><script>
const take = () => navigator.wakeLock.request().then(() => document.title = 'sujeta', e => document.title = e.name);
document.onvisibilitychange = () => {{ if (!document.hidden) take(); }};
go.onclick = () => {{ for (;;) {{}} }};
take();
</script>"#
        ),
        "/medidas" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
const tab = () => [screenX, screenY, outerWidth, outerHeight].join();
const before = tab();
resizeTo(500, 400); moveTo(0, 0);
go.onclick = () => window.open('/movida', 'm', 'popup,width=600,height=500,left=40,top=30');
onmessage = async () => {{ await dio('pestana', tab() === before); document.title = 'fin'; }};
</script>"#
        ),
        "/movida" => format!(
            r#"<!doctype html><title>movida</title><script>{DIO}
const near = (a, b) => Math.abs(a - b) <= 2;
const settle = async done => {{ for (let i = 0; i < 400 && !done(); i++) await new Promise(r => setTimeout(r, 30)); }};
(async () => {{
  resizeTo(700, 560);
  await settle(() => near(outerWidth, 700));
  await dio('grande', near(outerWidth, 700), near(outerHeight, 560));
  moveTo(60, 50);
  await settle(() => near(screenX, 60));
  const x = screenX, y = screenY;
  moveBy(10, 20);
  await settle(() => screenX !== x);
  await dio('movida', Math.round(screenX - x), Math.round(screenY - y));
  resizeBy(-5000, -5000);
  await settle(() => outerWidth < 600);
  await dio('chica', near(outerWidth, 480), near(outerHeight, 320));
  opener.postMessage('hecho', '*');
}})();
</script>"#
        ),
        "/medidas2" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>
go.onclick = () => window.open('/tapada', 't', 'popup,width=600,height=500,left=40,top=30');
</script>"#
        ),
        "/tapada" => format!(
            r#"<!doctype html><title>tapada</title><script>{DIO}
const near = (a, b) => Math.abs(a - b) <= 2;
const wait = ms => new Promise(r => setTimeout(r, ms));
const box = () => [screenX, screenY, outerWidth, outerHeight].join();
const probe = async () => {{
  const before = box();
  moveTo(60, 50);
  resizeTo(700, 560);
  await wait(700);
  await dio('quieta', box() === before);
  document.title = 'preguntada';
}};
const free = async () => {{
  moveTo(60, 50);
  for (let i = 0; i < 100 && !near(screenX, 60); i++) await wait(30);
  await dio('libre', near(screenX, 60), near(screenY, 50));
  document.title = 'fin';
}};
navigator.geolocation.getCurrentPosition(free, free);
</script>"#
        ),
        // Quien abre mueve la emergente de su agente.
        "/mueve" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
let w;
const near = (a, b) => Math.abs(a - b) <= 2;
const wait = ms => new Promise(r => setTimeout(r, ms));
const settle = async done => {{ for (let i = 0; i < 400 && !done(); i++) await wait(30); }};
const box = () => [w.screenX, w.screenY, w.outerWidth, w.outerHeight].join();
go.onclick = () => w = window.open('/movida_por_otra', 'm', 'popup,width=600,height=500,left=40,top=30');
var lista = async () => {{
  w.resizeTo(700, 560);
  await settle(() => near(w.outerWidth, 700));
  await dio('grande', near(w.outerWidth, 700), near(w.outerHeight, 560));
  w.moveTo(60, 50);
  await settle(() => near(w.screenX, 60));
  await dio('movida', near(w.screenX, 60), near(w.screenY, 50));
  w.resizeBy(-5000, -5000);
  await settle(() => w.outerWidth < 600);
  await dio('chica', near(w.outerWidth, 480), near(w.outerHeight, 320));
  document.title = 'movidas';
  w.pregunta();
}};
var intenta = async () => {{
  const before = box();
  w.moveTo(200, 150);
  w.resizeTo(900, 700);
  await wait(700);
  await dio('quieta', box() === before);
  document.title = 'intentada';
}};
var libre = async () => {{
  w.moveTo(200, 150);
  await settle(() => near(w.screenX, 200));
  await dio('libre', near(w.screenX, 200), near(w.screenY, 150));
  document.title = 'fin';
}};
</script>"#
        ),
        "/tope" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
let all = [], n = 0;
var lista = () => document.title = 'c' + (++n);
var ida = () => document.title = 'cerrada';
go.onclick = () => {{
  const w = window.open('/tope_hija', '_blank', 'popup,width=300,height=200');
  if (w) return all.push(w);
  dio('tope', all.length);
  all[0].close();
}};
</script>"#
        ),
        "/tope_hija" => r#"<!doctype html><title>hija</title><script>
onload = () => opener.lista();
onpagehide = () => opener.ida();
</script>"#
            .into(),
        "/movida_por_otra" => r#"<!doctype html><title>movida</title><script>
var pregunta = () => navigator.geolocation.getCurrentPosition(() => {}, () => {});
opener.lista();
</script>"#
            .into(),
        "/pendiente" => format!(
            r#"<!doctype html><title>listo</title><script>{DIO}
const s = navigator.scheduling;
onkeyup = () => setTimeout(() => dio('despues', s.isInputPending()).then(() => document.title = 'fin'), 100);
setTimeout(() => {{
  const before = s.isInputPending(), t = performance.now();
  let seen = false;
  while (!seen && performance.now() - t < 30000) seen = s.isInputPending();
  dio('antes', before, seen);
}}, 500);
</script>"#
        ),
        // Marcos de otro origen del mismo sitio (el puerto va en el fragmento) y del mismo origen.
        "/pend_arriba" => format!(
            r#"<!doctype html><title>cargando</title><style>iframe{{position:fixed;top:0;width:50%;height:100%;border:0}}</style><script>{DIO}
const s = navigator.scheduling;
let ready = 0, turn = 0;
addEventListener('message', e => {{
  if (e.data === 'listo') {{ if (++ready === 2) document.title = 'listo'; return; }}
  if (e.data.startsWith('marco/')) {{ dio('marco', e.data.slice(6)).then(() => document.title = 'fin'); return; }}
  const n = ++turn;
  document.title = 'ocupa' + n;
  if (n === 3) {{ e.source.postMessage('mira', '*'); return; }}
  setTimeout(() => {{
    const t = performance.now(), limit = n === 1 ? 6000 : 60000;
    let seen = false;
    while (!seen && performance.now() - t < limit) seen = s.isInputPending();
    dio(n === 1 ? 'ajeno' : 'propio', seen).then(() => document.title = 'hecho' + n);
  }}, 300);
}});
for (const [src, left] of [['http://127.0.0.1:' + location.hash.slice(1) + '/pend_marco', 0], ['/pend_marco', '50%']]) {{
  const f = document.createElement('iframe');
  f.style.left = left;
  f.src = src;
  document.documentElement.append(f);
}}
</script>"#
        ),
        "/pend_marco" => r#"<!doctype html><title>marco</title><body onload="parent.postMessage('listo', '*')"><script>
onmouseup = () => parent.postMessage('clic', '*');
onmessage = () => setTimeout(() => {
  const t = performance.now();
  let seen = false;
  while (!seen && performance.now() - t < 60000) seen = navigator.scheduling.isInputPending();
  parent.postMessage('marco/' + seen, '*');
}, 300);
</script>"#
            .into(),
        // Con `?agente` la otra conserva la relacion y comparte agente con esta; sin el, no.
        "/pend_pestana" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
const c = new BroadcastChannel('pendiente'), shared = location.search !== '';
go.onclick = () => window.open('/pend_otra', '_blank', shared ? '' : 'noopener');
c.onmessage = () => setTimeout(() => {{
  const t = performance.now(), limit = shared ? 60000 : 6000;
  let seen = false;
  while (!seen && performance.now() - t < limit) seen = navigator.scheduling.isInputPending();
  dio('otra', seen).then(() => c.postMessage('fin'));
}}, 300);
</script>"#
        ),
        "/pend_otra" => r#"<!doctype html><title>cargando</title><body onload="c.postMessage('abierta'); document.title = 'abierta'"><script>
const c = new BroadcastChannel('pendiente');
c.onmessage = () => document.title = 'fin';
</script>"#
            .into(),
        "/cierra_libre" => "<!doctype html><script>top.close();</script>".into(),
        // Con una pregunta nuestra a la vista no sale otra ventana ni pestana que la tape.
        "/pregunta" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
let paso = 0, w;
onmessage = () => {{ w.focus(); dio('llego').then(() => document.title = 'sigue'); }};
go.onclick = () => {{
  if (++paso === 1) Notification.requestPermission();
  else w = window.open('/avisa', '_blank', 'popup,width=500,height=500,left=-4000,top=-4000');
}};
</script>"#
        ),
        // Un marco de otro origen no navega la ventana que abrio la pagina, ni por su nombre.
        "/con_marco" => format!(
            r#"<!doctype html><title>cargando</title>{BIG}<button id=go>abrir</button><iframe id=f src="{b}/marco_ajeno"></iframe><script>{DIO}
go.onclick = () => window.open('/avisa', 'n');
onmessage = e => {{ if (e.data === 'abierta') f.contentWindow.postMessage('prueba', '*'); else dio('marco', e.data).then(() => document.title = 'fin'); }};
onload = () => document.title = 'listo';
</script>"#
        ),
        "/avisa" => "<!doctype html><title>avisa</title><script>opener.postMessage('abierta', '*');</script>".into(),
        "/marco_ajeno" => format!("<!doctype html><script>onmessage = () => parent.postMessage(String(window.open('{a}/nada?marco', 'n')), '*');</script>"),
        // Dos ventanas con `beforeunload`: la una navega o cierra la otra.
        "/editor" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>
let w;
onbeforeunload = e => e.preventDefault();
go.onclick = () => w = window.open('/borrador', 'b');
onmessage = e => {{
  if (e.data === 'abre') window.open('/dice?fuera', 'b');
  else if (e.data === 'navega') w.location = '/dice?fuera';
  else w.close();
  setTimeout(() => e.source.postMessage(e.data, '*'));
}};
</script>"#
        ),
        "/borrador" => format!(
            r#"<!doctype html><title>borrador</title>{BIG}<button id=go>seguir</button><script>
let paso = 0;
onbeforeunload = e => e.preventDefault();
onmessage = e => document.title = 'visto-' + e.data;
go.onclick = () => {{
  if (++paso === 1) opener.location = '/dice?fuera';
  else opener.postMessage(paso === 2 ? 'abre' : 'cierra', '*');
}};
</script>"#
        ),
        // Abre una ventana, sondea su direccion y, a cada pulsacion, la manda a un puerto donde
        // no contesta nadie (`p`) o a otro sitio.
        "/direccion" => format!(
            r#"<!doctype html><title>cargando</title><body>{BIG}<button id=go>ir</button><script>
const roto = new URLSearchParams(location.search).get('p');
let w, paso = 0;
const lee = () => {{ try {{ return w.location.pathname; }} catch (e) {{ return e.name; }} }};
go.onclick = () => {{
  if (!w) {{ w = window.open('/direccion_hija'); setInterval(() => document.title = 'ver_' + paso + '_' + lee(), 50); return; }}
  w.location.href = ++paso === 1 ? 'http://127.0.0.1:' + roto + '/x' : '{b}/otra';
}};
document.title = 'listo';
</script>"#
        ),
        // Cada ventana tiene su historial: lo que una anade no cuenta en la `history.length`
        // de la otra. Cada una informa de cuanto ha cambiado la suya.
        "/longitud" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
let w, antes;
go.onclick = () => w = window.open('/longitud_hija');
onmessage = e => {{
  if (e.data === 'abierta') {{
    antes = history.length;
    history.pushState(null, '', '?madre');
    w.postMessage('empuja', '*');
  }} else dio('madre', history.length - antes).then(() => document.title = 'fin');
}};
</script>"#
        ),
        "/longitud_hija" => format!(
            r#"<!doctype html><title>cargando</title><script>{DIO}
const antes = history.length;
onmessage = () => {{
  const cambio = history.length - antes;
  history.pushState(null, '', '?a');
  history.pushState(null, '', '?b');
  dio('hija', cambio).then(() => {{ opener.postMessage('hecho', '*'); document.title = 'hecho'; }});
}};
onload = () => opener.postMessage('abierta', '*');
</script>"#
        ),
        "/direccion_hija" => "<!doctype html><title>hija</title><script>onpageshow = e => { if (e.persisted) document.title = 'guardada'; };</script>".into(),
        // Lo que la pagina ve de quien tiene el teclado, en el titulo.
        "/teclado" => r#"<!doctype html><title>listo</title><input id=a><input id=b><script>
const di = s => document.title = (document.title === 'listo' ? '' : document.title) + s + '.';
addEventListener('focus', e => { if (e.target === window) di('w+'); });
addEventListener('blur', e => { if (e.target === window) di('w-'); });
for (const i of [a, b]) {
  i.addEventListener('focus', () => di(i.id + '+'));
  i.addEventListener('blur', () => di(i.id + '-'));
}
</script>"#
            .into(),
        // Dos ventanas del mismo origen se alcanzan de forma sincrona, por las dos puntas, tambien
        // despues de irse la abierta a otro origen y volver.
        "/familia" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
window.madre = 'de_la_madre';
var w;
window.mira = () => {{
  const otro = w.Array.prototype !== Array.prototype && new w.Array() instanceof w.Array;
  dio('madre_ve', w.document.title, w.hija, w.window === w, w.opener === window, otro);
}};
onmessage = e => {{
  if (e.data === 'fuera') {{
    let leido;
    try {{ leido = w.document.title; }} catch (x) {{ leido = x.name; }}
    dio('fuera', leido, e.source === w, w.closed);
    w.postMessage('vuelve', '*');
  }} else if (e.data === 'dentro') {{
    dio('dentro', e.source === w, w.document.title, w.hija);
    w.close();
    dio('cerrada', w.closed).then(() => document.title = 'fin');
  }}
}};
go.onclick = () => {{
  w = window.open('/familia_hija', 'hija');
}};
</script>"#
        ),
        "/familia_hija" => format!(
            r#"<!doctype html><title>hija</title><script>{DIO}
window.hija = 'de_la_hija';
dio('hija_ve', opener.madre, opener.document.title, opener.w === window, window.opener === opener);
opener.mira();
location = '{b}/familia_paso';
</script>"#
        ),
        "/familia_paso" => format!(
            r#"<!doctype html><title>paso</title><script>
onmessage = () => location = '{a}/familia_vuelta';
opener.postMessage('fuera', '*');
</script>"#
        ),
        "/familia_vuelta" => format!(
            r#"<!doctype html><title>vuelta</title><script>{DIO}
window.hija = 'de_vuelta';
dio('vuelta_ve', opener.madre, opener.w === window).then(() => opener.postMessage('dentro', '*'));
</script>"#
        ),
        // Una pagina que sabe si vuelve viva de la cache (`dato` es el de antes de irse).
        // Lo que mandan al irse los marcos y las emergentes (ver `what_is_sent_while_leaving_arrives`).
        "/despedida" => format!(
            r#"<!doctype html><title>cargando</title><body style="margin:0"><button id=go style="width:600px;height:500px">ir</button>
<iframe id=mismo src="/sale?mismo"></iframe><iframe id=quitado src="/sale?quitado"></iframe><iframe id=ajeno src="{b}/sale?ajeno"></iframe><script>
{DIO}
const got = [], note = (how, data) => {{ got.push(how + ' ' + data); }};
new BroadcastChannel('fin').onmessage = e => note('canal', e.data);
var blob = URL.createObjectURL(new Blob(["onconnect = e => e.ports[0].onmessage = m => new BroadcastChannel('fin').postMessage('obrero ' + m.data)"]));
new SharedWorker(blob);
let ready = 0, w;
onmessage = e => {{
  if (e.data !== 'listo') return note(e.origin === location.origin ? 'propio' : 'ajeno', e.data);
  if (++ready === 3) document.title = 'listo';
  if (ready === 4) {{
    mismo.src = '/nada';
    quitado.remove();
    ajeno.src = '/nada';
    w.location.href = '{b}/nada';
    setTimeout(() => dio('llegaron', ...got.sort()).then(() => document.title = 'fin'), 4000);
  }}
}};
mismo.onload = () => {{
  const c = new MessageChannel();
  c.port1.onmessage = e => note('puerto', e.data);
  mismo.contentWindow.postMessage('toma', '*', [c.port2]);
}};
go.onclick = () => w = window.open('/sale?emergente');
</script>"#
        ),
        "/sale" => r#"<!doctype html><script>
const who = location.search.slice(1), to = window.opener || parent;
let port, worker;
if (who === 'emergente') worker = new SharedWorker(window.opener.blob).port;
const say = when => {
  const n = who + '-' + when;
  to.postMessage(n, '*');
  to.postMessage(n + ' a otro', 'http://otro.invalid');
  new BroadcastChannel('fin').postMessage(n);
  port?.postMessage(n);
  worker?.postMessage(n);
  if (when === 'pagehide') {
    const c = new MessageChannel();
    to.postMessage(n + ' con puerto', '*', [c.port2]);
  }
};
addEventListener('pagehide', () => say('pagehide'));
addEventListener('unload', () => say('unload'));
if (who === 'mismo') onmessage = e => { port = e.ports[0]; to.postMessage('listo', '*'); };
else onload = () => to.postMessage('listo', '*');
</script>"#
            .to_string(),
        // El que se va con su marco: lo que este le manda no puede caer en el documento que llega.
        "/padre" => r#"<!doctype html><iframe src="/sale?hijo"></iframe><script>onmessage = e => { if (e.data === 'listo') location = '/heredero'; };</script>"#.to_string(),
        "/heredero" => format!(
            r#"<!doctype html><script>{DIO} onmessage = e => dio('colado', e.data); setTimeout(() => document.title = 'limpio', 1500);</script>"#
        ),
        // El `opener` que la `Cross-Origin-Opener-Policy` de la que llega corta ya no recibe nada.
        "/abre_coop" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}
const got = [], note = data => got.push(data);
new BroadcastChannel('fin').onmessage = e => note('canal ' + e.data);
let w;
onmessage = e => {{
  if (e.data !== 'listo') return note('propio ' + e.data);
  w.location.href = '/coop_vacia';
  setTimeout(() => dio('cortada', ...got.sort()).then(() => document.title = 'fin'), 2000);
}};
go.onclick = () => w = window.open('/sale?coop');
</script>"#
        ),
        // Lo que manda al irse una pagina que se guarda para volver atras.
        "/oye" => format!(
            r#"<!doctype html><title>oye</title><script>
{DIO}
const got = [];
new BroadcastChannel('cache').onmessage = e => {{ got.push(e.data); if (got.length === 2) dio('guardada', ...got).then(() => document.title = 'oido'); }};
</script>"#
        ),
        // El canal se cierra en el acto: uno abierto no deja guardar la pagina.
        "/vive_sale" => r#"<!doctype html><title>sale</title><script>
const say = m => { const c = new BroadcastChannel('cache'); c.postMessage(m); c.close(); };
onpagehide = e => say('pagehide ' + e.persisted);
document.onvisibilitychange = () => say(document.visibilityState);
</script>"#
            .to_string(),
        "/vive" => format!(
            r#"<!doctype html><title>vive</title>{BIG}<button id=go>abrir</button><script>
let w, dato = 1;
onpageshow = e => {{ if (e.persisted) document.title = 'viva_' + dato; }};
onmessage = () => {{
  w.close();
  const t = setInterval(() => {{ if (w.closed) {{ clearInterval(t); document.title = 'cerrada'; }} }}, 50);
}};
go.onclick = () => {{ dato = 2; w = window.open('/avisa'); }};
</script>"#
        ),
        // Abre, ya guardada `/vive`, una ventana que espera a verla otra vez.
        "/abre_despues" => format!(r#"<!doctype html><title>abre_despues</title>{BIG}<button id=go>abrir</button><script>go.onclick = () => window.open('/mira');</script>"#),
        "/mira" => "<!doctype html><title>mira</title><script>
const t = setInterval(() => {
  try { if (opener.document.title === 'vive') { clearInterval(t); document.title = 'la_ve'; } } catch (e) {}
}, 50);
</script>"
            .into(),
        // La emergente se cuelga al pulsarla: el aviso dice que con ella se cierra quien la abrio.
        "/traba" => format!(r#"<!doctype html><title>traba</title>{BIG}<button id=go>abrir</button><script>go.onclick = () => window.open('/trabada');</script>"#),
        "/trabada" => "<!doctype html><title>trabada</title><body style='margin:0;height:100vh' onmousedown='for(;;){}'>pulsa".into(),
        // Quien abre lleva una emergente a `about:blank` y la emergente se va sola: cada documento
        // en blanco es de quien lo pidio, con su URL base y su politica de contenido.
        "/blanco" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}{WHEN}
let w;
const blank = () => w.location.href.startsWith('about:blank') && w.document.readyState === 'complete';
go.onclick = async () => {{
  w = window.open('/blanco_hija', 'hija', 'popup');
  // Cargada del todo: lo que se navega antes sustituye la entrada y no habria a donde volver.
  await when(() => w.document.title === 'hija' && w.document.readyState === 'complete');
  w.location = 'about:blank';
  await when(blank);
  await dio('quien_abre', w.location.href, w.origin === origin, w.document.baseURI, w.document.referrer, w.opener === window, w.name);
  const i = w.document.createElement('img');
  await new Promise(r => {{ i.onerror = i.onload = r; i.src = 'imagen'; w.document.body.append(i); }});
  await w.fetch('desde_blanco');
  w.document.body.dataset.antes = '1';
  w.location.reload();
  await when(() => blank() && !w.document.body.dataset.antes);
  await dio('recarga', w.origin === origin, w.document.baseURI);
  w.history.back();
  await when(() => w.document.title === 'hija');
  w.history.forward();
  await when(blank);
  await dio('vuelta', w.origin === origin, w.document.baseURI);
  w.location = '/blanco_sola';
  await when(() => w.ready);
  w.postMessage('vete', '*');
  await when(blank);
  await dio('sola', w.origin === origin, w.document.baseURI);
  window.open('about:blank#nombre', 'hija');
  await when(() => w.location.hash === '#nombre' && blank());
  await dio('por_nombre', w.origin === origin);
  w.location = '{b}/blanco_ajena';
  await when(() => {{ try {{ w.document; }} catch (e) {{ return true; }} }});
  w.location = 'about:blank';
  await when(blank);
  await dio('desde_otro_origen', w.origin === origin, w.document.baseURI);
  document.title = 'fin';
}};
</script>"#
        ),
        "/blanco_hija" => "<!doctype html><title>hija</title>".into(),
        "/blanco_sola" => "<!doctype html><title>sola</title><script>onmessage = () => location.replace('about:blank'); window.ready = true;</script>".into(),
        "/blanco_ajena" => "<!doctype html><title>ajena</title>".into(),
        // Una emergente de otro sitio lleva a quien la abrio a `about:blank`: queda de su origen.
        "/blanco_toma" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>go.onclick = () => window.open('{b}/blanco_tomador');</script>"#
        ),
        "/blanco_tomador" => format!(
            r#"<!doctype html><title>tomador</title><script>{DIO}{WHEN}
opener.location = 'about:blank';
when(() => opener.document.readyState === 'complete' && opener.location.href === 'about:blank')
  .then(() => dio('toma', opener.origin === origin, opener.document.baseURI === location.href))
  .then(() => document.title = 'tomada');
</script>"#
        ),
        // Un marco con `sandbox` lleva la pestana a `about:blank`: queda de un origen opaco.
        "/blanco_aislada" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}{WHEN}
go.onclick = async () => {{
  const w = window.open('/blanco_marcos');
  // La emergente dice cuando la ha visto quien la abrio, que en segundo plano mira despacio.
  await when(() => window.seen);
  await when(() => {{ try {{ w.document; }} catch (e) {{ return true; }} }});
  await dio('aislada', 'ajena');
  document.title = 'fin';
}};
</script>"#
        ),
        // El titulo cambia cuando el marco ya esta pintado, y el clic cae en el.
        "/blanco_marcos" => "<!doctype html><title>cargando</title><style>body{margin:0}iframe{position:fixed;left:0;top:0;width:100%;height:100%;border:0}</style><script>onmessage = () => { opener.seen = document; document.title = 'marcos'; };</script><iframe sandbox='allow-scripts allow-top-navigation' src='/blanco_marco'></iframe>".into(),
        "/blanco_marco" => "<!doctype html><body style='margin:0;height:100vh' onclick=\"top.location = 'about:blank'\"><script>requestAnimationFrame(() => requestAnimationFrame(() => parent.postMessage('pintado', '*')));</script>".into(),
        // La URL base de quien pide un documento en blanco, o escribe un `srcdoc`, es la de este.
        "/base_href" => format!(
            r#"<!doctype html><base href="{b}/carpeta/"><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}{WHEN}
let ready = 0;
onmessage = () => ready++;
// Con la URL base en el otro sitio el aviso es de otro origen: llega y no se deja leer.
const say = (...x) => dio(...x).catch(() => {{}});
const written = async () => {{
  const s = document.createElement('iframe');
  s.srcdoc = '<p>x</p>';
  document.body.append(s);
  await when(() => s.contentDocument.querySelector('p'));
  return s.contentDocument.baseURI;
}};
go.onclick = async () => {{
  const w = window.open('{a}/blanco_hija', 'hija', 'popup');
  await when(() => w.document.title === 'hija');
  w.location = 'about:blank';
  await when(() => w.location.href === 'about:blank' && w.document.readyState === 'complete');
  await say('emergente', w.origin === origin, w.document.baseURI);
  await say('escrito', await written());
  document.querySelector('base').href = '{a}/cambiada/';
  await say('cambiada', await written());
  // Un marco que se navega a si mismo se queda con lo suyo, tambien al volver a el.
  const f = document.createElement('iframe');
  f.src = '{a}/blanco_yo';
  document.body.append(f);
  await when(() => ready === 1);
  const blank = () => f.contentDocument.URL === 'about:blank' && f.contentDocument.readyState === 'complete';
  f.contentWindow.postMessage('vete', '*');
  await when(blank);
  const of = () => [f.contentWindow.origin === origin, f.contentDocument.baseURI];
  await say('marco', ...of(), f.contentDocument.referrer);
  await f.contentWindow.fetch('desde_marco_blanco');
  history.back();
  await when(() => ready === 2);
  history.forward();
  await when(blank);
  await say('marco_vuelta', ...of());
  document.title = 'fin';
}};
</script>"#
        ),
        "/blanco_yo" => "<!doctype html><base href='/desde_marco/'><script>onmessage = () => location = 'about:blank'; parent.postMessage('listo', '*');</script>".into(),
        // `window.open` por nombre se lleva el `opener` de la ventana que ya esta.
        "/roba" => format!(
            r#"<!doctype html><title>listo</title>{BIG}<button id=go>abrir</button><script>{DIO}{WHEN}
let ready = false, said = [];
onmessage = e => {{ if (e.data === 'listo') ready = true; else said.push(e.data); }};
go.onclick = async () => {{
  const w = window.open('/blanco_hija', 'hija', 'popup');
  await when(() => w.document.title === 'hija');
  const f = document.createElement('iframe');
  f.src = '/ladron';
  document.body.append(f);
  await when(() => ready);
  const take = () => f.contentWindow.postMessage('toma', '*');
  take();
  await when(() => w.opener === f.contentWindow);
  await dio('marco', true);
  await dio('vuelve', window.open('', 'hija') === w);
  await when(() => w.opener === window);
  w.opener = null;
  await dio('suelta', w.opener);
  window.open('', 'hija');
  await when(() => w.opener === window);
  await dio('de_nuevo', true);
  // De otro origen, con el marco como `opener`: la emergente dice quien es, y aqui se ve si es este.
  take();
  await when(() => w.opener === f.contentWindow);
  w.location = '{b}/dice_opener';
  await when(() => {{ try {{ w.document; }} catch (e) {{ return true; }} }});
  const ask = async () => {{
    const n = said.length;
    const t = setInterval(() => w.postMessage('quien', '*'), 20);
    await when(() => said.length > n);
    clearInterval(t);
    return said[said.length - 1];
  }};
  await dio('ajena', await ask(), w.opener === null);
  window.open('', 'hija');
  await when(() => w.opener === window);
  said = [];
  await dio('recuperada', await ask());
  document.title = 'fin';
}};
</script>"#
        ),
        "/ladron" => "<!doctype html><script>onmessage = () => window.open('', 'hija'); parent.postMessage('listo', '*');</script>".into(),
        "/dice_opener" => "<!doctype html><script>onmessage = e => e.source.postMessage(opener === e.source, '*');</script>".into(),
        "/llego" => "<!doctype html><title>llego</title>".into(),
        "/otra" => "<!doctype html><title>otra</title>".into(),
        _ => "<!doctype html><title>nada</title>".into(),
    };
    let more = match name {
        "/aislada" | "/coop_vacia" => "Cross-Origin-Opener-Policy: same-origin\r\n",
        "/blanco" => "Content-Security-Policy: img-src 'none'\r\n",
        _ => "",
    };
    (body, more)
}

/// El mismo contenido en 127.0.0.1 y 127.0.0.2 (dos sitios), en el mismo puerto.
fn sites() -> Sites {
    let first = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = first.local_addr().unwrap().port();
    let second = TcpListener::bind(("127.0.0.2", port)).unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let (a, b) = (format!("http://127.0.0.1:{port}"), format!("http://127.0.0.2:{port}"));
    for l in [first, second] {
        let (log, a, b) = (log.clone(), a.clone(), b.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let (log, a, b) = (log.clone(), a.clone(), b.clone());
                std::thread::spawn(move || {
                    while let Some(head) = read_head(&mut s) {
                        let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                        let referrer = head.lines().filter_map(|l| l.split_once(':')).find(|h| h.0.eq_ignore_ascii_case("referer"));
                        let entry = if path.starts_with("/ref") { format!("{path} {}", referrer.map_or("-", |h| h.1.trim())) } else { path.clone() };
                        log.lock().unwrap().push(entry);
                        let (page, more) = page(&path, &a, &b);
                        // Las de `/direccion` y `/vive` pueden ir a la cache de ida y vuelta.
                        let kept = path.starts_with("/direccion") || path.starts_with("/vive");
                        let store = if kept { "" } else { "Cache-Control: no-store\r\n" };
                        let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n{store}{more}Content-Length: {}\r\n\r\n", page.len());
                        if s.write_all(out.as_bytes()).and_then(|_| s.write_all(page.as_bytes())).is_err() {
                            return;
                        }
                    }
                });
            }
        });
    }
    Sites { port, log }
}

/// Ejecuta el navegador con `script`; devuelve sus informes y el registro.
fn run(tag: &str, script: &str) -> String {
    run_with(tag, script, |_| {})
}

fn run_with(tag: &str, script: &str, tune: impl FnOnce(&mut Options)) -> String {
    let dir = std::env::temp_dir().join(format!("sillar-ventanas-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("guion.txt"), script).unwrap();
    let mut opts = Options {
        profile_dir: Some(dir.join("perfil")),
        custom_profile: true,
        test_script: Some(dir.join("guion.txt")),
        window_size: Some((900, 600)),
        child_launch: Some(ChildLaunch { renderer: args("engine_child_entry"), media: args("media_child_entry"), gpu: args("gpu_child_entry") }),
        no_gpu: true,
        urls: vec!["sillar://ajustes/".into()],
        ..Options::default()
    };
    tune(&mut opts);
    assert_eq!(sillar::app::run(opts, std::time::Instant::now()), 0);
    let report = std::fs::read_to_string(dir.join("informe.txt")).unwrap_or_default();
    let log = std::fs::read_to_string(dir.join("prueba.log")).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    for missing in ["no aparecio", "no llego", "plazo agotado"] {
        assert!(!log.contains(missing), "{log}");
    }
    format!("{report}{log}")
}

fn open(port: u16, path: &str, title: &str) -> String {
    format!("navegar http://127.0.0.1:{port}{path}\nesperar_carga\nesperar_titulo {title} 120\n")
}

/// `iframe.src = iframe.src` vuelve a cargar, `location.assign` y `replace` siguen en un marco del
/// mismo origen, la `location` de uno ajeno no se deja convertir a texto y una navegacion de la
/// pagina manda el referente que diga su politica (o la del enlace).
#[test]
fn frames_reload_and_navigations_carry_their_referrer() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/marcos", "listo"),
        format!("navegar http://127.0.0.1:{}/politica\nesperar_titulo ref1 120\n", s.port),
        "clic 200 300\nesperar_titulo ref2 120\nsalir\n".into(),
    ]
    .concat();
    let log = run("marcos", &script);
    let origin = format!("http://127.0.0.1:{}", s.port);
    assert_eq!(s.requests("/hijo").len(), 2, "{log}");
    assert_eq!(s.requests("/hijo?asignado").len(), 1, "{log}");
    assert_eq!(s.requests("/hijo?sustituido").len(), 1, "{log}");
    assert_eq!(s.requests("/ref?1"), [format!("/ref?1 {origin}/")], "{log}");
    assert_eq!(s.requests("/ref?2"), ["/ref?2 -"], "{log}");
    let answers: Vec<String> = s.answers().into_iter().filter(|a| !a.starts_with("hijo/")).collect();
    assert_eq!(answers, ["ajena/SecurityError/SecurityError".to_string(), format!("referente/1/{origin}/"), "referente/2/".to_string()], "{log}");
}

/// La pagina sabe cuando deja de tener el teclado y cuando vuelve: con la barra de direcciones,
/// al cambiar de pestana o de ventana y al salir de ella con el tabulador, que sigue por la barra y entra por
/// el otro lado. Lo tecleado justo detras del Tab que sale va ya a la barra.
#[test]
fn the_page_learns_when_the_keyboard_leaves_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let mut log = String::new();
    let mut step = |script: &mut String, keys: &str, adds: &str| {
        log.push_str(adds);
        script.push_str(&format!("{keys}\nesperar_titulo {log} 60\n"));
    };
    let mut script = open(s.port, "/teclado", "listo");
    step(&mut script, "tecla tab", "a+.");
    step(&mut script, "tecla ctrl+l", "a-.w-.");
    step(&mut script, "tecla escape", "w+.a+.");
    // Con la otra delante no se lee su titulo: se mira al volver.
    step(&mut script, "tecla ctrl+t\ntecla ctrl+1", "a-.w-.w+.a+.");
    step(&mut script, "desenfocar", "a-.w-.");
    step(&mut script, "enfocar", "w+.a+.");
    // Hacia atras desde el primero: a la barra, y el Tab siguiente vuelve al principio.
    step(&mut script, "tecla shift+tab", "a-.w-.");
    step(&mut script, "tecla tab", "w+.a+.");
    step(&mut script, "tecla tab", "a-.b+.");
    // Pasado el ultimo, a la barra de direcciones: ahi se escribe.
    script.push_str(&format!("tecla tab\nteclear http://127.0.0.1:{}/llego\ntecla enter\nesperar_titulo llego 60\nsalir\n", s.port));
    let log = run("teclado", &script);
    assert_eq!(s.requests("/llego").len(), 1, "{log}");
}

/// Quien abrio una ventana deja de leer su direccion cuando ella ensena una pagina de error o va
/// a otro sitio, y vuelve a leerla al volver atras, donde se carga de nuevo: con quien la abrio
/// vivo, como en Chrome, no sale de la cache.
#[test]
fn an_error_page_hides_the_popup_location_and_going_back_shows_it_again() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    // Un puerto en el que no escucha nadie.
    let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let click = "clic 200 300\n";
    let see = |title: &str| format!("tecla ctrl+1\nesperar_titulo {title} 120\n");
    let back = |title: &str, shown: &str| format!("tecla ctrl+2\n{title}\norden volver\nesperar_titulo {shown} 120\n");
    let script = [
        open(s.port, &format!("/direccion?p={dead}"), "listo"),
        format!("{click}esperar_titulo hija 120\n"),
        see("ver_0_/direccion_hija"),
        format!("{click}esperar_titulo ver_1_SecurityError 120\n"),
        // Tras el error se vuelve a cargar.
        back("esperar_carga", "hija"),
        see("ver_1_/direccion_hija"),
        // Una pulsacion en la ventana: sin ella la interfaz se salta, al volver, la entrada que
        // deja sin que la pagina haya tenido gesto.
        format!("tecla ctrl+2\n{click}tecla ctrl+1\n{click}esperar_titulo ver_2_SecurityError 120\n"),
        // Tras otra pagina: tampoco se guardo (si saliera de la cache, se titularia `guardada`).
        back("esperar_titulo otra 120", "hija"),
        see("ver_2_/direccion_hija"),
        "salir\n".into(),
    ]
    .concat();
    let log = run("direccion", &script);
    assert!(s.requests("/otra").len() == 1, "{log}");
}

/// Lo que un documento manda mientras se va (`pagehide`, `unload`) llega: a quien lo contiene o lo
/// abrio, por sus canales, por sus puertos y a su worker compartido, navegue en su proceso o a
/// otro o se quite su marco. No llega lo que pide otro origen ni lo que transfiere un puerto, ni
/// nada al documento que sustituye a aquel a quien iba.
#[test]
fn what_is_sent_while_leaving_arrives() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/padre", "limpio"),
        open(s.port, "/abre_coop", "listo"),
        "clic 200 300\nesperar 500\ntecla ctrl+1\nesperar_titulo fin 120\n".into(),
        open(s.port, "/despedida", "listo"),
        "clic 200 300\nesperar 500\ntecla ctrl+1\nesperar_titulo fin 120\n".into(),
        "tecla ctrl+t\n".into(),
        open(s.port, "/oye", "oye"),
        "tecla ctrl+t\n".into(),
        open(s.port, "/vive_sale", "sale"),
        format!("navegar http://127.0.0.1:{}/nada\nesperar_carga\ntecla ctrl+4\nesperar_titulo oido 120\nsalir\n", s.port),
    ]
    .concat();
    let log = run("despedida", &script);
    let mut expected: Vec<String> = Vec::new();
    for when in ["pagehide", "unload"] {
        for who in ["mismo", "quitado", "emergente"] {
            expected.extend(["propio", "canal"].map(|how| format!("{how} {who}-{when}")));
        }
        expected.push(format!("ajeno ajeno-{when}"));
        expected.push(format!("puerto mismo-{when}"));
        expected.push(format!("canal obrero emergente-{when}"));
    }
    expected.sort();
    let answers = s.answers();
    assert!(!answers.iter().any(|a| a.starts_with("colado")), "{answers:?}");
    assert!(answers.iter().any(|a| a == "cortada/canal coop-pagehide/canal coop-unload"), "{answers:?} {log}");
    let got = answers.iter().find_map(|a| a.strip_prefix("llegaron/")).unwrap_or_default();
    assert_eq!(got.split('/').collect::<Vec<_>>(), expected, "{log}");
    assert!(answers.iter().any(|a| a == "guardada/hidden/pagehide true" || a == "guardada/pagehide true/hidden"), "{answers:?} {log}");
}

/// El inicio de sesion de una ventana emergente: la que abre la ve cerrada al final y recibe la
/// ficha de su origen, con `source` igual a lo que devolvio `open`.
#[test]
fn a_sign_in_popup_talks_to_its_opener_across_origins() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/app", "listo"), "clic 200 300\nesperar_titulo fin 120\ninforme informe.txt\nsalir\n".into()].concat();
    let log = run("sesion", &script);
    let origin = format!("http://127.0.0.1:{}", s.port);
    let mut answers = s.answers();
    answers.sort();
    let mut expected = vec![
        "abierta/true/false/null".to_string(),
        "cerrada".to_string(),
        "hecho/entrada/true/true".to_string(),
        format!("mensaje/{origin}/ficha/true"),
        "proveedor/true/false/entrada".to_string(),
    ];
    expected.sort();
    assert_eq!(answers, expected, "{log}");
    // La emergente fue a otra ventana y ya no esta.
    assert_eq!(log.lines().filter(|l| l.starts_with("pestana ")).count(), 1, "{log}");
}

/// La emergente del mismo origen y quien la abrio se ven los documentos y las variables en el
/// acto, con `source` igual a lo que devolvio `open`; fuera de su origen no, y al volver otra vez.
#[test]
fn a_popup_and_its_opener_reach_each_other_synchronously() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/familia", "listo"), "clic 200 300\nesperar_titulo fin 120\ninforme informe.txt\nsalir\n".into()].concat();
    let log = run("familia", &script);
    let mut answers = s.answers();
    answers.sort();
    let mut expected: Vec<String> = [
        "hija_ve/de_la_madre/listo/true/true",
        "madre_ve/hija/de_la_hija/true/true/true",
        "fuera/SecurityError/true/false",
        "vuelta_ve/de_la_madre/true",
        "dentro/true/vuelta/de_vuelta",
        "cerrada/true",
    ]
    .map(String::from)
    .to_vec();
    expected.sort();
    assert_eq!(answers, expected, "{log}");
    assert_eq!(log.lines().filter(|l| l.starts_with("pestana ")).count(), 1, "{log}");
}

/// Una emergente en blanco tiene su documento en cuanto se mira, con lo que habia al abrirla:
/// sin `load`, en modo peculiar y completo. Lo que se le pide antes de que tenga pagina sale
/// cuando la tiene, y su pestana lo ensena.
#[test]
fn a_blank_popup_has_its_document_at_once_with_what_its_opener_had_then() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/dormida", "listo"),
        "clic 200 300\nesperar_titulo hija 120\ntecla ctrl+1\nesperar_titulo fin 120\nclic 200 300\ntecla ctrl+1\nesperar 2000\ntecla ctrl+1\nclic 200 300\nesperar_titulo historia 120\ninforme informe.txt\nsalir\n"
            .into(),
    ]
    .concat();
    let log = run("dormida", &script);
    let mut answers = s.answers();
    answers.sort();
    let mut expected: Vec<String> = [
        "documento/complete/BackCompat/about:blank/about:blank//base///dormida/1",
        "quien/true/true/true/true/true/true",
        "misma/true/false",
        "pedido_desde_la_hija",
        "temporizador/0/variable/complete",
        "consulta/about:blank?q#f/?q/#f/false/false",
        "cerrada/true/true/p",
        "historia/1/true",
    ]
    .map(String::from)
    .to_vec();
    expected.sort();
    assert_eq!(answers, expected, "{log}");
    // Con la CSP de cuando se abrio, sin el `<meta>` que llego despues.
    assert_eq!(s.requests("/base/pix?hija").len(), 1, "{log}");
    assert_eq!(s.requests("/base/pix?marco").len(), 1, "{log}");
}

/// Una pagina se guarda para volver atras si la ventana que abrio ya se cerro, y las pestanas del
/// mismo sitio abiertas por separado se guardan como siempre: no comparten agente.
#[test]
fn a_page_without_a_live_peer_still_comes_back_from_the_cache() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let away = format!("navegar http://127.0.0.1:{}/otra\nesperar_titulo otra 120\norden volver\n", s.port);
    let script = [
        open(s.port, "/vive", "vive"),
        "clic 200 300\nesperar_titulo cerrada 120\n".into(),
        format!("{away}esperar_titulo viva_2 120\n"),
        // Otra pestana, con otra pagina del mismo sitio viva a la vez.
        "tecla ctrl+t\n".into(),
        open(s.port, "/vive?otra", "vive"),
        format!("{away}esperar_titulo viva_1 120\n"),
        "tecla ctrl+1\nesperar_titulo viva_2 120\n".into(),
        format!("{away}esperar_titulo viva_2 120\n"),
        "salir\n".into(),
    ]
    .concat();
    run("vive", &script);
    assert_eq!((s.requests("/vive").len(), s.requests("/vive?otra").len()), (1, 1));
}

/// Una ventana abierta despues de guardar una pagina no se queda sin verla: al volver, se carga de
/// nuevo y las dos se alcanzan.
#[test]
fn a_popup_opened_after_a_page_was_cached_still_reaches_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/vive", "vive"),
        open(s.port, "/abre_despues", "abre_despues"),
        "clic 200 300\nesperar_titulo mira 120\ntecla ctrl+1\nesperar_titulo abre_despues 120\n".into(),
        "orden volver\nesperar_titulo vive 120\ntecla ctrl+2\nesperar_titulo la_ve 120\nsalir\n".into(),
    ]
    .concat();
    run("despues", &script);
    assert_eq!(s.requests("/vive").len(), 2);
}

/// El aviso de una pagina que no responde nombra las otras pestanas que se cerraran con ella.
#[test]
fn a_hung_popup_says_its_opener_closes_with_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/traba", "traba"),
        "clic 200 300\nesperar_titulo trabada 120\nclic 400 300\nesperar_colgada\ninforme informe.txt\nclic_pregunta bloquear\nesperar_respuesta\n".into(),
        "informe informe.txt\nsalir\n".into(),
    ]
    .concat();
    let log = run_with("traba", &script, |o| o.input_hang_timeout = Some(std::time::Duration::from_secs(1)));
    assert!(log.contains("tambien_se_cierran 1: \"traba\""), "{log}");
    let dead = log.lines().filter(|l| l.starts_with("pestana ") && l.contains("vista=Error(")).count();
    assert_eq!(dead, 2, "{log}");
}

/// Sin pulsacion no se abre nada, una pulsacion abre una ventana, `noopener` y `target=_blank` no
/// dan `opener`, un nombre ya abierto se navega sin abrir otra y `close()` la cierra.
#[test]
fn popups_need_a_gesture_and_names_reuse_the_window() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let back = "tecla ctrl+1\n";
    let script = [
        open(s.port, "/abre", "listo"),
        // Cada ventana nueva queda delante: se espera a la suya y se vuelve a la primera.
        format!("clic 200 300\nesperar_titulo noopener 120\n{back}clic 200 300\nesperar_titulo primera 120\n{back}"),
        "clic 200 300\ntecla ctrl+2\nesperar_titulo segunda 120\ninforme informe.txt\n".into(),
        format!("{back}clic 200 300\nesperar_titulo listo 120\ninforme informe.txt\n"),
        open(s.port, "/enlaces", "listo"),
        format!("clic 200 300\nesperar_titulo enlace 120\n{back}clic 200 300\nesperar_titulo con_opener 120\n{back}"),
        open(s.port, "/corta", "listo"),
        "clic 200 300\n".into(),
        format!("esperar_titulo aislada 120\n{back}esperar_titulo fin 120\nsalir\n"),
    ]
    .concat();
    let log = run("nombres", &script);
    let mut answers = s.answers();
    answers.sort();
    let mut expected: Vec<String> = [
        "aislada/true/",
        "cerrada/true",
        "cortada/true",
        "dice/con_opener/true/",
        "dice/enlace/false/",
        "dice/noopener/false/",
        "dice/primera/true/n",
        "dice/segunda/true/n",
        "doble/null",
        "mismo/true",
        "noopener/null",
        "sigo/false",
        "sin_gesto/null",
    ]
    .map(String::from)
    .to_vec();
    expected.sort();
    assert_eq!(answers, expected, "{log}");
    assert!(s.requests("/nada?sin_gesto").is_empty() && s.requests("/nada?doble").is_empty(), "{log}");
}

/// Cerrada a mano, quien la abrio la ve cerrada; un marco aislado sin `allow-popups` recibe `null`
/// y un aviso, sin que se abra nada.
#[test]
fn closed_by_hand_and_refused_to_a_sandboxed_frame() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/mano", "listo"),
        "clic 200 300\nesperar_titulo mano 120\ntecla ctrl+w\nesperar_titulo fin 120\n".into(),
        format!("navegar http://127.0.0.1:{}/aislado\n", s.port),
        "esperar_titulo hecho 120\nconsola informe.txt\ninforme informe.txt\nsalir\n".into(),
    ]
    .concat();
    let log = run("cerradas", &script);
    let mut answers = s.answers();
    answers.sort();
    assert_eq!(answers, ["a_mano/true", "aislado/null", "dice/mano/true/"], "{log}");
    assert!(s.requests("/nada?aislado").is_empty(), "{log}");
    assert!(log.contains("allow-popups"), "{log}");
    assert_eq!(log.lines().filter(|l| l.starts_with("pestana ")).count(), 1, "{log}");
}

/// La ventana que abre un marco aislado sin `allow-popups-to-escape-sandbox`, con `window.open` o
/// con un enlace, tiene su mismo `sandbox`.
#[test]
fn a_popup_of_a_sandboxed_frame_inherits_its_sandbox() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script =
        [open(s.port, "/hereda", "listo"), "clic 200 300\nesperar_titulo script 120\ntecla ctrl+1\nclic 200 300\nesperar_titulo enlace 120\nsalir\n".into()]
            .concat();
    let log = run("hereda", &script);
    let mut answers = s.answers();
    answers.sort();
    assert_eq!(answers, ["quien/enlace/null", "quien/script/null"], "{log}");
}

/// Ctrl+clic en un enlace de un marco aislado sin `allow-popups` lo abre aparte, con guiones o sin
/// ellos, y como en Chrome la pestana nueva no hereda su `sandbox`. Un clic corriente sigue en el
/// marco.
#[test]
fn a_ctrl_click_in_a_sandboxed_frame_opens_a_tab_of_its_own() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    for (path, tag) in [("/aparte", "guiones"), ("/aparte_quieto", "quieto"), ("/aparte_mismo", "mismo")] {
        let script =
            [open(s.port, path, "listo"), format!("clic 200 300 ctrl\nesperar_pestanas 120 127.0.0.1* {tag}\ntecla ctrl+2\nesperar_titulo {tag} 120\nsalir\n")]
                .concat();
        let log = run(tag, &script);
        let want = format!("quien/{tag}/http://127.0.0.1:{}", s.port);
        assert!(s.answers().contains(&want), "{:?} {log}", s.answers());
    }
    // El boton central, como Ctrl.
    let script = [open(s.port, "/aparte", "listo"), "clic 200 300 central\nesperar_pestanas 120 127.0.0.1* guiones\nsalir\n".into()].concat();
    let log = run("central", &script);
    assert!(!log.contains("hay abiertas"), "{log}");
    // Mayus pide una ventana.
    let script = [open(s.port, "/aparte_mismo", "listo"), "clic 200 300 mayus\nesperar_pestanas 120 127.0.0.1* | mismo*\nsalir\n".into()].concat();
    let log = run("mayus", &script);
    assert!(!log.contains("hay abiertas"), "{log}");
}

/// Lo que `navigator.wakeLock` sujeta se suelta al ocultar la pestana, al minimizar, al navegar,
/// al cerrarla, si el renderer se cuelga y si muere. En las pruebas no se llama a Windows.
#[test]
fn a_wake_lock_is_let_go_with_its_page() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let take = open(s.port, "/despierta", "sujeta") + "esperar_energia pantalla=true equipo=false\n";
    let gone = "esperar_energia pantalla=false equipo=false\n";
    let back = "esperar_energia pantalla=true\n";
    let script = [
        take.clone(),
        // Otra pestana delante, y de vuelta.
        format!("tecla ctrl+t\n{gone}tecla ctrl+1\n{back}"),
        format!("minimizar\n{gone}restaurar\n{back}"),
        format!("navegar http://127.0.0.1:{}/hijo?otra\nesperar_carga\n{gone}", s.port),
        take.clone(),
        format!("orden matar_pagina\n{gone}"),
        take.clone(),
        format!("tecla ctrl+t\n{gone}tecla ctrl+1\n{back}tecla ctrl+w\n{gone}"),
        take,
        format!("clic 200 300\nesperar_colgada\n{gone}salir\n"),
    ];
    run_with("despierta", &script.concat(), |o| o.input_hang_timeout = Some(std::time::Duration::from_secs(1)));
}

/// `moveTo` y `resizeTo` mueven la ventana emergente que abrio un script, acotada a un tamano
/// minimo, y no hacen nada en una pestana corriente.
#[test]
fn a_script_opened_popup_moves_and_resizes_itself() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/medidas", "listo"), "clic 200 300\nesperar_titulo fin 120\nsalir\n".into()].concat();
    let log = run("medidas", &script);
    assert_eq!(s.answers(), ["grande/true/true", "movida/10/20", "chica/true/true", "pestana/true"], "{log}");
}

/// Con una pregunta a la vista la emergente no se mueve ni cambia de tamano: el boton de permitir
/// no puede acabar bajo el raton.
#[test]
fn a_popup_does_not_move_while_it_asks() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/medidas2", "listo"),
        "clic 200 300\nventana 1\nesperar_permiso 120\njs probe()\nesperar_titulo preguntada 120\norden bloquear\nesperar_titulo fin 120\nsalir\n".into(),
    ]
    .concat();
    let log = run("preguntada", &script);
    assert_eq!(s.answers(), ["quieta/true", "libre/true/true"], "{log}");
}

/// Quien abre mueve y cambia de tamano su emergente en el acto, con las reglas de siempre: los
/// minimos, y nada mientras ella pregunta algo.
#[test]
fn an_opener_moves_its_popup_except_while_it_asks() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/mueve", "listo"),
        "clic 200 300\nesperar_titulo movidas 120\nventana 1\nesperar_permiso 120\nventana 0\njs intenta()\nesperar_titulo intentada 120\n".into(),
        "ventana 1\norden bloquear\nventana 0\njs libre()\nesperar_titulo fin 120\nsalir\n".into(),
    ]
    .concat();
    let log = run("movida-por-otra", &script);
    assert_eq!(s.answers(), ["grande/true/true", "movida/true/true", "chica/true/true", "quieta/true", "libre/true/true"], "{log}");
}

/// Con las veinte emergentes abiertas la siguiente no se abre y `window.open` lo dice con `null`;
/// cerrada una, la que se pide despues carga.
#[test]
fn closing_one_of_the_popups_lets_the_next_one_load() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let mut script = open(s.port, "/tope", "listo");
    for i in 1..=20 {
        script += &format!("ventana 0\nclic 200 300\nesperar_titulo c{i} 120\n");
    }
    script += "ventana 0\nclic 200 300\nesperar_titulo cerrada 120\nclic 200 300\nesperar_titulo c21 120\nsalir\n";
    let log = run("tope", &script);
    assert_eq!(s.answers(), ["tope/20"], "{log}");
}

/// Una tecla que llega mientras un guion largo ocupa el hilo se ve antes de atenderla.
#[test]
fn input_typed_during_a_long_task_is_seen_as_pending() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/pendiente", "listo"), "esperar 1500\ntecla a\nesperar_titulo fin 120\nsalir\n".into()].concat();
    let log = run("pendiente", &script);
    assert_eq!(s.answers(), ["antes/false/true", "despues/false"], "{log}");
}

/// Un guion solo sabe de la entrada de los documentos a los que llega: no la de un marco de otro
/// origen del mismo sitio, aunque vaya por su mismo hilo.
#[test]
fn pending_input_of_a_frame_of_another_origin_is_not_told() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (s, other) = (sites(), sites());
    let script = [
        open(s.port, &format!("/pend_arriba#{}", other.port), "listo"),
        "clic 150 300\nesperar_titulo ocupa1 120\nesperar 1500\ntecla a\nesperar_titulo hecho1 120\n".into(),
        "clic 700 300\nesperar_titulo ocupa2 120\nesperar 1500\ntecla b\nesperar_titulo hecho2 120\n".into(),
        "clic 150 300\nesperar_titulo ocupa3 120\nesperar 1500\ntecla c\nesperar_titulo fin 120\nsalir\n".into(),
    ]
    .concat();
    let log = run("pendiente-marcos", &script);
    assert_eq!(s.answers(), ["ajeno/false", "propio/true", "marco/true"], "{log}");
}

/// Lo que ve del `isInputPending` de la pestana que abre quien la abrio, segun la direccion.
fn pending_input_of_the_opened_tab(tag: &str, path: &str) -> (Vec<String>, String) {
    let s = sites();
    let script = [open(s.port, path, "listo"), "clic 200 300\nesperar_titulo abierta 120\nesperar 1500\ntecla c\nesperar_titulo fin 120\nsalir\n".into()];
    let log = run(tag, &script.concat());
    (s.answers(), log)
}

/// Ni la de otra pestana del mismo sitio que comparta proceso.
#[test]
fn pending_input_of_another_tab_is_not_told() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (answers, log) = pending_input_of_the_opened_tab("pendiente-pestanas", "/pend_pestana");
    assert_eq!(answers, ["otra/false"], "{log}");
}

/// La de una ventana que abrio y comparte su agente si: llega a su documento en el acto.
#[test]
fn pending_input_of_a_popup_of_the_agent_is_told() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let (answers, log) = pending_input_of_the_opened_tab("pendiente-agente", "/pend_pestana?agente");
    assert_eq!(answers, ["otra/true"], "{log}");
}

/// Como Chrome: la ventana que conoce a quien la abrio (`window.open`, `rel=opener`) estrena una
/// copia de su `sessionStorage`, y una pestana duplicada tambien; con `noopener`, o desde un
/// enlace a `_blank` sin `rel`, empieza vacia.
#[test]
fn a_window_with_opener_and_a_duplicated_tab_copy_session_storage() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let back = "tecla ctrl+1\nesperar 300\n";
    let script = [
        open(s.port, "/almacen", "listo"),
        format!("clic 200 300\nesperar_titulo abierta_b 120\norden duplicar\nesperar_titulo abierta_hija 120\n{back}"),
        format!("clic 200 300\nesperar_titulo sin_nada 120\n{back}clic 200 300\nesperar_titulo rel_b 120\n{back}"),
        format!("clic 200 300\nesperar_titulo enlace_nada 120\n{back}clic 200 300\nesperar_titulo madre 120\nsalir\n"),
    ];
    let log = run("almacen", &script.concat());
    let mut answers = s.answers();
    answers.sort();
    let want = ["ve/abierta/b", "ve/abierta/hija", "ve/enlace/nada", "ve/madre/b", "ve/rel/b", "ve/sin/nada"];
    assert_eq!(answers, want, "{log}");
}

/// `top.close()` desde un marco del mismo agente lo decide el `sandbox` del marco.
#[test]
fn a_sandboxed_frame_does_not_close_the_window_of_its_agent() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/cierra", "listo"), "clic 200 300\nesperar_titulo fin 120\nsalir\n".into()].concat();
    let log = run("cierra", &script);
    assert_eq!(s.answers(), ["viva/false", "cerrada"], "{log}");
}

/// Con una pregunta de permiso a la vista, lo que pide una ventana emergente se abre en una
/// pestana detras, y `focus()` no la trae: nada de la pagina se pone encima de la pregunta.
#[test]
fn a_popup_never_covers_a_permission_question() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/pregunta", "listo"),
        "clic 200 300\nesperar_permiso 120\nclic 600 500\nesperar_titulo sigue 120\nesperar_permiso 10\ninforme informe.txt\nsalir\n".into(),
    ]
    .concat();
    let log = run("pregunta", &script);
    assert_eq!(s.answers(), ["llego"], "{log}");
    // Los informes son de la primera ventana: la emergente es su segunda pestana.
    assert_eq!(log.lines().filter(|l| l.starts_with("pestana ")).count(), 2, "{log}");
}

/// Lo que puede una ventana no lo heredan sus marcos de otro origen: el nombre de la ventana
/// abierta no les da acceso.
#[test]
fn a_frame_of_another_origin_cannot_reach_the_popup() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/con_marco", "listo"), "clic 200 300\nesperar_titulo avisa 120\ntecla ctrl+1\nesperar_titulo fin 120\nsalir\n".into()].concat();
    let log = run("marco", &script);
    assert_eq!(s.answers(), ["marco/null"], "{log}");
    assert!(s.requests("/nada?marco").is_empty(), "{log}");
}

/// Navegar o cerrar otra ventana pregunta antes a su pagina, en los dos sentidos. Si el usuario se
/// queda, lo que la otra ventana vuelva a pedir se descarta hasta que la toque de nuevo.
#[test]
fn another_window_leaves_a_page_only_after_asking_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [
        open(s.port, "/editor", "listo"),
        "clic 200 300\nesperar_titulo borrador 120\nsalida cancelar\n".into(),
        // La abierta navega a quien la abrio; despues esa navega a la abierta por su nombre.
        "clic 200 300\nesperar_salida 1 120\nclic 200 300\nesperar_salida 2 120\n".into(),
        // Sin tocarla, otra peticion no pregunta ni navega.
        "js opener.postMessage('navega', '*')\nesperar_titulo visto-navega 120\n".into(),
        "salida salir\nclic 200 300\nesperar_salida 3 120\nesperar_titulo listo 120\nsalidas informe.txt\ninforme informe.txt\nsalir\n".into(),
    ]
    .concat();
    let log = run("salida", &script);
    assert!(log.lines().any(|l| l == "3"), "{log}");
    assert_eq!(log.lines().filter(|l| l.starts_with("pestana ")).count(), 1, "{log}");
}

/// Minimizada, Windows pone la ventana fuera de la pantalla: esa posicion no llega a la pagina (el
/// protocolo no la admite y su proceso se cerraba) y al restaurar sigue viva.
#[test]
fn minimizing_the_window_does_not_close_the_page() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/nada", "nada"), "minimizar\nrestaurar\njs document.title='viva'\nesperar_titulo viva 120\nsalir\n".into()].concat();
    run("minimizar", &script);
}

/// Una ventana emergente del mismo origen comparte agente, no historial.
#[test]
fn a_popup_does_not_share_the_history_length_of_its_opener() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/longitud", "listo"), "clic 200 300\nesperar_titulo hecho 120\ntecla ctrl+1\nesperar_titulo fin 120\nsalir\n".into()].concat();
    let log = run("longitud", &script);
    let mut answers = s.answers();
    answers.sort();
    assert_eq!(answers, ["hija/0", "madre/1"], "{log}");
}

/// `location`, `replace`, `reload`, el historial y `window.open` por nombre llevan una
/// emergente a `about:blank` con el origen, la URL base y la CSP de quien lo pide.
#[test]
fn a_blank_page_is_of_whoever_asked_for_it() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/blanco", "listo"), "clic 200 300\nesperar_titulo fin 120\ninforme informe.txt\nsalir\n".into()].concat();
    let log = run("blanco", &script);
    let a = format!("http://127.0.0.1:{}", s.port);
    assert_eq!(
        s.answers(),
        [
            // Como Chrome: el referente es solo el origen de quien lo pidio, y el nombre se conserva.
            format!("quien_abre/about:blank/true/{a}/blanco/{a}//true/hija"),
            format!("recarga/true/{a}/blanco"),
            format!("vuelta/true/{a}/blanco"),
            format!("sola/true/{a}/blanco_sola"),
            "por_nombre/true".to_string(),
            format!("desde_otro_origen/true/{a}/blanco"),
        ],
        "{log}"
    );
    // La politica de quien lo pidio: la imagen no se pide; lo demas sale contra su URL base.
    assert!(s.requests("/imagen").is_empty(), "{log}");
    assert_eq!(s.requests("/desde_blanco").len(), 1, "{log}");
}

/// El iniciador manda, no la ventana navegada: una emergente de otro sitio deja a quien la abrio
/// en un `about:blank` suyo, y el de un marco aislado es de un origen que no es de nadie.
#[test]
fn a_blank_page_takes_the_origin_of_a_stranger_or_a_sandbox_that_asked() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/blanco_toma", "listo"), "clic 200 300\nesperar_titulo tomada 120\ninforme informe.txt\nsalir\n".into()].concat();
    let log = run("blanco_toma", &script);
    assert_eq!(s.answers(), ["toma/true/true"], "{log}");
    let s = sites();
    let script = [
        open(s.port, "/blanco_aislada", "listo"),
        "clic 200 300\nesperar_titulo marcos 120\nclic 200 300\ntecla ctrl+1\nesperar_titulo fin 120\nsalir\n".into(),
    ]
    .concat();
    let log = run("blanco_aislada", &script);
    assert_eq!(s.answers(), ["aislada/ajena"], "{log}");
}

/// La URL base de quien lo pide (su `<base href>`, tambien el cambiado por un script) es la del
/// `about:blank` y la del `srcdoc`; el origen no sale de ella. Un marco que se navega a si mismo
/// a `about:blank` queda con lo suyo, tambien al volver.
#[test]
fn a_blank_document_takes_the_base_element_of_whoever_asked() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/base_href", "listo"), "clic 200 300\nesperar_titulo fin 120\ninforme informe.txt\nsalir\n".into()].concat();
    let log = run("base_href", &script);
    let a = format!("http://127.0.0.1:{}", s.port);
    let b = format!("http://127.0.0.2:{}", s.port);
    assert_eq!(
        s.answers(),
        [
            format!("emergente/true/{b}/carpeta/"),
            format!("escrito/{b}/carpeta/"),
            format!("cambiada/{a}/cambiada/"),
            format!("marco/true/{a}/desde_marco//{a}/"),
            format!("marco_vuelta/true/{a}/desde_marco/"),
        ],
        "{log}"
    );
    assert_eq!(s.requests("/desde_marco/desde_marco_blanco").len(), 1, "{log}");
}

#[test]
fn opening_a_window_by_name_takes_its_opener() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let s = sites();
    let script = [open(s.port, "/roba", "listo"), "clic 200 300\nesperar_titulo fin 120\ninforme informe.txt\nsalir\n".into()].concat();
    let log = run("roba", &script);
    assert_eq!(s.answers(), ["marco/true", "vuelve/true", "suelta/null", "de_nuevo/true", "ajena/false/true", "recuperada/true"], "{log}");
}
