//! Arrastrar y soltar en las paginas, con procesos reales en sandbox: el raton que se inyecta, el
//! proveedor de mentira (nada sale a Windows) y un renderer hostil que dice que arrastra sin que
//! nadie haya pulsado.
//!
//! El mismo binario de prueba hace de renderer. Servidores solo en 127.0.0.1.
#![forbid(unsafe_code)]

use sillar::host::fonts::FontShare;
use sillar::host::{HostConfig, NetContext, PageOptions, Processes, SiteKey};
use sillar::storage::LocalStorage;
use sillar_net::{Client, Config, Request};
use sillar_protocol::drag::{DragAsk, DragItem, DragTell};
use sillar_protocol::{ConsoleLevel, InputEvent, Modifiers, MouseButton, PageId, ToBrowser, ToRenderer};
use sillar_sys::sandbox;
use sillar_url::Url;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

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

#[test]
fn hostile_child_entry() {
    if sandbox::is_sandboxed_child() {
        hostile_main();
    }
}

fn args(entry: &str) -> Vec<OsString> {
    [entry, "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect()
}

fn read_head(s: &mut TcpStream) -> Option<String> {
    let mut buf = Vec::new();
    let mut b = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") && buf.len() < 65536 {
        match s.read(&mut b) {
            Ok(1) => buf.push(b[0]),
            _ => return None,
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Sirve cada pagina en su ruta (`/`, `/b`...).
fn server(pages: Vec<(&'static str, String)>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let pages = Arc::new(pages);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let pages = pages.clone();
            std::thread::spawn(move || {
                while let Some(head) = read_head(&mut s) {
                    let path = head.split(' ').nth(1).unwrap_or("/");
                    let body = pages.iter().find(|p| p.0 == path).map_or("", |p| p.1.as_str());
                    let out = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    if s.write_all(out.as_bytes()).is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// Lo que cuenta cada suceso, una vez mientras no cambie. `#s` es lo que se arrastra y `#z`, donde
/// se suelta.
const HEAD: &str = r#"<!doctype html><meta charset=utf-8><style>body{margin:0}
div,input,textarea,a,iframe{position:absolute;box-sizing:border-box;width:100px;height:100px;margin:0;border:0}
#s,#t{left:0;top:0;background:#c33}#z{left:200px;top:0;background:#36c}#x{left:400px;top:0;background:#3c6}</style>
<script>
const last = {};
const say = s => console.log(s);
function watch(types) {
  for (const t of types) addEventListener(t, e => {
    const d = e.dataTransfer;
    let line = t + ' ' + (e.target.id || e.target.nodeName);
    if (d) line += ' [' + d.types.join(',') + '] ' + JSON.stringify(d.getData('text/plain')) + ' ' + d.effectAllowed + '/' + d.dropEffect;
    if (e.inputType) line += ' ' + e.inputType;
    if (last[t] !== line) say(line);
    last[t] = line;
  }, true);
}
watch(['dragstart', 'drag', 'dragenter', 'dragover', 'dragleave', 'drop', 'dragend', 'mouseup', 'click', 'pointercancel']);
addEventListener('load', () => requestAnimationFrame(() => requestAnimationFrame(() => say('listo'))));
</script>"#;

const BOXES: &str = r#"<div id=s draggable=true></div><div id=z></div><div id=x></div><script>
s.addEventListener('dragstart', e => { e.dataTransfer.setData('text/plain', 'secreto'); e.dataTransfer.effectAllowed = 'copyMove'; });
let want = null;
z.addEventListener('dragover', e => { e.preventDefault(); if (want) e.dataTransfer.dropEffect = want; });
z.addEventListener('drop', e => e.preventDefault());
</script>"#;

fn fonts() -> Arc<FontShare> {
    static F: OnceLock<Arc<FontShare>> = OnceLock::new();
    F.get_or_init(|| Arc::new(FontShare::system())).clone()
}

struct Tab {
    p: Processes,
    page: PageId,
}

fn open(port: u16, entry: &str, env: &str, provider: bool) -> Tab {
    let client = Client::new(Config { incognito: true, ..Config::default() }).unwrap();
    client.allow_http("127.0.0.1");
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: true };
    let drag = provider.then(|| Arc::new(sillar_drag::Fake) as Arc<dyn sillar_drag::Provider>);
    let cfg = HostConfig {
        launch_args: args(entry),
        launch_env: vec![(OsString::from("SILLAR_HOSTIL_ARRASTRE"), OsString::from(env))],
        ping_interval: Duration::from_millis(300),
        hang_timeout: Duration::from_secs(60),
        input_hang_timeout: Duration::from_secs(60),
        drag,
        ..HostConfig::default()
    };
    let mut p = Processes::new(cfg, fonts(), Arc::new(|| {}));
    let url = Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap();
    let (head, body, _) = net.client.fetch(Request::navigate(url)).collect().unwrap();
    let page = p
        .create_page(PageOptions { key: SiteKey::for_url(&head.url, true), net: net.clone(), width: 640, height: 400, scale: 1.0, zoom: 1.0, visible: true })
        .unwrap();
    let doc = p.load_document(page, &head, String::new(), 1).unwrap();
    assert!(p.document_data(page, doc, &body));
    p.document_end(page, doc, None);
    Tab { p, page }
}

/// La pagina de `body`, ya cargada y pintada.
fn tab(body: &str) -> Tab {
    let port = server(vec![("/", format!("{HEAD}{body}"))]);
    let mut t = open(port, "engine_child_entry", "", true);
    t.wait("listo");
    t
}

impl Tab {
    /// Atiende hasta que `done` o el tope (solo contra cuelgues).
    fn pump(&mut self, mut done: impl FnMut(&Processes) -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs(120);
        let mut events = Vec::new();
        while Instant::now() < end {
            self.p.wait(Duration::from_millis(20));
            self.p.poll(&mut events);
            events.clear();
            if done(&self.p) {
                return true;
            }
        }
        false
    }

    fn lines(&self) -> Vec<String> {
        self.p.console(self.page).to_vec()
    }

    /// Espera a que la pagina diga algo que contenga `what`.
    fn wait(&mut self, what: &str) {
        self.wait_times(what, 1);
    }

    fn wait_times(&mut self, what: &str, times: usize) {
        let page = self.page;
        let said = self.pump(|p| p.console(page).iter().filter(|l| l.contains(what)).count() >= times);
        assert!(said, "falta {what:?}: {:#?}", self.lines());
    }

    /// La pagina vuelve a contar lo que ya conto.
    fn forget(&mut self, mark: &str) {
        self.p.test_eval(self.page, "for (const k in last) delete last[k]");
        self.fence(mark);
    }

    fn said(&self, what: &str) -> bool {
        self.lines().iter().any(|l| l.contains(what))
    }

    fn down(&mut self, x: i32, y: i32) {
        self.p.input(self.page, InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks: 1, mods: Modifiers::default() });
    }

    fn move_to(&mut self, x: i32, y: i32) {
        self.p.input(self.page, InputEvent::MouseMove { x, y, buttons: 1, mods: Modifiers::default() });
    }

    fn up(&mut self, x: i32, y: i32) {
        self.p.input(self.page, InputEvent::MouseUp { button: MouseButton::Left, x, y, mods: Modifiers::default() });
    }

    /// Pulsa en `(x, y)`, empieza a arrastrar y espera a que el navegador lleve la sesion.
    fn start(&mut self, x: i32, y: i32) {
        self.down(x, y);
        self.move_to(x + 10, y);
        self.wait("dragstart");
        self.wait("drag ");
    }

    /// Un evento que la pagina ve despues de lo anterior: para saber que ya lo atendio.
    fn fence(&mut self, word: &str) {
        self.p.test_eval(self.page, &format!("say('{word}')"));
        self.wait(word);
    }
}

#[test]
fn the_data_reaches_only_the_document_that_takes_the_drop() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let mut t = tab(BOXES);
    t.start(50, 50);
    t.move_to(250, 50);
    t.wait("dragover z");
    t.up(250, 50);
    t.wait("dragend");
    let lines = t.lines();
    let has = |what: &str| lines.iter().any(|l| l.ends_with(what));
    assert!(has("dragstart s [] \"\" uninitialized/none"), "{lines:#?}");
    // Antes de soltar solo se ven los tipos.
    assert!(has("dragenter z [text/plain] \"\" copyMove/copy"), "{lines:#?}");
    assert!(has("dragover z [text/plain] \"\" copyMove/copy"), "{lines:#?}");
    assert!(has("drop z [text/plain] \"secreto\" copyMove/copy"), "{lines:#?}");
    assert!(has("dragend s [text/plain] \"\" copyMove/copy"), "{lines:#?}");
    assert!(has("pointercancel s"), "{lines:#?}");
    // Arrastrar no es pulsar.
    assert!(!t.said("mouseup") && !t.said("click"), "{lines:#?}");
}

#[test]
fn an_effect_the_source_does_not_allow_ends_with_nothing() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let mut t = tab(BOXES);
    t.p.test_eval(t.page, "want = 'link'");
    t.fence("puesto");
    t.start(50, 50);
    t.move_to(250, 50);
    t.wait("dragover z");
    t.fence("visto");
    t.up(250, 50);
    t.wait("dragend");
    assert!(!t.said("drop z"), "{:#?}", t.lines());
    assert!(t.said("dragend s [text/plain] \"\" copyMove/none"), "{:#?}", t.lines());
    assert!(t.said("dragleave z"), "{:#?}", t.lines());
}

#[test]
fn escape_ends_the_drag_and_the_keys_stay_out_of_the_page() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let mut t = tab(&format!("{BOXES}<script>addEventListener('keydown', e => say('tecla ' + e.key))</script>"));
    t.start(50, 50);
    t.move_to(250, 50);
    t.wait("dragover z");
    let key = |key| InputEvent::Key { key, scancode: 0, pressed: true, repeat: false, mods: Modifiers::default(), ask: 0 };
    t.p.input(t.page, key(0x41));
    t.p.input(t.page, key(0x1B));
    t.wait("dragend");
    t.up(250, 50);
    t.fence("fin");
    assert!(t.said("dragend s [text/plain] \"\" copyMove/none"), "{:#?}", t.lines());
    assert!(!t.said("drop z") && !t.said("tecla"), "{:#?}", t.lines());
    // El raton vuelve a ser de la pagina: se puede arrastrar otra vez.
    t.forget("otra");
    t.down(50, 50);
    t.move_to(60, 50);
    t.wait_times("dragstart", 2);
}

#[test]
fn a_drag_over_frames_of_another_origin_tells_them_nothing() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let inner = r#"<!doctype html><body style="margin:0;height:100px"><script>
for (const t of ['dragenter', 'dragover', 'drop']) addEventListener(t, e => { console.log('dentro ' + location.port + ' ' + t + ' ' + e.dataTransfer.types.join(',')); e.preventDefault(); });
onload = () => console.log('cargado ' + location.port);
</script>"#;
    let other = server(vec![("/", inner.to_string())]);
    let frames = format!(
        "{BOXES}<iframe style=\"left:0;top:200px\" src=\"/b\"></iframe><iframe style=\"left:200px;top:200px\" src=\"http://127.0.0.1:{other}/\"></iframe>"
    );
    let port = server(vec![("/", format!("{HEAD}{frames}")), ("/b", inner.to_string())]);
    let mut t = open(port, "engine_child_entry", "", true);
    t.wait("listo");
    // Lo que dicen los marcos llega tambien a la consola de la pestana.
    t.wait(&format!("cargado {port}"));
    t.wait(&format!("cargado {other}"));
    t.start(50, 50);
    // El de otro origen: nada, y soltar en el no hace nada.
    t.move_to(250, 250);
    t.fence("ajeno");
    t.up(250, 250);
    t.wait("dragend");
    assert!(!t.said("dentro"), "{:#?}", t.lines());
    assert!(t.said("dragend s [text/plain] \"\" copyMove/none"), "{:#?}", t.lines());
    // El del mismo origen si.
    t.forget("otra");
    t.down(50, 50);
    t.move_to(60, 50);
    t.wait_times("dragstart", 2);
    t.wait_times("drag s", 2);
    t.move_to(50, 250);
    t.wait(&format!("dentro {port} dragover"));
    t.up(50, 250);
    t.wait_times("dragend", 2);
    t.wait(&format!("dentro {port} drop text/plain"));
    assert!(t.said("dragend s [text/plain] \"\" copyMove/copy"), "{:#?}", t.lines());
    assert!(!t.said(&format!("dentro {other}")), "{:#?}", t.lines());
}

#[test]
fn a_link_and_selected_text_drop_into_fields_and_moving_text_takes_it_away() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let body = r#"<a id=t href="/destino">enlace</a><textarea id=z></textarea><div id=x contenteditable></div>
<input id=i value="hola mundo" style="left:0;top:200px;width:300px;height:40px;font:20px monospace;padding:0">
<textarea id=o style="left:0;top:300px"></textarea>
<script>watch(['beforeinput', 'input']);</script>"#;
    let port = server(vec![("/", format!("{HEAD}{body}"))]);
    let mut t = open(port, "engine_child_entry", "", true);
    t.wait("listo");
    // El enlace lleva su direccion entera al campo de texto.
    t.start(50, 5);
    t.move_to(250, 50);
    t.wait("dragover z");
    t.up(250, 50);
    t.wait("dragend");
    t.p.test_eval(t.page, "say('valor ' + z.value)");
    t.wait(&format!("valor http://127.0.0.1:{port}/destino"));
    assert!(t.said("input z insertFromDrop"), "{:#?}", t.lines());
    // Y al editable.
    t.forget("editable-ya");
    t.down(50, 5);
    t.move_to(60, 5);
    t.wait_times("dragstart", 2);
    t.wait_times("drag t", 2);
    t.move_to(450, 50);
    t.wait("dragover x");
    t.up(450, 50);
    t.wait_times("dragend", 2);
    t.p.test_eval(t.page, "say('editable ' + x.textContent)");
    t.wait(&format!("editable http://127.0.0.1:{port}/destino"));
    // Lo seleccionado de un campo se mueve a otro.
    t.p.test_eval(t.page, "i.focus(); i.setSelectionRange(0, 4)");
    t.forget("elegido");
    t.down(15, 220);
    t.move_to(40, 220);
    t.wait("dragstart i");
    t.wait("drag i");
    t.move_to(50, 320);
    t.wait("dragover o");
    t.up(50, 320);
    t.wait_times("dragend", 3);
    t.p.test_eval(t.page, "say('quedan <' + i.value + '> y <' + o.value + '>')");
    t.wait("quedan < mundo> y <hola>");
    assert!(t.said("input i deleteByDrag"), "{:#?}", t.lines());
}

#[test]
fn a_page_that_cancels_delete_by_drag_keeps_the_text_that_would_move_away() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let body = r#"<div id=x contenteditable style="left:0;top:0;width:600px;font:20px monospace">abcd efgh ijkl</div>
<input id=i value="hola mundo" style="left:0;top:200px;width:300px;height:40px;font:20px monospace;padding:0">
<textarea id=o style="left:0;top:300px"></textarea>
<script>watch(['beforeinput', 'input']);
addEventListener('beforeinput', e => {
  if (e.inputType === 'deleteByDrag') { say('quitar ' + e.target.id + ' ' + e.data + ' ' + e.cancelable); e.preventDefault(); }
}, true);</script>"#;
    let mut t = tab(body);
    let select = "i.focus(); i.setSelectionRange(0, 4)";
    // De un campo a otro: el destino lo recibe y el origen lo conserva.
    t.p.test_eval(t.page, select);
    t.forget("elegido");
    t.down(15, 220);
    t.move_to(40, 220);
    t.wait("dragstart i");
    t.wait("drag i");
    t.move_to(50, 320);
    t.wait("dragover o");
    t.up(50, 320);
    t.wait("dragend i");
    t.p.test_eval(t.page, "say('quedan <' + i.value + '> y <' + o.value + '>')");
    t.wait("quedan <hola mundo> y <hola>");
    assert!(t.said("quitar i null true"), "{:#?}", t.lines());
    // Dentro del mismo campo, al final: entra donde se solto, sin contar con lo que no se quito.
    t.p.test_eval(t.page, select);
    t.forget("campo");
    t.down(15, 220);
    t.move_to(40, 220);
    t.wait_times("dragstart i", 2);
    t.wait_times("drag i", 2);
    t.move_to(290, 220);
    t.wait("dragover i");
    t.up(290, 220);
    t.wait_times("dragend i", 2);
    t.p.test_eval(t.page, "say('mismo <' + i.value + '>')");
    t.wait("mismo <hola mundohola>");
    // Y lo mismo en un editable.
    t.p.test_eval(t.page, "x.focus(); getSelection().setBaseAndExtent(x.firstChild, 0, x.firstChild, 4)");
    t.forget("editable");
    t.down(15, 12);
    t.move_to(40, 12);
    t.wait("dragstart x");
    t.wait("drag x");
    t.move_to(590, 12);
    t.wait("dragover x");
    t.up(590, 12);
    t.wait("dragend x");
    t.p.test_eval(t.page, "say('editable <' + x.textContent + '>')");
    t.wait("editable <abcd efgh ijklabcd>");
    assert!(t.said("quitar x null true"), "{:#?}", t.lines());
    assert!(!t.lines().iter().any(|l| l.contains("input i deleteByDrag") && !l.contains("beforeinput")), "{:#?}", t.lines());
}

