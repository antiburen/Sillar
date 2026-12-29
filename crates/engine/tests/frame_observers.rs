//! `ResizeObserver` e `IntersectionObserver` creados dentro del documento en blanco de un marco:
//! entregan en el paso de "actualizar el renderizado" de la pagina, en el orden de HTML.
#![forbid(unsafe_code)]

mod common;

use common::Test;

/// Lo que corre en la ventana de cada marco: observar `ids` y contarlo en la de la pagina.
const WATCH: &str = "function watch(win, name, ids) {
  const s = win.document.createElement('script');
  s.textContent = `(() => { const page = window.top;
    const ro = new ResizeObserver(l => l.forEach(e => page.log.push('${name}-ro ' + e.target.id + ' ' + e.contentRect.width + 'x' + e.contentRect.height)));
    const io = new IntersectionObserver(l => l.forEach(e => page.log.push('${name}-io ' + e.target.id + ' ' + e.isIntersecting)));
    for (const id of ${JSON.stringify(ids)}) { ro.observe(document.getElementById(id)); io.observe(document.getElementById(id)); } })()`;
  win.document.body.append(s);
}
function frame(doc, before, id, style) {
  const f = doc.createElement('iframe');
  f.id = id;
  f.style.cssText = 'border:0;' + style;
  doc.body.insertBefore(f, before);
  f.contentDocument.body.style.margin = '0';
  return f;
}";

