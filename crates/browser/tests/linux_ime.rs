//! Linux, de extremo a extremo: con un metodo de entrada en el compositor, nada de lo que se
//! escribe en una contrasena pasa por el, sea de la pagina o del navegador; y de lo demas sabe el
//! texto de alrededor y puede borrarlo. Ver `desktop`.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

mod desktop;

use sillar_compositor::Request;
use std::sync::{Arc, Mutex};

const PAGE: &str = "<!doctype html><meta charset=utf-8><title>cargando</title>
<style>body{margin:0}input,div,iframe{position:absolute;left:20px;width:300px;height:36px;margin:0;border:0;padding:0;font:20px monospace}</style>
<input id=u style=top:0><input id=p type=password style=top:44px><input id=c style=top:88px>
<div id=s style=top:132px></div><iframe id=f style=top:176px srcdoc='<input id=i type=password>'></iframe>
<iframe id=g style=top:220px src=/marco></iframe>
<div id=m contenteditable style='top:264px;-webkit-text-security:disc'></div>
<div id=e contenteditable style=top:308px></div><input id=t style=top:352px>
<script>
const root = s.attachShadow({mode: 'closed'});
root.innerHTML = '<input type=password>';
const h = root.firstChild;
const frame = () => new Promise(r => requestAnimationFrame(r));
let inner = '', ready;
onmessage = m => { if (m.data === 'listo') ready(); else inner = m.data; };
// Dos fotogramas despues de enfocar, el navegador ya sabe que campo es: entonces se teclea.
async function type(step, text, value) {
  await frame(); await frame();
  document.title = 'teclea:' + step + ':' + text;
  while (!value().includes(text)) await frame();
}
const regains = () => new Promise(r => addEventListener('focus', r, {once: true}));
onload = async () => {
  u.focus(); await type(1, 'a', () => u.value);
  p.focus(); await type(2, 'h', () => p.value);
  u.focus(); await type(3, 'b', () => u.value);
  c.focus(); await type(4, 'c', () => c.value);
  c.type = 'password'; await type(5, 'i', () => c.value);
  c.type = 'text'; await type(6, 'j', () => c.value);
  h.focus(); await type(7, 'k', () => h.value);
  const i = f.contentDocument.getElementById('i');
  i.focus(); await type(8, 'l', () => i.value);
  await new Promise(r => { ready = r; g.contentWindow.postMessage('foco', '*'); });
  await type(9, 'm', () => inner);
  window.focus(); m.focus(); getSelection().collapse(m, 0); await type(10, 'n', () => m.textContent);
  e.focus(); getSelection().collapse(e, 0); await type(11, 'd', () => e.textContent);
  t.focus(); await type(12, 'e', () => t.value);
  t.style.webkitTextSecurity = 'disc'; await type(13, 'o', () => t.value);
  // Se va a la barra de direcciones y se vuelve con Escape.
  p.focus(); await frame(); await frame();
  let back = regains(); document.title = 'barra'; await back;
  await type(15, 'p', () => p.value);
  // Otra pestana y vuelta.
  back = regains(); document.title = 'pestana'; await back;
  await type(16, 'q', () => p.value);
  // El metodo de entrada borra junto al cursor, en un campo y en un editable; en una contrasena, no.
  const seen = [];
  for (const k of ['beforeinput', 'input']) addEventListener(k, x => seen.push(k + ' ' + x.inputType));
  const erase = async (step, text, done) => {
    await frame(); await frame();
    document.title = 'teclea:' + step + ':' + text;
    while (!done()) await frame();
  };
  u.focus(); u.setSelectionRange(2, 2); await erase(24, '<', () => u.value === 'a');
  e.focus(); getSelection().collapse(e.firstChild, 1); await erase(25, '<', () => e.textContent === '');
  const two = 'beforeinput deleteContentBackward,input deleteContentBackward';
  if (seen.join() !== two + ',' + two) { document.title = 'sucesos ' + seen.join(); return; }
  p.focus(); await erase(26, '<x', () => p.value.endsWith('x'));
  if (p.value !== 'hpqx') { document.title = 'borrada ' + p.value; return; }
  document.title = 'marcos-hechos';
};
</script>";

const FRAME: &str = "<!doctype html><meta charset=utf-8><input id=i type=password style='width:200px'><script>
i.oninput = () => parent.postMessage(i.value, '*');
onmessage = () => { window.focus(); i.focus(); parent.postMessage('listo', '*'); };
</script>";