#[test]
fn dragging_near_the_edge_scrolls() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let mut t = tab(&format!("{BOXES}<div style=\"top:2000px\"></div><script>addEventListener('scroll', () => say('baja ' + (scrollY > 100)))</script>"));
    t.start(50, 50);
    // Quieto junto al borde de abajo sigue bajando.
    t.move_to(250, 395);
    t.wait("baja true");
    t.up(250, 395);
    t.wait("dragend");
}

#[test]
fn without_a_provider_nothing_is_dragged() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server(vec![("/", format!("{HEAD}{BOXES}"))]);
    let mut t = open(port, "engine_child_entry", "", false);
    t.wait("listo");
    t.down(50, 50);
    t.move_to(80, 50);
    t.up(80, 50);
    t.fence("soltado");
    // Como un arrastre que se cancela nada mas empezar: ni sesion (`drag`, `dragover`), ni
    // `mouseup`, ni clic.
    // Lo que dice la pagina, sin el origen que antepone la consola.
    let said: Vec<String> = t.lines().iter().filter_map(|l| l.split_once("/:6 ").map(|s| s.1.to_string())).collect();
    let seen: Vec<&str> = said.iter().map(String::as_str).skip_while(|l| *l != "listo").skip(1).collect();
    let expected = ["dragstart s [] \"\" uninitialized/none", "pointercancel s", "dragend s [text/plain] \"\" copyMove/none", "soltado"];
    assert_eq!(seen, expected);
    // Sin moverse, o menos de lo que hace un arrastre, es un clic.
    for (n, x) in [(1, 50), (2, 53)] {
        t.forget(&format!("otra {n}"));
        t.down(50, 50);
        t.move_to(x, 50);
        t.up(x, 50);
        t.wait_times("click s", n);
        t.wait_times("mouseup s", n);
    }
    assert_eq!(t.lines().iter().filter(|l| l.contains(" drag") || l.contains(" pointercancel")).count(), 3, "{:#?}", t.lines());
}

