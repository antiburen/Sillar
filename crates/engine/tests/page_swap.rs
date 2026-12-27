//! `pageswap`, `pagereveal` y `navigation.activation` (HTML, «deactivate a document», «reveal» y
//! «reactivate a document»). Lo que sabe el navegador del destino llega con `Page::swap` y
//! `Page::reactivation`.

#![forbid(unsafe_code)]

mod common;

use common::Test;
use sillar_webapi::{CoordOp, HistoryEntry, WindowRef, WindowState};

const PAGE: &str = "<!DOCTYPE html><script>
var frames = 0;
const where = u => new URL(u).pathname;
const told = a => a === null ? 'null' : [a.constructor.name, a.navigationType, a.from === navigation.currentEntry,
  where(a.entry.url), a.entry.key, a.entry.id, a.entry.index, a.entry instanceof NavigationHistoryEntry,
  a.entry === navigation.currentEntry].join();
addEventListener('pagereveal', e => console.log(`reveal ${e.constructor.name} ${e.viewTransition} ${e.isTrusted} ${e.bubbles} ${e.cancelable} frames=${frames}`));
requestAnimationFrame(() => frames++);
addEventListener('pageswap', e => console.log(`swap ${e.viewTransition} ${e.bubbles} ${e.cancelable} ${told(e.activation)}`));
for (const n of ['pageshow', 'pagehide']) addEventListener(n, e => console.log(`${n} ${e.persisted}`));
document.addEventListener('visibilitychange', () => console.log(document.visibilityState));
</script><p>x</p>";

fn entry(url: &str) -> HistoryEntry {
    HistoryEntry { key: "k2".into(), id: "i2".into(), url: url.into(), same_document: false, state: Vec::new() }
}

fn loaded(page: &str) -> Test {
    let mut t = Test::scripted();
    t.load(page);
    for _ in 0..3 {
        t.tick(20);
        t.paint();
    }
    t
}

/// Lo apuntado desde `since`.
fn after(t: &Test, since: usize) -> Vec<String> {
    t.logs()[since..].iter().map(|s| s.to_string()).collect()
}

fn url_of(t: &mut Test, path: &str) -> String {
    t.js(&format!("new URL('{path}', location.href).href"))
}

#[test]
fn a_document_is_revealed_once_before_its_first_animation_frame() {
    let mut t = loaded(PAGE);
    let reveals: Vec<_> = t.logs().iter().filter(|l| l.starts_with("reveal")).map(|s| s.to_string()).collect();
    assert_eq!(reveals, ["reveal PageRevealEvent null true false false frames=0"]);
    assert_eq!(t.js("frames"), "1");
    // Quien escucha tarde ya no se entera.
    t.js("addEventListener('pagereveal', () => console.log('tarde'))");
    for _ in 0..3 {
        t.tick(20);
    }
    assert!(!t.logs().contains(&"tarde"));
    // Tambien con el manejador de `<body>`.
    let mut t = loaded("<!DOCTYPE html><body onpagereveal=\"console.log('en body ' + event.type)\" onpageswap=\"console.log('en body ' + event.type)\"><p>x");
    assert_eq!(t.logs(), ["en body pagereveal"]);
    t.page.swap(0, None);
    t.page.unload_document(&mut t.host);
    assert_eq!(t.logs(), ["en body pagereveal", "en body pageswap"]);
}

#[test]
fn the_document_that_is_left_is_told_before_pagehide_where_it_goes() {
    for (kind, told) in [
        (0, "NavigationActivation,push,true,/b,k2,i2,-1,true,false"),
        (1, "NavigationActivation,replace,true,/b,k2,i2,-1,true,false"),
        // Al recargar, el destino es la entrada de ahora.
        (2, "NavigationActivation,reload,true,/dir/page.html,"),
        // Una entrada que el documento no tiene en su lista.
        (3, "NavigationActivation,traverse,true,/b,k2,i2,-1,true,false"),
    ] {
        let mut t = loaded(PAGE);
        let to = url_of(&mut t, "/b");
        let n = t.logs().len();
        t.page.swap(kind, Some(entry(&to)));
        assert_eq!(after(&t, n), Vec::<String>::new(), "nada hasta dejarlo");
        t.page.unload_document(&mut t.host);
        let got = after(&t, n);
        assert_eq!(got.len(), 3, "{got:?}");
        if kind == 2 {
            assert!(got[0].starts_with(&format!("swap null false false {told}")) && got[0].ends_with(",0,true,true"), "{got:?}");
        } else {
            assert_eq!(got[0], format!("swap null false false {told}"));
        }
        assert_eq!(got[1..], ["pagehide false", "hidden"]);
    }
}

