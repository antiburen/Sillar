//! `document.startViewTransition` desde los scripts: las fases y las promesas, con las respuestas
//! del motor puestas a mano. Capturar y pintar se prueban en `crates/engine/tests/view_transitions.rs`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::view_transition::ViewTransitionEvent as E;
use sillar_webapi::*;

const HTML: &str = "<!DOCTYPE html><html><head></head><body></body></html>";

fn page() -> Window {
    window_with_shared(HTML, WindowOptions { url: "https://example.test/".into(), ..Default::default() }, Default::default()).0
}

/// Lo que el motor contesta a la transicion `id`, y las tareas que salgan de ello.
fn answer(w: &mut Window, id: u32, e: E) {
    w.view_transition_event(id, e);
    w.run_tasks(100);
}

#[test]
fn the_promises_follow_what_the_engine_answers() {
    let mut w = page();
    js(
        &mut w,
        "var out = ''; const t = document.startViewTransition(() => { out += 'u' }); for (const [k, m] of [['updateCallbackDone', 'd'], ['ready', 'r'], ['finished', 'f']]) t[k].then(() => out += m, e => out += e.name + ' '); ''",
    );
    w.run_tasks(100);
    assert_eq!(js(&mut w, "out"), "");
    // La respuesta de otra no cuenta.
    answer(&mut w, 2, E::Update);
    assert_eq!(js(&mut w, "out"), "");
    answer(&mut w, 1, E::Update);
    assert_eq!(js(&mut w, "out"), "ud");
    answer(&mut w, 1, E::Ready);
    answer(&mut w, 1, E::Finished);
    assert_eq!(js(&mut w, "out"), "udrf");
}

#[test]
fn a_failed_update_leaves_the_three_rejections_unhandled() {
    let mut w = page();
    js(
        &mut w,
        "var un = []; var t = document.startViewTransition(() => { throw 1 });
        addEventListener('unhandledrejection', e => un.push(e.promise === t.updateCallbackDone ? 'd' : e.promise === t.ready ? 'r' : e.promise === t.finished ? 'f' : '?')); ''",
    );
    answer(&mut w, 1, E::Update);
    assert_eq!(js(&mut w, "un.sort().join()"), "d,f,r");
}

#[test]
fn the_view_transition_script_uses_nothing_of_the_page() {
    let traps = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/common/traps.js")).unwrap();
    let mut w = page();
    // La llamada, con la funcion de antes; y esperando con `await`, para que no cuente como del guion.
    js(&mut w, "const start = document.startViewTransition; ''");
    js(&mut w, &traps);
    js(
        &mut w,
        "var out = ''; spy(['ViewTransition']);
        const watch = (t, n) => {
          (async () => { try { await t.updateCallbackDone; out += n + 'd '; } catch { out += n + 'D '; } })();
          (async () => { try { await t.finished; out += n + 'f '; } catch { out += n + 'F '; } })();
        };
        const a = Ap(start, document, [{ update: () => { out += 'u ' } }]); watch(a, 'a');
        const b = Ap(start, document, []); watch(b, 'b'); b.skipTransition(); ''",
    );
    w.run_tasks(100);
    let _ = js(&mut w, "const c = Ap(start, document, [() => { throw 1 }]); watch(c, 'c'); ''");
    for e in [E::Update, E::NoCapture, E::NoStart, E::Invalid, E::Timeout] {
        answer(&mut w, 3, e);
    }
    assert_eq!(js(&mut w, "on = false; out"), "u ad af bd bf cD cF ");
    assert_eq!(js(&mut w, "String(seen)"), "");
}

#[test]
fn the_view_transition_rule_is_read_from_the_cssom() {
    let mut w = page();
    js(&mut w, "const rule = css => { const s = new CSSStyleSheet(); s.replaceSync(css); return s.cssRules[0] }; ''");
    assert_eq!(
        js(
            &mut w,
            "var r = rule('@view-transition { navigation: auto; types: a b }');
             [r instanceof CSSViewTransitionRule, r.type, r.navigation, r.types.join('+'), r.types === r.types, Object.isFrozen(r.types), r.cssText].join('|')"
        ),
        "true|0|auto|a+b|true|true|@view-transition { navigation: auto; types: a b; }"
    );
    // Como `at-rule-with-types-parsing` y `at-rule-cssom` de WPT.
    for (css, navigation, types, text) in [
        ("{ }", "", "", "@view-transition { }"),
        ("{ navigation: auto gunk; types: abc none }", "", "", "@view-transition { }"),
        ("{ navigation: none !important; types: -ua-x }", "", "", "@view-transition { }"),
        ("{ types: nOnE }", "", "", "@view-transition { types: none; }"),
        ("{ types: abc -uA-something }", "", "abc+-uA-something", "@view-transition { types: abc -uA-something; }"),
    ] {
        let got = js(&mut w, &format!("var r = rule('@view-transition {css}'); [r.navigation, r.types.join('+'), r.cssText].join('|')"));
        assert_eq!(got, format!("{navigation}|{types}|{text}"), "{css}");
    }
    assert_eq!(js(&mut w, "try { new CSSStyleSheet().insertRule('@view-transition foo {}'); 'puesta' } catch (e) { e.name }"), "SyntaxError");
}
