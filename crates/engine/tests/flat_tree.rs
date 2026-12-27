//! Lo que sale del arbol aplanado (un hijo sin ranura, la reserva de una ranura ocupada) no tiene
//! estilo: `getComputedStyle` no da nada (cssom-1).
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>@keyframes k { to { opacity: 0 } } #a { color: red; animation: k 100s } #a::before { content: 'x' }</style>
<body><div id=h><div id=a><div id=b></div></div></div><div id=f></div>";

/// Color e hijos declarados del estilo calculado de cada elemento.
const SEEN: &str = "var seen = (...es) => es.map(e => { const s = getComputedStyle(e); return (s.color || '-') + ' ' + (s.length > 0); }).join(', '); 0";

#[test]
fn what_leaves_the_flat_tree_has_no_computed_style() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js(SEEN);
    let red = "rgb(255, 0, 0) true";
    let both = format!("{red}, {red}");
    let none = "- false, - false";
    let steps = [
        ("seen(a, b)", both.as_str()),
        ("a.getAnimations().length", "1"),
        ("var s = h.attachShadow({ mode: 'open' }); seen(a, b)", none),
        ("[a.getAnimations().length, document.getAnimations().length, getComputedStyle(a, '::before').content].join()", "0,0,"),
        ("var slot = s.appendChild(document.createElement('slot')); seen(a, b)", both.as_str()),
        ("a.getAnimations().length", "1"),
        ("slot.remove(); seen(a, b)", none),
        ("s.appendChild(slot); seen(a, b)", both.as_str()),
        ("a.slot = 'other'; seen(a, b)", none),
        ("a.slot = ''; seen(a, b)", both.as_str()),
        ("slot.name = 'x'; seen(a, b)", none),
        ("slot.name = ''; seen(a, b)", both.as_str()),
        // La ranura se va, con lo que recibe, a un sitio que no se pinta.
        ("var deep = s.appendChild(document.createElement('div')); deep.attachShadow({ mode: 'open' }); deep.appendChild(slot); seen(a, b)", none),
        ("s.appendChild(slot); seen(a, b)", both.as_str()),
        ("var box = s.appendChild(document.createElement('div')); box.appendChild(slot); seen(a, b)", both.as_str()),
        ("box.attachShadow({ mode: 'open' }); seen(a, b)", none),
        // La reserva de una ranura vacia se pinta; en cuanto la ranura recibe algo, no.
        (
            "var sf = f.attachShadow({ mode: 'open' }); sf.innerHTML = '<slot><b style=\"color: red\">x</b></slot>'; var fb = sf.querySelector('b'); seen(fb)",
            red,
        ),
        ("var i = f.appendChild(document.createElement('i')); seen(fb)", "- false"),
        ("i.remove(); seen(fb)", red),
        // Un elemento ya pintado que pasa a ser hijo de un anfitrion sin ranura para el.
        ("var p = document.body.appendChild(document.createElement('p')); p.style.color = 'red'; seen(p)", red),
        ("deep.appendChild(p); seen(p)", "- false"),
    ];
    for (script, want) in steps {
        assert_eq!(t.js(script), want, "{script}");
    }
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}