#[test]
fn without_a_known_destination_the_activation_is_null_and_closing_tells_nothing() {
    let mut t = loaded(PAGE);
    let n = t.logs().len();
    t.page.swap(0, None);
    t.page.unload_document(&mut t.host);
    assert_eq!(after(&t, n), ["swap null false false null", "pagehide false", "hidden"]);
    // Cerrar la pestana o descartarla no es irse a otro documento.
    let mut t = loaded(PAGE);
    let n = t.logs().len();
    t.page.unload_document(&mut t.host);
    assert_eq!(after(&t, n), ["pagehide false", "hidden"]);
}

#[test]
fn a_document_kept_for_back_is_told_when_it_leaves_and_again_when_it_returns() {
    let mut t = loaded(PAGE);
    let to = url_of(&mut t, "/b");
    let n = t.logs().len();
    t.page.swap(0, Some(entry(&to)));
    assert!(t.page.freeze(&mut t.host));
    let got = after(&t, n);
    assert_eq!(got, ["swap null false false NavigationActivation,push,true,/b,k2,i2,-1,true,false", "pagehide true", "hidden"]);
    assert_eq!(t.js("navigation.activation === null || navigation.activation.navigationType"), "true");

    let here = HistoryEntry {
        key: t.js("navigation.currentEntry.key"),
        id: t.js("navigation.currentEntry.id"),
        url: t.js("location.href"),
        same_document: true,
        state: Vec::new(),
    };
    let n = t.logs().len();
    t.page.reactivation(here, Some(entry(&to)));
    t.page.thaw(&mut t.host);
    for _ in 0..3 {
        t.tick(20);
    }
    let got = after(&t, n);
    assert_eq!(got, ["pageshow true", "reveal PageRevealEvent null true false false frames=1"]);
    assert_eq!(
        t.js("const a = navigation.activation; [a.navigationType, a.entry === navigation.currentEntry, a.from.url === new URL('/b', location.href).href, a.from.id].join()"),
        "traverse,true,true,i2"
    );
    // Ya no se va a ningun sitio: descartarlo ahora no es `pageswap`.
    let n = t.logs().len();
    t.page.unload_document(&mut t.host);
    assert_eq!(after(&t, n), ["pagehide false"]);
}

/// El plazo de `pageswap` es el de los demas oyentes de salida, no otro aparte.
#[test]
fn a_pageswap_that_never_ends_does_not_hold_the_next_page() {
    let mut t = loaded(
        "<!DOCTYPE html><script>addEventListener('pageswap', () => { console.log('dentro'); for (;;) {} }); addEventListener('pagehide', () => console.log('nunca'));</script>",
    );
    t.page.swap(0, None);
    let started = std::time::Instant::now();
    t.page.unload_document(&mut t.host);
    assert!(started.elapsed() < std::time::Duration::from_millis(1500), "{:?}", started.elapsed());
    assert_eq!(t.logs(), ["dentro"]);
    assert!(t.errors().iter().any(|e| e.starts_with("A script exceeded its time budget (500 ms)")), "{:?}", t.errors());
    t.load("<!DOCTYPE html><script>console.log('siguiente')</script>");
    assert!(t.logs().contains(&"siguiente"), "{:?}", t.logs());
}

