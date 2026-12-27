//! El orden de las propiedades de las interfaces, los espacios de nombres y el global, como pide
//! WebIDL: los grupos, y dentro de cada uno el de la tabla sacada de los IDL. En la ventana y en un
//! worker, tambien las interfaces que se publican por un accesor.
#![forbid(unsafe_code)]

mod common;

use common::threads::*;
use common::*;
use sillar_webapi_core::idl_order::find;
use std::collections::HashMap;

/// Una linea por objeto: que interfaz, donde, y cada clave con su grupo.
const DUMP: &str = r#"
((language) => {
    const own = Object.getOwnPropertyDescriptor, out = [];
    const data = d => typeof d.value !== 'function' && d.enumerable && !d.writable && !d.configurable;
    const line = (name, where, o, group, keys = Object.getOwnPropertyNames(o)) =>
        out.push([name, where, ...keys.map(k => k + ':' + group(k, own(o, k)))].join(' '));
    const member = (k, d, iteration) => k === 'constructor' ? 5 : iteration.includes(k) ? 3 : d.get || d.set ? 1 : data(d) ? 4 : 2;
    const statics = (k, d) => k === 'length' || k === 'name' || k === 'prototype' ? 0 : d.get || d.set ? 2 : data(d) ? 1 : 3;
    const space = (k, d) => d.get || d.set ? 1 : data(d) ? 4 : typeof d.value === 'function' && own(d.value, 'prototype') ? 5 : 2;
    const interfaces = [];
    for (const name of Object.getOwnPropertyNames(globalThis)) {
        if (language.has(name) || name === 'globalThis') continue;
        let c;
        try { c = globalThis[name]; } catch { continue; }
        if (name === 'CSS' || name === 'console' || name === 'WebAssembly') {
            line(name, name, c, space);
        } else if (typeof c === 'function' && c.name === name && c.prototype && !own(c, 'prototype').writable) {
            interfaces.push(name);
            const p = c.prototype;
            // En `maplike` y `setlike` la norma no fija el puesto de sus miembros.
            const likes = ['size', 'entries', 'keys', 'values', 'forEach', 'get', 'has', 'set', 'add', 'delete', 'clear'];
            const like = own(p, 'size') !== undefined && (own(p, 'has') !== undefined || own(p, 'get') !== undefined);
            const iterable = own(p, Symbol.iterator) !== undefined || own(p, Symbol.asyncIterator) !== undefined;
            const iteration = iterable ? ['entries', 'keys', 'values', 'forEach'] : [];
            const keys = Object.getOwnPropertyNames(p).filter(k => !like || !likes.includes(k));
            line(name, name + '.prototype', p, (k, d) => member(k, d, iteration), keys);
            line(name, name, c, statics);
        }
    }
    const global = globalThis.constructor === undefined ? '' : Object.getPrototypeOf(globalThis).constructor.name;
    const scope = typeof Window === 'function' ? 'Window' : global;
    // En el global, solo los miembros de su interfaz; lo demas no se mira.
    line(scope, 'global', globalThis, (k, d) => !d.configurable ? 0 : d.get || d.set ? 2 : 1);
    out.push(['-', 'interfaces', ...interfaces].join(' '));
    return out.join('\n');
})
"#;

/// Lo que esta fuera de sitio en un volcado.
fn check(dump: &str) -> Vec<String> {
    let mut bad = Vec::new();
    let mut seen = 0;
    for line in dump.lines() {
        let mut fields = line.split(' ');
        let (name, place) = (fields.next().expect("interfaz"), fields.next().expect("sitio"));
        if place == "interfaces" {
            let at: HashMap<&str, usize> = fields.enumerate().map(|(i, n)| (n, i)).collect();
            seen = at.len();
            for (child, i) in &at {
                let parent = find(child).map_or("", |f| f.0);
                if at.get(parent).is_some_and(|p| p > i) {
                    bad.push(format!("{child} antes que {parent}, de la que hereda"));
                }
            }
            continue;
        }
        let positions: HashMap<&str, usize> = find(name).map_or("", |f| f.1).split(' ').enumerate().map(|(i, n)| (n, i)).collect();
        let mut last = (0, 0, "");
        for field in fields {
            let (key, group) = field.rsplit_once(':').expect("grupo");
            let group: u8 = group.parse().expect("numero");
            let pos = positions.get(key).copied();
            if place == "global" && pos.is_none() {
                continue;
            }
            // `length`, `name` y `prototype` estan donde nacen.
            let pos = if place == name && group == 0 { 0 } else { pos.unwrap_or(usize::MAX) };
            if (group, pos) < (last.0, last.1) {
                bad.push(format!("{place}: {key} detras de {}", last.2));
                break;
            }
            last = (group, pos, key);
        }
    }
    assert!(seen > 100, "{dump}");
    bad
}

#[test]
fn cada_interfaz_tiene_sus_miembros_en_orden() {
    let mut language = sillar_js::Runtime::new(sillar_js::Limits::default());
    let names = language.eval("Object.getOwnPropertyNames(globalThis).join()", "names.js").expect("nombres del lenguaje");
    let names = language.value_to_string(names).expect("texto");
    let code = format!("({})(new Set('{names}'.split(',')))", DUMP.trim());
    let (mut w, _) = page("https://example.test/");
    let report = check(&js(&mut w, &code));
    assert!(report.is_empty(), "ventana: {report:#?}");
    for kind in [Thread::Dedicated, Thread::Shared, Thread::Service] {
        let report = check(&in_thread(kind, "", &code));
        assert!(report.is_empty(), "worker: {report:#?}");
    }
}

/// Lo que la pagina pone en el global con el nombre de una interfaz que un guion publica despues no
/// se reordena.
#[test]
fn lo_de_la_pagina_no_se_ordena() {
    let (mut w, _) = page("https://example.test/");
    common::check(
        &mut w,
        r#"
        function mia() {}
        mia.prototype.z = 1;
        Object.defineProperty(mia.prototype, 'a', { get() {}, configurable: true });
        window.Lock = mia;
        void window.BroadcastChannel;
        eq(Object.getOwnPropertyNames(mia.prototype).join(), 'constructor,z,a');
        "#,
    );
}
