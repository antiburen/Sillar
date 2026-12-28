//! Dialogos con raton y teclado de verdad.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::{InputEvent, Key, Modifiers, MouseButton};

const PAGE: &str = "<!DOCTYPE html><body style='margin:0'>
<button id=behind style='position:absolute;left:0;top:0;width:100px;height:50px'>behind</button>
<dialog id=dl style='position:fixed;left:100px;top:200px;margin:0;width:200px;height:100px'><button id=inside>in</button></dialog>";

#[test]
fn outside_a_modal_dialog_closes_it_only_if_closed_by_any() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js("dl.showModal(); 0");
    t.click(50, 25);
    assert_eq!(t.js("dl.open"), "true");
    t.js("dl.setAttribute('closedby', 'any'); 0");
    // Dentro de su caja, aunque sea el propio dialogo, no.
    t.click(250, 290);
    assert_eq!(t.js("dl.open"), "true");
    t.click(50, 25);
    assert_eq!(t.js("dl.open"), "false");
}

#[test]
fn a_script_measures_the_top_layer_right_after_entering_it() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>#p:popover-open { width: 123px } #dl:modal { width: 321px }</style>
<p>text</p><dialog id=dl>dialog</dialog><div id=p popover>popover</div>",
    );
    // Sin volver a la vista entre medias: el modal ya esta centrado y sus reglas cuentan.
    let measure = "[dl.getBoundingClientRect()].map(r => Math.round(r.top + r.height / 2 - innerHeight / 2)) + ' ' + getComputedStyle(dl).position";
    assert_eq!(t.js(&format!("dl.showModal(); {measure}")), "0 fixed");
    assert_eq!(t.js("dl.close(); dl.show(); getComputedStyle(dl).position"), "absolute");
    assert_eq!(t.js(&format!("dl.close(); dl.showModal(); {measure}")), "0 fixed");
    assert_eq!(t.js("dl.close(); p.showPopover(); const w = getComputedStyle(p).width; p.hidePopover(); w + ' ' + getComputedStyle(p).display"), "123px none");
    // Y el telon ya es del dialogo, como en Chrome.
    assert_eq!(t.js("dl.showModal(); document.elementFromPoint(5, 5).localName"), "dialog");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

const FOCUS: &str = "<!DOCTYPE html><body style='margin:0'><input id=hidden_one><button id=starter>open</button>
<dialog id=dl style='top:200px'><p>text</p><input id=hidden hidden><input id=first><input id=second autofocus></dialog>
<dialog id=bare><p>nothing to focus</p></dialog>";

const ACTIVE: &str = "document.activeElement.id || document.activeElement.localName";

#[test]
fn a_dialog_takes_the_focus_and_gives_it_back() {
    let mut t = Test::scripted();
    t.load(FOCUS);
    t.js("starter.focus(); 0");
    // Primero el que lleva `autofocus`, con `show` como con `showModal`.
    for open in ["dl.show()", "dl.showModal()"] {
        t.js(&format!("{open}; 0"));
        assert_eq!(t.js(ACTIVE), "second", "{open}");
        t.js("dl.close(); 0");
        assert_eq!(t.js(ACTIVE), "starter", "{open}");
    }
    // Sin `autofocus`, el primero al que se llega con el tabulador y se pinta; si no hay, el dialogo.
    t.js("second.removeAttribute('autofocus'); dl.showModal(); 0");
    assert_eq!(t.js(ACTIVE), "first");
    t.key(Key::Escape);
    assert_eq!(t.js(&format!("dl.open + ' ' + ({ACTIVE})")), "false starter");
    t.js("bare.showModal(); 0");
    assert_eq!(t.js(ACTIVE), "bare");
    t.js("bare.close(); 0");
    // Uno no modal cuyo foco ya salio de el no se lo lleva al cerrarse.
    t.js("dl.show(); hidden_one.focus(); dl.close(); 0");
    assert_eq!(t.js(ACTIVE), "hidden_one");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn pressing_the_backdrop_focuses_the_dialog_and_releasing_dismisses_it() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js("dl.setAttribute('closedby', 'any'); dl.showModal(); globalThis.log = [];
        dl.addEventListener('focus', () => log.push('focus'));
        addEventListener('pointerup', () => log.push('up ' + dl.open), true);
        dl.addEventListener('cancel', () => log.push('cancel')); 0");
    t.click(50, 25);
    assert_eq!(t.js("log.join()"), "focus,cancel,up false");
    // Pulsar dentro y soltar fuera no lo cierra.
    t.js("dl.showModal(); 0");
    let (button, mods) = (MouseButton::Left, Modifiers::default());
    t.move_to(250, 290).input(InputEvent::MouseDown { button, x: 250, y: 290, clicks: 1, mods });
    t.move_to(50, 25).input(InputEvent::MouseUp { button, x: 50, y: 25, mods });
    assert_eq!(t.js("dl.open"), "true");
}

#[test]
fn a_dialog_opened_by_its_attribute_closes_as_one_shown() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js("dl.setAttribute('closedby', 'closerequest'); dl.open = true; 0");
    t.key(Key::Escape);
    assert_eq!(t.js("dl.open"), "false");
    // Y quitar el atributo a un modal deja la pagina como estaba.
    t.js("dl.showModal(); dl.removeAttribute('open'); 0");
    assert_eq!(t.js("document.elementFromPoint(50, 25).id"), "behind");
}