#[test]
fn both_events_can_be_built() {
    let mut t = loaded("<!DOCTYPE html><p>x");
    for (code, expected) in [
        ("const s = new PageSwapEvent('a'); [s.activation, s.viewTransition, s.type, s.isTrusted].join()", ",,a,false"),
        ("new PageRevealEvent('b', { viewTransition: null }).viewTransition", "null"),
        ("new PageSwapEvent('a', { activation: navigation.activation }).activation", "null"),
        ("[PageSwapEvent.length, PageRevealEvent.length, PageSwapEvent.prototype instanceof Event].join()", "1,1,true"),
        (
            "const vt = document.startViewTransition(); [new PageRevealEvent('b', { viewTransition: vt }).viewTransition === vt, new PageSwapEvent('a', { viewTransition: vt }).viewTransition === vt].join()",
            "true,true",
        ),
        (
            "try { new PageSwapEvent('a', { activation: {} }) } catch (e) { e.name + ': ' + e.message }",
            "TypeError: Failed to construct 'PageSwapEvent': Failed to read the 'activation' property from 'PageSwapEventInit': Failed to convert value to 'NavigationActivation'.",
        ),
        (
            "try { new PageRevealEvent('b', { viewTransition: document }) } catch (e) { e.message }",
            "Failed to construct 'PageRevealEvent': Failed to read the 'viewTransition' property from 'PageRevealEventInit': Failed to convert value to 'ViewTransition'.",
        ),
    ] {
        assert_eq!(t.js(code), expected, "{code}");
    }
}

/// Quien lo escucha desde la cabeza, tras un script que tarda, lo oye.
#[test]
fn a_listener_added_by_a_script_in_the_head_hears_the_reveal() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.js", "text/javascript", "var cargado = 1;");
    let page = "<!DOCTYPE html><title>t</title><script src=a.js></script><script>addEventListener('pagereveal', () => console.log('reveal')); requestAnimationFrame(() => console.log('raf'));</script>";
    // El documento llega entero antes que el script que detiene al analizador.
    t.send_document("https://example.test/dir/page.html", "text/html", page.as_bytes());
    for _ in 0..3 {
        t.tick(20);
        t.paint();
    }
    for _ in 0..3 {
        t.serve();
        t.tick(20);
        t.paint();
    }
    assert_eq!(t.logs(), ["reveal", "raf"]);
}

#[test]
fn leaving_and_returning_without_listeners_loads_nothing() {
    let mut t = loaded("<!DOCTYPE html><p>x");
    let before = t.js("%guiones");
    assert!(!before.contains("navigation"), "{before}");
    t.page.swap(1, Some(entry("https://example.test/otra")));
    assert!(t.page.freeze(&mut t.host));
    t.page.reactivation(entry("https://example.test/"), None);
    t.page.thaw(&mut t.host);
    t.tick(20);
    t.paint();
    assert_eq!(t.js("%guiones"), before);
}

/// Lo que un documento manda a otros mientras se va: desde `pageswap`, `pagehide`,
/// `visibilitychange` y `unload`, a su `opener` y por sus canales (HTML: el mensaje se encola en el
/// destino al mandarlo).
#[test]
fn what_is_sent_while_leaving_goes_out() {
    let mut t = loaded("<!DOCTYPE html><p>x");
    t.page.window_state(&mut t.host, WindowState::Context { opener: true, script_opened: true, name: String::new(), popups_blocked: false, unblocked: false });
    t.js("var bc = new BroadcastChannel('c');
for (const [n, on] of [['pageswap', window], ['pagehide', window], ['visibilitychange', document], ['unload', window]]) {
  on.addEventListener(n, () => { opener.postMessage(n, '*'); bc.postMessage(n); new BroadcastChannel('d').postMessage(n); });
}");
    let before = (t.host.messages.len(), t.host.coord.len());
    t.page.swap(1, Some(entry("https://example.test/otra")));
    t.page.unload_document(&mut t.host);
    let to: Vec<_> = t.host.messages[before.0..].iter().map(|m| m.0.clone()).collect();
    assert_eq!(to, vec![WindowRef::Opener {}; 4]);
    let count = |f: fn(&CoordOp) -> bool| t.host.coord[before.1..].iter().filter(|op| f(op)).count();
    assert_eq!(count(|op| matches!(op, CoordOp::Post { .. })), 8);
    assert_eq!(count(|op| matches!(op, CoordOp::Open { .. })), 4);
}
