//! `:state()`: cambiar `ElementInternals.states` vuelve a calcular los estilos.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>
x-s, div { display: block; height: 10px; width: 10px }
x-s:state(wide) { width: 300px }
x-s:state(wide) + div { width: 200px }
section:has(:state(tall)) { height: 400px }
x-s:not(:state(wide)) { margin-left: 7px }
</style><body style='margin:0'><section><x-s id=a></x-s><div id=b></div></section>
<script>
customElements.define('x-s', class extends HTMLElement { constructor() { super(); this.i = this.attachInternals(); } });
const s = a.i.states, section = document.querySelector('section');
function sizes() { return [a.offsetWidth, a.offsetLeft, b.offsetWidth, section.offsetHeight].join(); }
</script>";

#[test]
fn a_state_change_restyles_what_depends_on_it() {
    let mut t = Test::scripted();
    t.load(PAGE);
    assert_eq!(t.js("sizes()"), "10,7,10,20");
    t.js("s.add('wide'); 0");
    assert_eq!(t.js("sizes()"), "300,0,200,20");
    t.js("s.add('tall'); s.delete('wide'); 0");
    assert_eq!(t.js("sizes()"), "10,7,10,400");
    t.js("s.clear(); 0");
    assert_eq!(t.js("sizes()"), "10,7,10,20");
}

#[test]
fn a_part_can_be_picked_by_its_state() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>x-h::part(in) { display: block; height: 10px }
        x-h::part(in):state(tall) { height: 50px }</style><body><x-h id=h></x-h>
        <script>
        customElements.define('x-in', class extends HTMLElement { constructor() { super(); this.i = this.attachInternals(); } });
        const inner = document.createElement('x-in'); inner.setAttribute('part', 'in');
        h.attachShadow({ mode: 'open' }).append(inner);
        </script>",
    );
    assert_eq!(t.js("inner.offsetHeight + ' ' + document.styleSheets[0].cssRules[1].selectorText"), "10 x-h::part(in):state(tall)");
    t.js("inner.i.states.add('tall'); 0");
    assert_eq!(t.js("inner.offsetHeight"), "50");
}
