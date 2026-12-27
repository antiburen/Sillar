//! La identidad de una ventana: el mismo objeto aunque cambie el realm cuyo global es (ver
//! `window.rs`), con el recolector forzado antes, en medio y despues de cada cambio.
#![forbid(unsafe_code)]

mod common;
use common::{ev_in, runtime};
use sillar_js::{ClassBuilder, RealmId, Rooted, Runtime, Value};

fn in_realm(rt: &mut Runtime, r: RealmId, src: &str) -> String {
    let prev = rt.enter_realm(r).unwrap();
    let out = ev_in(rt, src);
    rt.enter_realm(prev).unwrap();
    out
}

/// Un runtime con la ventana de un marco, publicada como `w` en el realm principal.
fn framed() -> (Runtime, RealmId, Rooted) {
    let mut rt = runtime();
    let old = rt.create_realm().unwrap();
    let window = rt.realm_global(old).unwrap();
    let top = rt.global_object();
    rt.set_property(top, "w", window).unwrap();
    let window = rt.root(window);
    (rt, old, window)
}

/// El documento viejo: un global, una clausura, una funcion caliente que lee por nombre y lo que
/// guarda quien lo contiene.
const OLD: &str = "var x = 'viejo'; let l = 'lexico'; var yo = this; \
    function leer() { return x } function porEste() { return [this.x, window.x, globalThis.x, x, l].join() } \
    var window = globalThis; \
    for (let i = 0; i < 200; i++) leer()";

const SAVED: &str = "var leer = w.leer, porEste = w.porEste, guardado = w, mapa = new WeakMap([[w, 'clave']]), \
    ref = new WeakRef(w); function propiedad(o) { return o.x } for (let i = 0; i < 200; i++) propiedad(w)";

fn state(rt: &mut Runtime) -> String {
    ev_in(rt, "[guardado === w, mapa.get(w), ref.deref() === w, propiedad(w), leer(), porEste.call(w), porEste()].join(';')")
}

#[test]
fn a_new_document_takes_the_window_over_and_the_old_one_keeps_its_names() {
    for pause in [false, true] {
        let (mut rt, old, window) = framed();
        in_realm(&mut rt, old, OLD);
        ev_in(&mut rt, SAVED);
        if pause {
            rt.collect_garbage();
        }
        let w = window.get(&rt);
        let new = rt.create_realm_in(w).unwrap();
        assert!(rt.remove_realm(old));
        if pause {
            rt.collect_garbage();
        }
        assert_eq!(rt.realm_global(new), Some(window.get(&rt)));
        assert_eq!(rt.realm_of(window.get(&rt)), Some(new));
        in_realm(&mut rt, new, "var x = 'nuevo'; let l = 'otro'");
        if pause {
            rt.collect_garbage();
        }
        // Quien la guardaba ve el documento nuevo; el codigo viejo resuelve los nombres sueltos en
        // el suyo y `this`, `window` y `globalThis` en el nuevo.
        assert_eq!(state(&mut rt), "true;clave;true;nuevo;viejo;nuevo,nuevo,nuevo,viejo,lexico;nuevo,nuevo,nuevo,viejo,lexico");
        for _ in 0..3 {
            rt.collect_garbage();
            assert_eq!(state(&mut rt), "true;clave;true;nuevo;viejo;nuevo,nuevo,nuevo,viejo,lexico;nuevo,nuevo,nuevo,viejo,lexico");
        }
        assert_eq!(in_realm(&mut rt, new, "[this === globalThis, typeof leer, x].join()"), "true,undefined,nuevo");
    }
}

/// Una vista como la de otro origen: solo deja `closed`.
const VIEW: &str = "new Proxy({}, { get(t, k) { if (k === 'closed') return false; throw new Error('denegado') }, \
    has() { return true }, getPrototypeOf() { return null } })";

