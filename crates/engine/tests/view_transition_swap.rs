//! Transiciones de vista entre documentos (css-view-transitions-2): lo que hace el que se va
//! (`pageswap` con su `ViewTransition`, el paso de renderizado y la captura) y lo que se suelta en
//! el que llega. Que la navegacion las admita lo decide el navegador.

#![forbid(unsafe_code)]

mod common;

use common::{Test, has_fill};
use rsm_gfx::{Color, DisplayList};
use rsm_view_transition::Captured;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

const RULE: &str = "<style>@view-transition { navigation: auto; types: slide }
#box { view-transition-name: box; width: 100px; height: 80px; background: rgb(255, 0, 0) }</style>";

const TOLD: &str = "<script>
const told = (vt) => {
  for (const n of ['ready', 'updateCallbackDone', 'finished']) {
    vt[n].then(() => console.log(n), e => console.log(`${n} ${e.name}`));
  }
};
addEventListener('pagehide', () => console.log('pagehide'));
</script>";

fn loaded(page: &str) -> Test {
    let mut t = Test::scripted();
    t.load(page);
    frames(&mut t);
    t
}

fn frames(t: &mut Test) {
    for _ in 0..3 {
        t.tick(20);
        t.paint();
    }
}

/// La navegacion que admite transicion.
fn leave(t: &mut Test) -> Option<Captured> {
    t.page.swap_with_transition(&mut t.host, 0, None)
}

fn logs(t: &Test) -> Vec<String> {
    t.logs().iter().map(|s| s.to_string()).collect()
}

fn names(c: &Captured) -> Vec<&str> {
    c.old.iter().map(|(n, _)| &*n.name).collect()
}

#[test]
fn what_is_captured_comes_after_a_whole_rendering_step() {
    let mut t = loaded(&format!(
        "{RULE}<div id=box></div><script>
addEventListener('pageswap', e => {{
  const vt = e.viewTransition;
  console.log(`swap ${{vt.constructor.name}} ${{[...vt.types]}} ${{document.documentElement.matches(':active-view-transition-type(slide)')}}`);
  requestAnimationFrame(() => {{ box.style.background = 'rgb(0, 255, 0)'; console.log('frame'); }});
}});
addEventListener('pagehide', () => console.log('pagehide'));
</script>"
    ));
    let captured = leave(&mut t).expect("con @view-transition hay captura");
    assert_eq!(logs(&t), ["swap ViewTransition slide true", "frame"]);
    assert_eq!(names(&captured), ["root", "box"]);
    assert_eq!(captured.origin, "https://example.test");
    // Lo que cambio en el fotograma pedido en `pageswap` sale en la captura.
    let boxed = &captured.old[1].1;
    assert!(has_fill(&boxed.list, Color::rgb(0, 255, 0)) && !has_fill(&boxed.list, Color::rgb(255, 0, 0)));
    assert_eq!((boxed.place.width, boxed.place.height), (100.0, 80.0));
    // Al descargarlo, `pageswap` no se repite.
    t.page.unload_document(&mut t.host);
    assert_eq!(logs(&t), ["swap ViewTransition slide true", "frame", "pagehide"]);
}

#[test]
fn a_page_without_listeners_is_captured_too_and_without_the_rule_nothing_happens() {
    let mut t = loaded(&format!("{RULE}<div id=box></div>"));
    let captured = leave(&mut t).expect("la regla basta");
    assert_eq!(names(&captured), ["root", "box"]);
    for rule in ["", "<style>@view-transition { navigation: none }</style>", "<style>@media print { @view-transition { navigation: auto } }</style>"] {
        let mut t = loaded(&format!(
            "{rule}<p>x</p><script>addEventListener('pageswap', e => console.log(`swap ${{e.viewTransition}}`));
requestAnimationFrame(() => console.log('frame'));</script>"
        ));
        let before = logs(&t);
        assert!(leave(&mut t).is_none(), "{rule}");
        // Ni `pageswap` ni paso de renderizado hasta que se descarga.
        assert_eq!(logs(&t), before, "{rule}");
        t.page.unload_document(&mut t.host);
        assert_eq!(logs(&t).last().map(String::as_str), Some("swap null"), "{rule}");
    }
}

#[test]
fn skipping_it_in_pageswap_goes_on_without_capturing() {
    let mut t = loaded(&format!(
        "{RULE}{TOLD}<div id=box></div><script>
addEventListener('pageswap', e => {{
  told(e.viewTransition);
  requestAnimationFrame(() => console.log('frame'));
  e.viewTransition.skipTransition();
}});
</script>"
    ));
    assert!(leave(&mut t).is_none());
    assert_eq!(logs(&t), ["ready AbortError"]);
    // Si el documento sigue (volvio de la cache o no llego a irse), lo demas se cumple.
    frames(&mut t);
    let after = logs(&t);
    for said in ["updateCallbackDone", "finished"] {
        assert!(after.iter().any(|l| l == said), "{said}: {after:?}");
    }
}

#[test]
fn one_of_the_same_document_started_after_pageswap_does_not_start() {
    let mut t = loaded(&format!(
        "{RULE}{TOLD}<div id=box></div><script>
addEventListener('pageswap', e => {{
  document.startViewTransition(() => console.log('cambio')).ready.catch(x => console.log(`otra ${{x.name}}`));
}});
</script>"
    ));
    assert_eq!(names(&leave(&mut t).expect("la de la navegacion sigue")), ["root", "box"]);
    assert!(logs(&t).contains(&"otra InvalidStateError".to_string()), "{:?}", logs(&t));
}