/// Sin marcos, que no dejan guardar la pagina en la cache de ida y vuelta. Con `?normal`, el campo
/// con el foco no es la contrasena, y al volver tiene que recuperar el metodo de entrada.
const CACHED: &str = "<!doctype html><meta charset=utf-8><title>cargando</title><input id=p type=password><input id=n><script>
const [field, first, again, mark] = location.search ? [n, '21:v', '23:w', 'normal'] : [p, '17:s', '19:r', 'secreta'];
const frame = () => new Promise(r => requestAnimationFrame(r));
async function type(step) {
  await frame(); await frame();
  document.title = 'teclea:' + step;
  while (!field.value.includes(step.slice(-1))) await frame();
}
onload = async () => { field.focus(); await receives(); await type(first); document.title = 'guardable-' + mark; };
onpageshow = async m => {
  if (!m.persisted) return;
  await receives();
  await type(again);
  document.title = 'vuelta-' + mark;
};
</script>";

/// Pide el paso de su consulta y, tecleado, vuelve atras.
const OTHER: &str = "<!doctype html><meta charset=utf-8><title>otra</title><input id=o><script>
onload = async () => {
  o.focus();
  await receives();
  requestAnimationFrame(() => requestAnimationFrame(() => document.title = 'teclea:' + location.search.slice(1)));
  o.oninput = () => history.back();
};
</script>";

#[test]
fn nothing_typed_in_a_password_reaches_the_input_method() {
    let port = desktop::serve(Arc::new(|target: &str, head: &str| match target {
        "/" => desktop::page(PAGE),
        "/marco" => desktop::page(FRAME),
        "/otra?18:g" | "/otra?22:t" => desktop::probing(OTHER),
        "/cache" | "/cache?normal" => desktop::probing(CACHED),
        // Usuario `u` y contrasena `z`.
        "/privado" if head.contains("Basic dTp6") => desktop::page("<!doctype html><title>dentro</title>"),
        "/privado" => ("401 Unauthorized", "WWW-Authenticate: Basic realm=\"x\"\r\n".into(), Vec::new()),
        _ => desktop::not_found(),
    }));
    let guion = format!(
        "esperar_titulo barra 600\n\
         tecla ctrl+l\nmarca teclea:14:f^^\n\
         esperar_titulo pestana 300\n\
         tecla ctrl+t\nesperar_carga\ntecla ctrl+w\n\
         esperar_titulo marcos-hechos 300\n\
         navegar http://127.0.0.1:{port}/cache\n\
         esperar_titulo guardable-secreta 300\n\
         navegar http://127.0.0.1:{port}/otra?18:g\n\
         esperar_titulo vuelta-secreta 300\n\
         navegar http://127.0.0.1:{port}/cache?normal\n\
         esperar_titulo guardable-normal 300\n\
         navegar http://127.0.0.1:{port}/otra?22:t\n\
         esperar_titulo vuelta-normal 300\n\
         navegar http://127.0.0.1:{port}/privado\n\
         esperar_dialogo 120\nreloj 1000\nmarca teclea:20:u>z!\n\
         esperar_titulo dentro 300\ncerrar_ventana\n"
    );
    let sandbox = desktop::Sandbox::new("ime");
    let heard = Arc::new(Mutex::new(desktop::Heard::default()));
    let script = desktop::input_method(Arc::clone(&heard));
    sandbox.browse(&format!("http://127.0.0.1:{port}/"), &guion, &["zwp_text_input_manager_v3"], script, &[]);
    let heard = heard.lock().unwrap();
    // De lo que no es contrasena se lo lleva todo, y de las contrasenas nada: `h`, `i`, `j` (una que
    // la pagina muestra despues como texto), `k` (en una sombra), `l` y `m` (en marcos), `n` y `o`
    // (texto tapado), `p`, `q` y `r` (al volver de la barra, de otra pestana y de la cache), `s` y
    // `z` (la del navegador).
    assert_eq!(heard.taken, "abcdefgvtwu", "{heard:?}");
    assert_eq!(heard.steps.len(), 26, "{heard:?}");
    let secret = |t: &String| t.chars().any(|c| "hijklmnopqrsxz".contains(c));
    assert!(!heard.surrounding.iter().any(secret), "{:?}", heard.surrounding);
    // Del texto de una pagina se le dice lo que hay, y de la barra de direcciones (`f`), nada: ni lo
    // de la pagina que tenia el teclado antes.
    let around = |c| heard.around_taken[heard.taken.find(c).unwrap()].as_deref();
    assert_eq!((around('b'), around('f')), (Some("a"), None), "{heard:?}");
    let _ = std::fs::remove_dir_all(&sandbox.0);
}

