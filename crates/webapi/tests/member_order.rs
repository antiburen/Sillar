//! El orden de las propiedades de las interfaces de la ventana por grupos, como pide WebIDL. El
//! orden dentro de cada grupo, que es el del IDL, no se mira aqui.
#![forbid(unsafe_code)]

mod common;

use common::*;

/// Las interfaces que no son del lenguaje y tienen un miembro fuera de su grupo.
const CHECK: &str = r#"
(() => {
    const own = Object.getOwnPropertyDescriptor, bad = [];
    const rank = (o, k, d, iterable, iteration) => {
        if (k === 'constructor') return 5;
        if (iterable && iteration.includes(k)) return 3;
        if (d.get || d.set) return 1;
        if (typeof d.value !== 'function' && d.enumerable && !d.writable && !d.configurable) return 4;
        return 2;
    };
    const statics = d => d.get || d.set ? 2 : typeof d.value !== 'function' && d.enumerable && !d.writable && !d.configurable ? 1 : 3;
    const check = (where, o, f) => {
        let last = 0, before = '';
        for (const k of Object.getOwnPropertyNames(o)) {
            const r = f(k);
            if (r < last) return bad.push(where + ': ' + k + ' detras de ' + before);
            last = r; before = k;
        }
    };
    let seen = 0;
    for (const name of Object.getOwnPropertyNames(window)) {
        if (language.has(name)) continue;
        const d = own(window, name);
        const c = d && d.value;
        if (typeof c !== 'function' || !c.prototype || own(c, 'prototype').writable) continue;
        seen++;
        const p = c.prototype;
        // En `maplike` y `setlike` la norma no fija el puesto de la iteracion.
        const like = own(p, 'size') !== undefined && (own(p, 'has') !== undefined || own(p, 'get') !== undefined);
        const iterable = !like && (own(p, Symbol.iterator) !== undefined || own(p, Symbol.asyncIterator) !== undefined);
        check(name + '.prototype', p, k => rank(p, k, own(p, k), iterable, ['entries', 'keys', 'values', 'forEach']));
        check(name, c, k => k === 'length' || k === 'name' || k === 'prototype' ? 0 : statics(own(c, k)));
    }
    return seen + ' ' + bad.length + '\n' + bad.join('\n');
})()
"#;

#[test]
fn cada_interfaz_tiene_sus_grupos_en_orden() {
    let mut language = rsm_js::Runtime::new(rsm_js::Limits::default());
    let names = language.eval("Object.getOwnPropertyNames(globalThis).join()", "names.js").expect("nombres del lenguaje");
    let names = language.value_to_string(names).expect("texto");
    let (mut w, _) = window();
    let src = format!("const language = new Set('{names}'.split(',')); {}", CHECK.trim_start());
    let report = js(&mut w, &src);
    let (seen, rest) = report.split_once(' ').expect("cuenta");
    assert!(seen.parse::<usize>().expect("numero") > 400, "{report}");
    assert!(rest.starts_with("0\n"), "{report}");
}