#[test]
fn leaving_for_another_origin_shows_only_the_view_and_coming_back_shows_the_new_document() {
    for pause in [false, true] {
        let (mut rt, old, window) = framed();
        in_realm(&mut rt, old, OLD);
        ev_in(&mut rt, SAVED);
        let view = rt.eval(VIEW, "vista.js").unwrap();
        let view = rt.root(view);
        if pause {
            rt.collect_garbage();
        }
        let (w, v) = (window.get(&rt), view.get(&rt));
        assert!(!rt.is_foreign_window(w) && rt.show_foreign_window(w, v));
        drop(view);
        if pause {
            rt.collect_garbage();
        }
        assert!(rt.is_foreign_window(window.get(&rt)));
        assert_eq!(ev_in(&mut rt, "[guardado === w, w.closed, leer()].join()"), "true,false,viejo");
        for denied in ["w.x", "propiedad(w)", "porEste.call(w)", "porEste()", "guardado.leer"] {
            assert_eq!(ev_in(&mut rt, denied), "Error: denegado", "{denied}");
        }
        // El codigo del documento que se fue no alcanza nada de otro por ningun nombre suyo.
        assert_eq!(
            in_realm(
                &mut rt,
                old,
                "var r = []; for (const f of [() => this.x, () => window.x, () => globalThis.x]) \
            try { r.push(f()) } catch (e) { r.push(e.message) } r.join()"
            ),
            "denegado,denegado,denegado"
        );
        assert!(rt.remove_realm(old));
        let w = window.get(&rt);
        let new = rt.create_realm_in(w).unwrap();
        in_realm(&mut rt, new, "var x = 'nuevo'");
        if pause {
            rt.collect_garbage();
        }
        assert!(!rt.is_foreign_window(window.get(&rt)));
        assert_eq!(state(&mut rt), "true;clave;true;nuevo;viejo;nuevo,nuevo,nuevo,viejo,lexico;nuevo,nuevo,nuevo,viejo,lexico");
    }
}

#[test]
fn a_window_that_could_not_get_a_view_denies_everything() {
    let (mut rt, old, window) = framed();
    in_realm(&mut rt, old, OLD);
    ev_in(&mut rt, SAVED);
    let w = window.get(&rt);
    assert!(rt.close_off_window(w));
    rt.collect_garbage();
    assert!(rt.is_foreign_window(window.get(&rt)));
    for denied in ["w.x", "propiedad(w)", "'x' in w", "Object.keys(w)"] {
        assert!(ev_in(&mut rt, denied).starts_with("TypeError"), "{denied}");
    }
    assert_eq!(ev_in(&mut rt, "guardado === w && leer()"), "viejo");
}

#[test]
fn a_window_is_only_replaced_by_a_proxy_and_an_unreached_old_document_is_released() {
    let (mut rt, old, window) = framed();
    let object = rt.eval("({})", "o.js").unwrap();
    let w = window.get(&rt);
    assert!(!rt.show_foreign_window(w, object) && !rt.show_foreign_window(w, w) && !rt.close_off_window(Value::NULL));
    assert_eq!(rt.create_realm_in(Value::UNDEFINED), None);
    // Nada del documento viejo se guarda fuera: se suelta aunque la ventana siga en uso.
    in_realm(&mut rt, old, "var grande = new Array(1000).fill('x'); function f() {}");
    let new = rt.create_realm_in(window.get(&rt)).unwrap();
    assert!(rt.remove_realm(old));
    rt.collect_garbage();
    assert_eq!(rt.take_released_realms(), [old]);
    assert!(rt.realm_is_alive(new));
    assert_eq!(ev_in(&mut rt, "typeof w.grande + typeof w.Array"), "undefinedfunction");
}

#[test]
fn what_is_built_late_stays_with_its_own_document() {
    for pause in [false, true] {
        let (mut rt, old, window) = framed();
        // Una clase y una propiedad perezosas del documento viejo que nadie ha leido aun.
        let prev = rt.enter_realm(old).unwrap();
        rt.register_class(ClassBuilder::new("Tarde").static_method("de", 0, |rt, _| rt.string("viejo").map_err(Value::from)));
        ev_in(&mut rt, "var x = 'viejo'");
        let init = rt.new_function("", 0, |rt, _| rt.eval("x", "prueba.js").map_err(|e| e.value));
        // Lo que la prueba guarda entre llamadas va en raices: en estres se recoge lo demas.
        let init = rt.root(init);
        let content = rt.global_object();
        // Un guion del navegador sigue teniendo por `globalThis` el global de su realm, tambien
        // con la cache de la lectura ya caliente.
        let own = rt.eval_internal("(function () { return globalThis; })", "sillar:prueba").unwrap();
        rt.set_property(content, "propio", own).unwrap();
        ev_in(&mut rt, "for (let i = 0; i < 200; i++) propio()");
        let init = init.get(&rt);
        rt.define_lazy_function(content, "perezoso", false, init).unwrap();
        rt.enter_realm(prev).unwrap();
        let new = rt.create_realm_in(window.get(&rt)).unwrap();
        assert!(pause || rt.realm_is_alive(old));
        in_realm(&mut rt, new, "var x = 'nuevo'");
        if pause {
            rt.collect_garbage();
        }
        assert_eq!(in_realm(&mut rt, old, "[perezoso, Tarde.de(), Object.getPrototypeOf(Tarde) === Function.prototype].join()"), "viejo,viejo,true");
        assert_eq!(in_realm(&mut rt, old, "[propio() === this, propio().x, this.x].join()"), "false,viejo,nuevo");
        assert_eq!(ev_in(&mut rt, "[typeof w.perezoso, typeof w.Tarde, w.x].join()"), "undefined,undefined,nuevo");
    }
}