const FIELD: &str = "<!doctype html><meta charset=utf-8><title>cargando</title><input id=m type=email><input id=p type=password><script>
const frame = () => new Promise(r => requestAnimationFrame(r));
const said = async title => { await frame(); await frame(); document.title = title; };
onload = async () => {
  m.value = location.search.slice(1);
  await receives();
  m.focus();
  m.oninput = async () => {
    if (!m.value.endsWith('x')) return;
    if (location.search === '?privado') { p.focus(); await said('clave'); } else { await said('escrito'); }
  };
  said('listo');
};
</script>";

/// Lo que llego al metodo de entrada en cada ventana: la normal y la de incognito.
#[derive(Default, Debug)]
struct Told {
    content: [Vec<(u32, u32)>; 2],
    surrounding: [Vec<String>; 2],
}

/// Lleva el foco del texto a la ventana mas nueva cuando la ventana se titula `incognito` y, en
/// cuanto se activa en cada una, escribe una `x`.
fn watcher(told: Arc<Mutex<Told>>) -> sillar_compositor::Script {
    let (mut at, mut mapped, mut enabled, mut typed) = (0, false, false, false);
    Box::new(move |fake| {
        if !mapped && fake.requests.iter().any(|r| matches!(r, Request::Present { .. })) {
            mapped = true;
            desktop::give_keymap(fake);
            fake.text_focus(0, true);
        }
        for request in fake.requests.clone() {
            match request {
                Request::ImeEnable => enabled = true,
                Request::ImeContent(hint, purpose) => told.lock().unwrap().content[at].push((hint, purpose)),
                Request::ImeSurrounding(text, ..) => told.lock().unwrap().surrounding[at].push(text),
                Request::ImeCommit if enabled && !typed => {
                    typed = true;
                    fake.compose((0, 0), Some("x"), None);
                }
                Request::Title(title) if title.starts_with("sonda:") => desktop::probe(fake, &title),
                Request::Title(title) if title == "incognito" && at == 0 => {
                    let newest = fake.surfaces.iter().rposition(|s| s.mapped && !s.gone).unwrap();
                    fake.text_focus(0, false);
                    fake.text_focus(newest, true);
                    (at, enabled, typed) = (1, false, false);
                }
                _ => {}
            }
        }
    })
}

#[test]
fn incognito_marks_its_fields_and_keeps_the_text_around_the_cursor() {
    let port = desktop::serve(Arc::new(|target: &str, _: &str| match target.split('?').next() {
        Some("/") => desktop::probing(FIELD),
        _ => desktop::not_found(),
    }));
    let guion = format!(
        "esperar_titulo escrito 300\norden nueva_incognito\nventana 1\n\
         navegar http://127.0.0.1:{port}/?privado\nesperar_titulo listo 300\nmarca incognito\n\
         esperar_titulo clave 300\ntecla ctrl+l\ncerrar_ventana\nventana 0\ncerrar_ventana\n"
    );
    let sandbox = desktop::Sandbox::new("ime-incognito");
    let told = Arc::new(Mutex::new(Told::default()));
    sandbox.browse(&format!("http://127.0.0.1:{port}/?normal"), &guion, &["zwp_text_input_manager_v3"], watcher(Arc::clone(&told)), &[]);
    let told = told.lock().unwrap();
    // Correo (6) sin nada mas en la normal, y con el texto de alrededor.
    assert!(told.content[0].contains(&(0, 6)), "{told:?}");
    assert!(told.surrounding[0].iter().any(|t| t.starts_with("normal")), "{told:?}");
    // En incognito, sensible: el correo, la contrasena (tapada, 8) y la barra; y nada de su texto.
    for content in [(0x80, 6), (0xC0, 8), (0x80, 0)] {
        assert!(told.content[1].contains(&content), "{content:?} {told:?}");
    }
    assert!(told.content[1].iter().all(|c| c.0 & 0x80 != 0), "{told:?}");
    assert_eq!(told.surrounding[1], Vec::<String>::new(), "{told:?}");
    let _ = std::fs::remove_dir_all(&sandbox.0);
}