/// Un renderer comprometido dice que arrastra: sin pulsacion, dos veces con una, contesta lo que
/// no se le pregunto o un efecto que no dejo, o no contesta.
#[test]
fn the_browser_only_believes_a_drag_it_saw_start() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let port = server(vec![("/", "<!doctype html><title>x</title>".to_string())]);
    let mut t = open(port, "hostile_child_entry", "sin_pulsacion", true);
    // Sin pulsacion: solo un `End` sin efecto.
    t.wait("fin 0");
    assert!(!t.said("paso"), "{:?}", t.lines());

    let mut t = open(port, "hostile_child_entry", "mentiras", true);
    t.wait("esperando");
    t.down(50, 50);
    // Pide dos con la misma pulsacion, contesta a lo que no se le pregunto y con un efecto que no
    // dejo: al soltar no hay nada.
    t.wait("paso 1 [text/plain=]");
    t.wait("paso 3 ");
    t.up(50, 50);
    t.wait("fin 0");
    assert!(!t.said("soltar"), "{:?}", t.lines());

    // Con el boton aun abajo, la pulsacion ya esta gastada: otra peticion no empieza nada.
    let mut t = open(port, "hostile_child_entry", "repite", true);
    t.wait("esperando");
    t.down(50, 50);
    t.wait("paso 1 ");
    t.p.input(t.page, InputEvent::Key { key: 0x1B, scancode: 1, pressed: true, repeat: false, mods: Modifiers::default(), ask: 0 });
    t.wait("fin 0 de nuevo");

    // Uno que no contesta: soltar cancela al segundo.
    let mut t = open(port, "hostile_child_entry", "mudo", true);
    t.wait("esperando");
    t.down(50, 50);
    t.wait("paso 1");
    t.up(50, 50);
    t.wait("fin 0");
    assert!(t.said("sale") && !t.said("soltar"), "{:?}", t.lines());
}

