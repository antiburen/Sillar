//! El recorrido con el tabulador por el arbol aplanado: sombras, ranuras, dialogos modales y por
//! donde se empieza sin nada enfocado.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

const SHIFT: Modifiers = Modifiers { ctrl: false, shift: true, alt: false, meta: false };

/// El elemento que tiene el foco, entrando en las sombras.
const FOCUSED: &str = "(() => { let a = document.activeElement;
    while (a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement;
    return a.id || a.tagName; })()";

fn page(html: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html>{html}"));
    t
}

/// Pulsa Tab (o Mayus+Tab) `n` veces y devuelve lo que se va enfocando.
fn walk(t: &mut Test, shift: bool, n: usize) -> String {
    let mut seen = Vec::new();
    for _ in 0..n {
        t.key_with(Key::Tab, if shift { SHIFT } else { Modifiers::default() });
        seen.push(t.js(FOCUSED).replace('"', ""));
    }
    seen.join(" ")
}

#[test]
fn each_shadow_tree_and_slot_orders_its_own_tabindex() {
    let mut t = page(
        "<input id=a>
<div id=h><template shadowrootmode=open>
  <input id=s1><slot name=x></slot><input id=s2 tabindex=1><slot></slot>
</template><input id=l1><input id=l2 slot=x><input id=l3 tabindex=2></div>
<input id=z tabindex=3><input id=b>",
    );
    // El `tabindex` de dentro no adelanta a nadie de fuera, ni el de fuera a nadie de dentro.
    assert_eq!(walk(&mut t, false, 9), "z a s2 s1 l2 l3 l1 b z");
    assert_eq!(walk(&mut t, true, 8), "b l1 l3 l2 s1 s2 a z");
}

#[test]
fn a_host_is_visited_skipped_or_passed_through_as_its_attributes_say() {
    let mut t = page(
        "<input id=a>
<div id=h1 tabindex=0><template shadowrootmode=open><input id=i1></template></div>
<div id=h2 tabindex=0><template shadowrootmode=open shadowrootdelegatesfocus><input id=i2></template></div>
<div id=h3 tabindex=-1><template shadowrootmode=open><input id=i3></template></div>
<div id=h4 inert><template shadowrootmode=open><input id=i4></template></div>
<div id=h5><template shadowrootmode=open><div inert><slot></slot></div></template><input id=i5></div>
<div tabindex=-1><input id=i6></div>",
    );
    assert_eq!(walk(&mut t, false, 6), "a h1 i1 i2 i6 a");
    assert_eq!(walk(&mut t, true, 5), "i6 i2 i1 h1 a");
}

#[test]
fn nothing_outside_the_topmost_modal_dialog_is_visited() {
    let mut t = page(
        "<input id=a><dialog id=d><input id=b><button id=c>c</button></dialog>
<div id=h><template shadowrootmode=open><dialog id=e><input id=f></dialog></template></div><input id=g>
<script>d.showModal();</script>",
    );
    t.js("b.focus()");
    assert_eq!(walk(&mut t, false, 3), "c b c");
    assert_eq!(walk(&mut t, true, 2), "b c");
    // Otro encima, dentro de una sombra: manda el ultimo.
    t.js("h.shadowRoot.querySelector('dialog').showModal()");
    t.tick(16);
    assert_eq!(walk(&mut t, false, 2), "f f");
    t.js("h.shadowRoot.querySelector('dialog').close(); d.close()");
    t.tick(16);
    t.js("a.focus()");
    assert_eq!(walk(&mut t, false, 4), "g a g a");
}

#[test]
fn without_a_focused_element_tab_goes_on_from_the_click_the_blur_or_the_fragment() {
    let html = "<body style='margin:0'><input id=a><p id=p style='height:40px;margin:0'>texto</p><input id=b>
<h2 id=s>seccion</h2><input id=c><input id=d>";
    let mut t = page(html);
    t.click_on("p");
    assert_eq!(t.js(FOCUSED).replace('"', ""), "BODY");
    assert_eq!(walk(&mut t, false, 1), "b");
    t.click_on("p");
    assert_eq!(walk(&mut t, true, 1), "a");
    // Lo que perdio el foco sigue marcando el sitio.
    t.js("c.focus(); c.blur()");
    assert_eq!(walk(&mut t, false, 1), "d");
    let mut t = page(html);
    t.js("location.hash = 's'");
    t.tick(50);
    assert_eq!(walk(&mut t, false, 1), "c");
}