#[test]
fn a_running_transition_of_the_document_is_skipped() {
    let mut t = loaded(&format!("{RULE}<div id=box></div>"));
    // Pedida y aun sin capturar.
    t.js("var running = document.startViewTransition(); running.ready.catch(x => console.log(`antes ${x.name}`))");
    assert!(leave(&mut t).is_some());
    assert!(logs(&t).contains(&"antes AbortError".to_string()), "{:?}", logs(&t));
}

#[test]
fn a_capture_that_cannot_be_made_ends_the_transition() {
    let twice = "<div style='view-transition-name: a'>1</div><div style='view-transition-name: a'>2</div>";
    // Cinco cajas de 3,7 Mpx pasan del tope de 16.
    let huge: String = (0..5).map(|i| format!("<div style='view-transition-name: g{i}; width: 3000px; height: 1200px'></div>")).collect();
    for body in [twice, &huge] {
        let mut t = loaded(&format!("{RULE}{TOLD}{body}<script>addEventListener('pageswap', e => told(e.viewTransition));</script>"));
        assert!(leave(&mut t).is_none());
        assert!(logs(&t).contains(&"ready InvalidStateError".to_string()), "{:?}", logs(&t));
    }
}

#[test]
fn hidden_in_the_back_forward_cache_the_old_one_is_skipped() {
    let mut t = loaded(&format!("{RULE}{TOLD}<div id=box></div><script>addEventListener('pageswap', e => told(e.viewTransition));</script>"));
    assert!(leave(&mut t).is_some());
    assert_eq!(logs(&t), [] as [&str; 0]);
    assert!(t.page.freeze(&mut t.host));
    t.page.thaw(&mut t.host);
    frames(&mut t);
    let after = logs(&t);
    for said in ["pagehide", "ready InvalidStateError", "updateCallbackDone", "finished"] {
        assert!(after.iter().any(|l| l == said), "{said}: {after:?}");
    }
    assert_eq!(t.js("document.documentElement.matches(':active-view-transition')"), "false");
}

/// La captura de una pagina de `https://example.test` con un elemento con nombre.
fn capture() -> Captured {
    leave(&mut loaded(&format!("{RULE}<div id=box></div>"))).expect("hay captura")
}

/// El plazo de salida es uno para todo: `pageswap`, el paso de la captura y lo que venga despues.
#[test]
fn leaving_with_a_transition_takes_no_longer_than_without_it() {
    for script in [
        "addEventListener('pageswap', () => { console.log('dentro'); for (;;) {} })",
        "addEventListener('pageswap', () => requestAnimationFrame(() => { console.log('dentro'); for (;;) {} }))",
    ] {
        let mut t = loaded(&format!(
            "<!DOCTYPE html><style>@view-transition {{ navigation: auto }}</style><script>{script}; addEventListener('pagehide', () => console.log('nunca'))</script>"
        ));
        let started = Instant::now();
        t.page.swap_with_transition(&mut t.host, 0, None);
        t.page.unload_document(&mut t.host);
        assert!(started.elapsed() < Duration::from_millis(900), "{:?}", started.elapsed());
        assert_eq!(t.logs(), ["dentro"], "{script}");
        assert_eq!(t.errors().iter().filter(|e| e.contains("exceeded its time budget")).count(), 1, "{:?}", t.errors());
        t.load("<!DOCTYPE html><script>console.log('siguiente')</script>");
        assert!(t.logs().contains(&"siguiente"), "{:?}", t.logs());
    }
}

/// La captura y un testigo de su memoria: deja de haberla cuando nadie la guarda.
fn watched(c: Captured) -> (Captured, Weak<DisplayList>) {
    let kept = Arc::downgrade(&c.old[0].1.list);
    (c, kept)
}

#[test]
fn the_new_document_lets_go_of_the_capture() {
    const URL: &str = "https://example.test/next";
    let page = b"<!DOCTYPE html><script>addEventListener('pagereveal', () => console.log('reveal'))</script><p>y</p>";
    let mut t = Test::scripted();
    t.send_document(URL, "text/html", page);
    let (captured, kept) = watched(capture());
    assert!(captured.bytes() > 0);
    t.page.set_inbound_transition(captured);
    assert!(kept.upgrade().is_some());
    t.settle();
    frames(&mut t);
    assert_eq!((logs(&t), kept.upgrade().is_some()), (vec!["reveal".to_string()], false));
    // Ya ensenado y sin usarla, a los cuatro segundos.
    let (captured, kept) = watched(capture());
    t.page.set_inbound_transition(captured);
    t.tick(3900);
    assert!(kept.upgrade().is_some());
    t.tick(200);
    assert!(kept.upgrade().is_none());
    // Oculto, sin esperar.
    let (captured, kept) = watched(capture());
    t.page.set_inbound_transition(captured);
    t.page.set_visible(&mut t.host, false);
    t.tick(20);
    assert!(kept.upgrade().is_none());
}

#[test]
fn a_document_of_another_origin_is_not_given_the_capture() {
    for url in ["https://other.test/next", "http://example.test/next", "https://example.test:444/next", "data:text/html,<p>y"] {
        let mut t = Test::scripted();
        t.send_document(url, "text/html", b"<p>y</p>");
        let (captured, kept) = watched(capture());
        t.page.set_inbound_transition(captured);
        assert!(kept.upgrade().is_none(), "{url}");
    }
    // Ni uno en una caja de arena sin `allow-same-origin`, aunque la URL sea la misma.
    let mut t = Test::scripted();
    t.page.set_sandbox(true, false);
    t.send_document("https://example.test/next", "text/html", b"<p>y</p>");
    let (captured, kept) = watched(capture());
    t.page.set_inbound_transition(captured);
    assert!(kept.upgrade().is_none());
}
