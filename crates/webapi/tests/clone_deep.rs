//! El clonado estructurado sin tope propio de valores ni de niveles, con las claves fijadas antes
//! de leerlas, y la lectura de mensajes que no encajan.

#![forbid(unsafe_code)]

mod common;

use common::*;
use sillar_webapi::WindowRef;
use sillar_webapi_core::worker::Item;

/// Mas de 1.048.576 valores y mas de 2.048 niveles, por `structuredClone`, por un mensaje y por el
/// historial.
#[test]
fn large_and_deep_values_are_cloned() {
    let (mut w, _) = window();
    check(
        &mut w,
        "self.depth = v => { let n = 0; while (v) { v = v.o; n++; } return n; };
         self.deep = n => { let o = null; for (let i = 0; i < n; i++) o = {o}; return o; };
         self.got = []; const c = new MessageChannel(); c.port2.onmessage = e => got.push(e.data);
         c.port2.onmessageerror = () => got.push('messageerror'); self.port = c.port1;",
    );
    assert_eq!(js(&mut w, "structuredClone(new Array(1100000).fill(0)).length"), "1100000");
    assert_eq!(js(&mut w, "const a = []; for (let i = 0; i < 200000; i++) a.push({a: 1, b: 2, c: 3, d: 4, e: 5}); structuredClone(a)[199999].e"), "5");
    assert_eq!(js(&mut w, "depth(structuredClone(deep(100000)))"), "100000");
    check(&mut w, "port.postMessage(new Array(1100000).fill(7)); port.postMessage(deep(100000));");
    while w.run_tasks(100) > 0 {}
    assert_eq!(js(&mut w, "got[0].length + ' ' + got[0][1099999] + ' ' + depth(got[1])"), "1100000 7 100000");
    assert_eq!(js(&mut w, "history.replaceState(deep(3000), ''); depth(history.state)"), "3000");
}

/// Las claves enumerables se fijan antes de leer ninguna; despues solo se mira que sigan siendo
/// propias.
#[test]
fn keys_are_taken_before_any_value_is_read() {
    let (mut w, _) = window();
    check(
        &mut w,
        "self.tricky = () => { const x = {get a() { Object.defineProperty(x, 'b', {enumerable: false}); delete x.c; x.d = 4; return 1; }, b: 2, c: 3}; return x; };
         self.got = []; const c = new MessageChannel(); c.port2.onmessage = e => got.push(JSON.stringify(e.data)); self.port = c.port1;",
    );
    assert_eq!(js(&mut w, "JSON.stringify(structuredClone(tricky()))"), "{\"a\":1,\"b\":2}");
    check(&mut w, "port.postMessage(tricky());");
    while w.run_tasks(100) > 0 {}
    assert_eq!(js(&mut w, "got[0]"), "{\"a\":1,\"b\":2}");
}

fn num(n: f64) -> Item {
    Item::Num(n)
}

fn text(s: &str) -> Item {
    Item::Str(s.encode_utf16().collect())
}

/// Un mensaje de otra ventana (otro proceso) puede traer cualquier cosa: lo que no encaja acaba en
/// `messageerror`, sin tirar la pagina ni reservar lo que declare.
#[test]
fn hostile_messages_end_in_messageerror() {
    let (mut w, _) = window();
    check(
        &mut w,
        "self.got = []; onmessage = e => got.push(Array.isArray(e.data) ? 'array ' + e.data.length : typeof e.data);
         onmessageerror = () => got.push('error');",
    );
    let send = |w: &mut sillar_webapi::Window, items: Vec<Item>| {
        let (data, _) = sillar_webapi_core::message::encode(&items, 64 << 20).expect("se codifica");
        w.message_from(WindowRef::Popup(1), "https://example.test", &data, &[]);
        while w.run_tasks(100) > 0 {}
        js(w, "got.length ? got.pop() : 'nada'")
    };
    let huge = f64::from(u32::MAX);
    let bad: Vec<Vec<Item>> = vec![
        vec![],
        vec![num(99.0)],
        vec![num(4.0)],
        vec![num(4.0), text("x")],
        vec![text("x")],
        vec![num(7.0), num(0.0)],
        vec![num(17.0), num(huge)],
        vec![num(18.0), num(huge), num(0.0)],
        vec![num(20.0), num(huge), num(huge)],
        vec![num(20.0), num(-1.0), num(0.0)],
        vec![num(20.0), num(1.5), num(0.0)],
        vec![num(20.0), num(f64::NAN), num(0.0)],
        vec![num(21.0), num(1.0), num(5.0)],
        vec![num(21.0), num(1.0), text("k")],
        vec![num(22.0), num(1.0)],
        vec![num(22.0)],
        vec![num(14.0), text("x")],
        vec![num(15.0), text("Nada"), num(1.0), num(0.0), num(0.0)],
        vec![num(15.0), text("Uint32Array"), num(14.0), Item::Bytes(vec![0; 4]), num(0.0), num(huge)],
        vec![num(15.0), text("Uint32Array"), num(14.0), Item::Bytes(vec![0; 4]), num(1.0), num(0.0)],
        vec![num(16.0), num(5.0), text("x"), num(0.0), num(0.0)],
        vec![num(29.0), Item::Bytes(vec![0; 4]), num(1.0)],
        vec![num(6.0), text("no es un numero")],
        vec![num(13.0), text("("), text("")],
        vec![num(33.0), num(0.0), num(5.0)],
        vec![num(34.0), text("m"), Item::Bool(true), Item::Null],
    ];
    for (i, items) in bad.into_iter().enumerate() {
        assert_eq!(send(&mut w, items), "error", "caso {i}");
    }
    // Muy hondo pero bien formado: se lee sin recursion.
    let mut deep = Vec::new();
    for _ in 0..200_000 {
        deep.extend([num(20.0), num(1.0), num(1.0), text("0")]);
    }
    deep.push(num(1.0));
    assert_eq!(send(&mut w, deep), "array 1");
    // Y lo que viene truncado en cualquier sitio tampoco pasa.
    let whole = || {
        vec![
            num(20.0),
            num(2.0),
            num(2.0),
            text("0"),
            num(17.0),
            num(1.0),
            num(5.0),
            text("k"),
            num(19.0),
            text("Error"),
            text("m"),
            Item::Undef,
            text("1"),
            num(14.0),
            Item::Bytes(vec![1]),
        ]
    };
    assert_eq!(send(&mut w, whole()), "array 2");
    for n in 0..whole().len() {
        let mut items = whole();
        items.truncate(n);
        assert_eq!(send(&mut w, items), "error", "truncado a {n}");
    }
}