fn hostile_main() -> ! {
    if sandbox::verify_current().is_err() {
        std::process::exit(2);
    }
    let chan = sandbox::child_channel(sillar::renderer::channel_limits()).unwrap();
    let scenario = std::env::var("SILLAR_HOSTIL_ARRASTRE").unwrap_or_default();
    let send = |m: &ToBrowser| chan.send(&m.encode()).is_ok();
    send(&ToBrowser::Hello { version: sillar_protocol::PROTOCOL_VERSION });
    let (mut page, mut doc) = (0, 0);
    while let Ok(b) = chan.recv() {
        match ToRenderer::decode(&b) {
            Ok(ToRenderer::CreatePage { page: p, .. }) => page = p,
            Ok(ToRenderer::LoadDocument { doc: d, .. }) => {
                doc = d;
                break;
            }
            Ok(_) => {}
            Err(_) => std::process::exit(7),
        }
    }
    let say = |text: String| {
        send(&ToBrowser::Console { page, doc, level: ConsoleLevel::Log, message: text, source: String::new(), line: 0 });
    };
    let drag = |ask| {
        send(&ToBrowser::Drag { page, doc, ask });
    };
    let start = || {
        let items = vec![DragItem { kind: "text/plain".into(), data: "mio".into() }];
        drag(DragAsk::Start { items, allowed: 1, movable: false });
    };
    if scenario == "sin_pulsacion" {
        start();
    } else {
        say("esperando".into());
    }
    let mut ends = 0;
    while let Ok(b) = chan.recv() {
        match ToRenderer::decode(&b) {
            Ok(ToRenderer::Input { event: InputEvent::MouseDown { .. }, .. }) => {
                start();
                start();
            }
            Ok(ToRenderer::Drag { tell, .. }) => match tell {
                DragTell::Step { seq, items, .. } => {
                    let kinds: Vec<String> = items.iter().map(|i| format!("{}={}", i.kind, i.data)).collect();
                    say(format!("paso {seq} {kinds:?}").replace('"', ""));
                    if scenario == "mentiras" {
                        // Lo que no se pregunto, y despues un efecto que no dejo (mover).
                        drag(DragAsk::Answer { seq: seq + 7, effect: 1 });
                        drag(DragAsk::Answer { seq, effect: 3 });
                    }
                }
                DragTell::Leave {} => say("sale".into()),
                DragTell::Drop { .. } => say("soltar".into()),
                DragTell::End { effect, .. } => {
                    ends += 1;
                    say(if ends > 1 { format!("fin {effect} de nuevo") } else { format!("fin {effect}") });
                    if scenario == "repite" && ends == 1 {
                        start();
                    }
                }
            },
            Ok(ToRenderer::Ping { seq }) => {
                send(&ToBrowser::Pong { seq });
            }
            Ok(ToRenderer::Shutdown {}) | Err(_) => break,
            Ok(_) => {}
        }
    }
    std::process::exit(0);
}