fn load() -> Test {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body style='margin:0'><div id=t style='width:40px;height:10px'></div>");
    t.js(WATCH);
    t.js("var log = [];
          var f = frame(document, null, 'f', 'width:300px;height:200px'), d = f.contentDocument;
          d.body.innerHTML = '<div id=a style=\"width:50px;height:20px\"></div><div id=b style=\"width:50%;height:5px\"></div><div style=\"height:1000px\"></div>';
          var g = frame(d, d.body.firstChild, 'g', 'width:100px;height:50px;position:fixed;left:150px;top:0');
          g.contentDocument.body.innerHTML = '<div id=n style=\"width:7px;height:7px\"></div>';
          watch(g.contentWindow, 'nieto', ['n']);
          watch(f.contentWindow, 'marco', ['a', 'b']);
          // Un marco creado despues pero antes en el documento.
          var h = frame(document, f, 'h', 'width:80px;height:40px');
          h.contentDocument.body.innerHTML = '<div id=m style=\"width:9px;height:9px\"></div>';
          watch(h.contentWindow, 'antes', ['m']);
          watch(window, 'pagina', ['t']); 0");
    t
}

/// Los fotogramas de una vuelta, pintando como un anfitrion, y lo que se conto en ellos.
fn told(t: &mut Test) -> String {
    for _ in 0..6 {
        t.tick(50);
        t.paint();
    }
    t.js("log.splice(0).join(' | ')")
}

fn after(t: &mut Test, change: &str) -> String {
    t.js(&format!("{change}; 0"));
    told(t)
}

#[test]
fn observers_of_a_blank_frame_deliver_in_document_order() {
    let mut t = load();
    // Primero los de tamano de todos los documentos y despues los de interseccion; en cada tanda,
    // quien contiene antes que lo contenido y los hermanos por su orden en el documento.
    assert_eq!(
        told(&mut t),
        "pagina-ro t 40x10 | antes-ro m 9x9 | marco-ro a 50x20 | marco-ro b 142.5x5 | nieto-ro n 7x7 \
         | pagina-io t true | antes-io m true | marco-io a true | marco-io b true | nieto-io n true"
    );
    assert_eq!(told(&mut t), "");
}

#[test]
fn changes_inside_the_frame_or_around_it_are_told() {
    let mut t = load();
    told(&mut t);
    // Lo cambia el propio script del marco.
    let inside = "const s = d.createElement('script'); s.textContent = \"document.getElementById('a').style.width = '60px'\"; d.body.append(s)";
    assert_eq!(after(&mut t, inside), "marco-ro a 60x20");
    // La pagina cambia el marco, o lo que hay dentro de el.
    assert_eq!(after(&mut t, "f.style.width = '200px'"), "marco-ro b 92.5x5");
    assert_eq!(after(&mut t, "d.getElementById('a').style.height = '30px'"), "marco-ro a 60x30");
    // Se desplaza el marco.
    assert_eq!(after(&mut t, "f.contentWindow.scrollTo(0, 500)"), "marco-io a false | marco-io b false");
    assert_eq!(after(&mut t, "f.contentWindow.scrollTo(0, 0)"), "marco-io a true | marco-io b true");
    // Fuera del documento ya no se le cuenta nada, ni a el ni a lo suyo.
    assert_eq!(after(&mut t, "f.remove()"), "");
    assert_eq!(t.errors(), Vec::<&str>::new());
}

/// Sin `root`, la raiz es el viewport de la pestana: un marco que queda fuera de el no tiene
/// nada a la vista, y `rootMargin` y `rootBounds` son los de la pestana.
#[test]
fn the_implicit_root_of_a_blank_frame_is_the_viewport_of_the_page() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body style='margin:0;overflow:hidden'><div style='height:6000px'></div>");
    t.js(WATCH);
    t.js("var log = [];
          var f = frame(document, null, 'f', 'position:absolute;top:2000px;left:0;width:300px;height:200px'), d = f.contentDocument;
          d.body.innerHTML = '<div id=a style=\"width:50px;height:20px\"></div>';
          const s = d.createElement('script');
          s.textContent = `for (const [name, options] of [['plano', {}], ['margen', { rootMargin: '1500px' }]]) {
            new IntersectionObserver(l => l.forEach(e => window.top.log.push(name + ' ' + e.isIntersecting + ' '
              + (e.rootBounds && e.rootBounds.width + 'x' + e.rootBounds.height))), options).observe(document.getElementById('a'));
          }`;
          d.body.append(s); 0");
    assert_eq!(told(&mut t), "plano false 800x600 | margen true 3800x3600");
    assert_eq!(after(&mut t, "scrollTo(0, 1500)"), "plano true 800x600");
    assert_eq!(after(&mut t, "scrollTo(0, 0)"), "plano false 800x600");
    assert_eq!(t.errors(), Vec::<&str>::new());
}

#[test]
fn observers_measure_elements_of_another_document_of_the_same_origin() {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load("<!DOCTYPE html><body style='margin:0'><div id=t style='width:40px;height:10px'></div>");
    t.js(WATCH);
    t.js("var log = [];
          var f = frame(document, null, 'f', 'width:300px;height:200px'), d = f.contentDocument;
          d.body.innerHTML = '<div id=a style=\"width:50%;height:20px\"></div><div style=\"height:1000px\"></div><div id=z style=\"width:5px;height:5px\"></div>';
          var a = d.getElementById('a'), z = d.getElementById('z'), mine = document.getElementById('t');
          var ro = new ResizeObserver(l => l.forEach(e => log.push('ro ' + e.target.id + ' ' + e.contentRect.width + ' ' + (e instanceof ResizeObserverEntry))));
          var io = new IntersectionObserver(l => l.forEach(e => log.push('io ' + e.target.id + ' ' + e.isIntersecting + ' ' + e.boundingClientRect.width + ' ' + (e instanceof IntersectionObserverEntry))));
          ro.observe(a); io.observe(a); io.observe(z);
          var whole = (n, root, el) => new IntersectionObserver((l, o) => { log.push(n + ' ' + l[0].isIntersecting + ' ' + l[0].rootBounds.width); o.disconnect(); }, { root }).observe(el);
          whole('own document', document, mine); whole('frame document', d, a); whole('other document', document, a);
          var s = d.createElement('script');
          s.textContent = 'new ResizeObserver(l => window.top.log.push(\"inside ro \" + l[0].contentRect.width)).observe(window.top.document.getElementById(\"t\"))';
          d.body.append(s); 0");
    assert_eq!(
        told(&mut t),
        "inside ro 40 | ro a 142.5 true | own document true 800 | io a true 142.5 true | io z false 5 true | frame document true 285 | other document false 0"
    );
    assert_eq!(after(&mut t, "f.style.width = '200px'"), "ro a 92.5 true");
    assert_eq!(after(&mut t, "f.contentWindow.scrollTo(0, 900)"), "io a false 92.5 true | io z true 5 true");
    assert_eq!(after(&mut t, "ro.unobserve(a); io.disconnect(); f.style.width = '300px'; f.contentWindow.scrollTo(0, 0)"), "");
    assert_eq!(t.errors(), Vec::<&str>::new());
}