#[test]
fn escape_that_empties_a_search_field_leaves_the_dialog_open() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><dialog id=dl><input type=search id=q></dialog>");
    t.js("dl.showModal(); 0");
    t.text("ab");
    t.key(Key::Escape);
    assert_eq!(t.js("dl.open + '|' + q.value"), "true|");
    t.key(Key::Escape);
    assert_eq!(t.js("dl.open"), "false");
}

#[test]
fn autofocus_in_a_closed_dialog_does_not_take_the_focus_of_the_page() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><dialog><input autofocus></dialog><div popover><input autofocus></div><input autofocus id=shown>");
    assert_eq!(t.js(ACTIVE), "shown");
}

#[test]
fn autofocus_takes_the_focus_at_the_next_rendering_with_its_events() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><body><script>var log = [];
         for (const n of ['focus', 'focusin']) addEventListener(n, e => log.push(n + ' ' + e.target.id), true);</script>\
         <input id=hidden autofocus style='display:none'><div tabindex=0 id=box autofocus>x</div><input id=late autofocus>\
         <script>log.push('script ' + document.activeElement.tagName)</script>",
    );
    t.tick(20);
    t.settle();
    // El primero que se pinta, sea o no un control, y despues de los scripts del analizador.
    assert_eq!(t.js("log.join()"), "script BODY,focus box,focusin box");
    assert_eq!(t.js(ACTIVE), "box");

    // Uno puesto por un script tambien vale si nada ha tomado aun el foco.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body><p>x</p>");
    t.js("var seen = 0; const i = document.createElement('input'); i.id = 'made'; i.autofocus = true; i.onfocus = () => seen++; document.body.append(i); 0");
    t.tick(20);
    t.settle();
    assert_eq!(t.js("seen + ' ' + document.activeElement.id"), "1 made");

    // Con el foco ya en otro sitio, no lo quita.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><input id=first><input id=second autofocus><script>first.focus()</script>");
    t.tick(20);
    t.settle();
    assert_eq!(t.js(ACTIVE), "first");

    // Lo de un diálogo cerrado no se apunta: al abrirlo manda su enfoque, y no vuelve después.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><dialog id=dl><input><input id=in autofocus></dialog><script>dl.show(); var first = document.activeElement.id; document.activeElement.blur()</script>");
    t.tick(20);
    t.settle();
    assert_eq!(t.js("first + ' ' + document.activeElement.tagName"), "in BODY");
}

#[test]
fn a_dialog_open_in_the_markup_closes_as_its_closedby_says() {
    // Sin `closedby` un dialogo no modal no se cierra con Escape; con el, si.
    for (closedby, open) in [("", "true"), ("closedby=closerequest", "false"), ("closedby=any", "false"), ("closedby=none", "true")] {
        let mut t = Test::scripted();
        t.load(&format!("<!DOCTYPE html><dialog id=dl open {closedby}><p>x</p></dialog>"));
        t.key(Key::Escape);
        assert_eq!(t.js("dl.open"), open, "{closedby}");
    }
    // Con `any`, tambien pulsando fuera; y el insertado ya abierto.
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><dialog id=dl open closedby=any style='top:200px'><p>x</p></dialog><p>fuera</p>");
    t.click(5, 5);
    assert_eq!(t.js("dl.open"), "false");
    t.js("document.body.insertAdjacentHTML('beforeend', '<dialog id=made open closedby=any>y</dialog>'); 0");
    t.key(Key::Escape);
    assert_eq!(t.js("made.open"), "false");
}