#[test]
fn focus_and_clicks_are_delegated_into_the_shadow_tree() {
    let mut t = page(
        "<style>div{width:200px;height:40px} input{width:100px} #h:focus{color:red} #p:focus-within{color:lime} #h2:focus{color:red}</style>
<body style='margin:0'><div id=h><template shadowrootmode=open shadowrootdelegatesfocus><input id=i><input id=j></template></div>
<div id=h2 tabindex=0><template shadowrootmode=open><span id=s style='display:block;width:200px;height:40px'>x</span></template></div>
<div id=p><template shadowrootmode=open><slot></slot></template><input id=k></div>",
    );
    t.js("h.focus()");
    assert_eq!(t.js(FOCUSED).replace('"', ""), "i");
    // El anfitrion tambien es `:focus`, y el foco no se mueve si ya esta dentro.
    assert_eq!(t.style("h", "color"), "rgb(255, 0, 0)");
    assert_eq!(t.js("h.matches(':focus') && h.matches(':focus-within')"), "true");
    t.js("h.shadowRoot.getElementById('j').focus(); h.focus()");
    assert_eq!(t.js(FOCUSED).replace('"', ""), "j");
    // Pulsar en su hueco, fuera de los campos, enfoca el primero.
    t.js("h.shadowRoot.activeElement.blur()");
    t.click(180, 20);
    assert_eq!(t.js(FOCUSED).replace('"', ""), "i");
    // Pulsar en la sombra de un anfitrion enfocable lo enfoca a el.
    t.click(150, 60);
    assert_eq!(t.js(FOCUSED).replace('"', ""), "h2");
    assert_eq!(t.style("h2", "color"), "rgb(255, 0, 0)");
    assert_eq!(t.style("h", "color"), "rgb(0, 0, 0)");
    // `blur` en quien delega suelta lo de su sombra.
    t.js("h.focus(); h.blur()");
    assert_eq!(t.js(FOCUSED).replace('"', ""), "BODY");
    t.js("k.focus()");
    assert_eq!(t.style("p", "color"), "rgb(0, 255, 0)");
    assert_eq!(t.js("p.matches(':focus')"), "false");
}

#[test]
fn from_a_negative_tabindex_the_walk_goes_on_in_tree_order() {
    let mut t = page(
        "<input id=a tabindex=3><div id=h tabindex=-1><template shadowrootmode=open><input id=i1 tabindex=1><input id=i2></template></div>
<input id=b tabindex=2><input id=n tabindex=-1><input id=c>",
    );
    assert_eq!(walk(&mut t, false, 3), "b a c");
    // Dentro de lo saltado se recorre lo que queda, y al salir sigue el arbol.
    t.js("h.shadowRoot.getElementById('i1').focus()");
    assert_eq!(walk(&mut t, false, 2), "i2 b");
    t.js("h.shadowRoot.getElementById('i2').focus()");
    assert_eq!(walk(&mut t, true, 2), "i1 a");
    t.js("n.focus()");
    assert_eq!(walk(&mut t, false, 1), "c");
    t.js("n.focus()");
    assert_eq!(walk(&mut t, true, 1), "b");
}

#[test]
fn each_shadow_tree_has_its_own_radio_groups() {
    let mut t = page(
        "<input id=a><div id=p><template shadowrootmode=open><input type=radio name=g id=r1 checked></template></div>
<div id=q><template shadowrootmode=open><input type=radio name=g id=r2 checked></template></div><input id=z>",
    );
    assert_eq!(t.js("[p, q].map(h => h.shadowRoot.querySelector('input').checked).join()").replace('"', ""), "true,true");
    assert_eq!(walk(&mut t, false, 4), "a r1 r2 z");
}

#[test]
fn matches_knows_when_the_focus_came_from_the_keyboard() {
    let mut t = page("<body style='margin:0'><button id=b style='width:100px;height:40px'>x</button>");
    assert_eq!(walk(&mut t, false, 1), "b");
    assert_eq!(t.js("b.matches(':focus-visible')"), "true");
    t.js("b.blur()");
    t.click(50, 20);
    assert_eq!(t.js("b.matches(':focus') && !b.matches(':focus-visible')"), "true");
}

#[test]
fn delegation_stops_after_a_bounded_number_of_nested_hosts() {
    let mut t = page("<input id=a><div id=b></div>");
    t.js("function nest(id, n) { let h = document.createElement('input'); h.id = id + 'i'; for (let i = 0; i < n; i++) {
        const o = document.createElement('div'); o.attachShadow({mode: 'open', delegatesFocus: true}).append(h); h = o; }
        h.id = id; b.append(h); return h; }
        nest('near', 10); nest('far', 100)");
    t.js("near.focus()");
    assert_eq!(t.js(FOCUSED).replace('"', ""), "neari");
    t.js("near.blur(); far.focus()");
    assert_eq!(t.js(FOCUSED).replace('"', ""), "BODY");
    // Al pulsar en el relleno del anfitrion, igual.
    t.js("for (const h of [near, far]) h.style.cssText = 'display:block;padding:30px'");
    for (host, focused) in [("near", "neari"), ("far", "BODY")] {
        t.js("document.activeElement.blur()");
        let r = t.rect(host);
        t.click(r[0] as i32 + 5, r[1] as i32 + 5);
        assert_eq!(t.js(FOCUSED).replace('"', ""), focused);
    }
}
