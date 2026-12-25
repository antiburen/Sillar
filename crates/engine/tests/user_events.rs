//! Los sucesos que dejan las acciones del usuario: la secuencia entera, como la de Chrome 159 con
//! la misma pagina y los mismos gestos.
#![forbid(unsafe_code)]

mod common;
use common::*;
use rsm_engine::host::*;

fn loaded(body: &str, script: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><style>body{{margin:0;font:16px monospace}}{body}<script>var L = [];\n{script}</script>"));
    t
}

/// Lo anotado por la pagina, que queda vacio.
fn log(t: &mut Test) -> String {
    t.js("L.splice(0).join(' ')")
}

fn center(t: &mut Test, id: &str) -> (i32, i32) {
    let r = t.rect(id);
    ((r[0] + r[2] / 2.0) as i32, (r[1] + r[3] / 2.0) as i32)
}

fn down(t: &mut Test, (x, y): (i32, i32), clicks: u8) {
    t.move_to(x, y);
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x, y, clicks, mods: Modifiers::default() });
}

fn up(t: &mut Test, (x, y): (i32, i32)) {
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x, y, mods: Modifiers::default() });
}

/// Pulsar en un sitio, arrastrar y soltar en otro.
fn drag(t: &mut Test, from: (i32, i32), to: (i32, i32)) {
    down(t, from, 1);
    t.input(InputEvent::MouseMove { x: to.0, y: to.1, left: true, mods: Modifiers::default() });
    up(t, to);
}

/// `n` clics seguidos sobre `id`, como los cuenta el sistema.
fn clicks(t: &mut Test, id: &str, n: u8) {
    let at = center(t, id);
    for i in 1..=n {
        down(t, at, i);
        up(t, at);
    }
}

// ---- keydown cancelado ----

fn key_down(t: &mut Test, vk: u16) {
    t.input(InputEvent::KeyDown { key: Key::Other, vk, mods: Modifiers::default() });
}

fn key_up(t: &mut Test, vk: u16) {
    t.input(InputEvent::KeyUp { key: Key::Other, vk, mods: Modifiers::default() });
}

/// Como llega una tecla con caracter: `keydown`, su texto y `keyup`.
fn stroke(t: &mut Test, vk: u16, text: &str) {
    key_down(t, vk);
    t.text(text);
    key_up(t, vk);
}

const TYPING: &str = "for (const k of ['keydown', 'keypress', 'beforeinput', 'input', 'keyup'])
      document.addEventListener(k, e => L.push(k + (e.key ? ':' + e.key : '')), true);";

#[test]
fn cancelar_keydown_no_escribe_el_caracter() {
    let mut t = loaded(
        "</style><input id=i><div id=c contenteditable>x</div>",
        &format!("{TYPING} document.addEventListener('keydown', e => {{ if (e.key === 'a') e.preventDefault(); }});"),
    );
    t.click_on("i");
    stroke(&mut t, 0x41, "a");
    assert_eq!((log(&mut t), t.value("i")), ("keydown:a keyup:a".into(), String::new()));
    stroke(&mut t, 0x42, "b");
    assert_eq!((log(&mut t), t.value("i")), ("keydown:b keypress:b beforeinput input keyup:b".into(), "b".into()));
    // Seguidas, sin soltar la anterior: cada texto va con su `keydown`.
    key_down(&mut t, 0x42);
    t.text("b");
    key_down(&mut t, 0x41);
    t.text("a");
    key_down(&mut t, 0x42);
    t.text("b");
    for vk in [0x42, 0x41, 0x42] {
        key_up(&mut t, vk);
    }
    assert_eq!(t.value("i"), "bbb");
    // Una tecla que da dos caracteres (un acento que no combina) no deja ninguno.
    key_down(&mut t, 0x41);
    t.text("\u{b4}").text("a");
    key_up(&mut t, 0x41);
    assert_eq!(t.value("i"), "bbb");
    // En una zona editable, igual.
    t.click_on("c");
    log(&mut t);
    stroke(&mut t, 0x41, "a");
    assert_eq!((log(&mut t), t.js("c.textContent")), ("keydown:a keyup:a".into(), "x".into()));
}

/// El atajo que enfoca el buscador: su caracter no queda escrito en el.
#[test]
fn un_atajo_cancelado_no_se_escribe_donde_lleva_el_foco() {
    let mut t = loaded("</style><input id=i>", "document.onkeydown = e => { if (e.key === '/') { e.preventDefault(); i.focus(); } };");
    stroke(&mut t, 0xBF, "/");
    assert_eq!((t.js("document.activeElement.id"), t.value("i")), ("i".into(), String::new()));
}

#[test]
fn el_anfitrion_sabe_si_se_cancelo_la_tecla() {
    let mut t = loaded("</style><input id=i>", "document.onkeydown = e => { if (e.key === 'a') e.preventDefault(); };");
    key_down(&mut t, 0x41);
    assert!(t.page.keydown_cancelled());
    key_up(&mut t, 0x41);
    assert!(!t.page.keydown_cancelled());
    key_down(&mut t, 0x42);
    assert!(!t.page.keydown_cancelled());
}

/// Cancelar el `keydown` 229, el de las teclas de un IME, no quita lo que compone.
#[test]
fn cancelar_la_tecla_de_un_ime_no_quita_su_texto() {
    let mut t = loaded("</style><input id=i>", "document.onkeydown = e => e.preventDefault();");
    t.click_on("i");
    key_down(&mut t, 229);
    t.input(InputEvent::ImeCommit("\u{f1}".into()));
    t.text("o");
    key_up(&mut t, 229);
    assert_eq!(t.value("i"), "\u{f1}o");
}

// ---- controles desactivados ----

const NAMES: &str = "var nm = n => n === window ? 'win' : n === document ? 'doc' : n.id || n.nodeName;";

/// El documento en captura y cada elemento de `list`, con su fase y, en el `click`, su ruta.
fn heard(list: &str) -> String {
    format!(
        "{NAMES} for (const k of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click', 'dblclick']) {{
           document.addEventListener(k, e => L.push(k + '@' + nm(e.target) + (e.detail ? ':' + e.detail : '')), true);
           for (const n of [{list}]) n.addEventListener(k, e => L.push('[' + n.id + ']' + k + '/' + e.eventPhase +
             (k == 'click' ? '/' + e.composedPath().map(x => x.id || x.nodeName || 'win').join('>') : '')));
         }}"
    )
}

fn controls() -> Test {
    loaded(
        "</style><div id=wrap><fieldset id=fs disabled><legend>x</legend><button id=fb>boton</button> <span id=fd>texto</span> <a id=fa href='#z'>enlace</a></fieldset>
         <button id=b disabled><span id=s1><span id=s2>hijo hondo</span></span></button></div>",
        &heard("fb, fd, fa, fs, b, s1, s2"),
    )
}

#[test]
fn un_control_desactivado_solo_da_los_de_puntero() {
    let mut t = controls();
    clicks(&mut t, "fb", 1);
    assert_eq!(log(&mut t), "pointerdown@fb [fb]pointerdown/2 [fs]pointerdown/3 pointerup@fb [fb]pointerup/2 [fs]pointerup/3");
    // Un `fieldset` desactivado no corta lo que no es un control.
    clicks(&mut t, "fd", 1);
    assert_eq!(
        log(&mut t),
        "pointerdown@fd [fd]pointerdown/2 [fs]pointerdown/3 mousedown@fd:1 [fd]mousedown/2 [fs]mousedown/3 pointerup@fd [fd]pointerup/2 [fs]pointerup/3 \
         mouseup@fd:1 [fd]mouseup/2 [fs]mouseup/3 click@fd:1 [fd]click/2/fd>fs>wrap>BODY>HTML>#document>win [fs]click/3/fd>fs>wrap>BODY>HTML>#document>win"
    );
    clicks(&mut t, "fa", 1);
    assert!(log(&mut t).ends_with("[fs]click/3/fa>fs>wrap>BODY>HTML>#document>win"));
    assert_eq!(t.js("location.hash"), "#z");
}

/// Lo de dentro de un boton desactivado oye los del raton; el boton y lo de fuera, no.
#[test]
fn los_hijos_de_un_control_desactivado_los_oyen_solo_ellos() {
    let mut t = controls();
    clicks(&mut t, "s2", 3);
    let once = "pointerdown@s2 [s2]pointerdown/2 [s1]pointerdown/3 [b]pointerdown/3 [s2]mousedown/2 [s1]mousedown/3 \
                pointerup@s2 [s2]pointerup/2 [s1]pointerup/3 [b]pointerup/3 [s2]mouseup/2 [s1]mouseup/3 [s2]click/2/s2>s1 [s1]click/3/s2>s1";
    assert_eq!(log(&mut t), format!("{once} {once} [s2]dblclick/2 [s1]dblclick/3 {once}"));
    // Los del script llegan arriba como siempre.
    t.js("s2.click()");
    assert_eq!(
        log(&mut t),
        "click@s2 [s2]click/2/s2>s1>b>wrap>BODY>HTML>#document>win [s1]click/3/s2>s1>b>wrap>BODY>HTML>#document>win [b]click/3/s2>s1>b>wrap>BODY>HTML>#document>win"
    );
}

fn two_buttons(script: &str) -> Test {
    loaded(
        "button,span{font:16px monospace}</style><div id=wrap><button id=b disabled><span id=s>hijo</span></button><button id=en><span id=es>si</span></button></div>",
        &format!(
            "{NAMES} for (const k of ['pointerdown', 'pointerup', 'mousedown', 'mouseup', 'click'])
               document.addEventListener(k, e => L.push(k + '@' + nm(e.target) + (e.detail ? ':' + e.detail : '')), true);
             for (const n of [b, s, en]) for (const k of ['pointerdown', 'mousedown', 'mouseup', 'click'])
               n.addEventListener(k, e => L.push('[' + n.id + ' oye ' + k + ']'));
             {script}"
        ),
    )
}

#[test]
fn de_un_control_a_otro_y_desactivarlo_a_medias() {
    let mut t = two_buttons("");
    let (on, off) = (center(&mut t, "es"), center(&mut t, "s"));
    drag(&mut t, on, off);
    assert_eq!(log(&mut t), "pointerdown@es [en oye pointerdown] mousedown@es:1 [en oye mousedown] pointerup@s [s oye mouseup] click@wrap:1");
    drag(&mut t, off, on);
    assert_eq!(log(&mut t), "pointerdown@s [s oye pointerdown] [b oye pointerdown] [s oye mousedown] pointerup@es mouseup@es:1 [en oye mouseup] click@wrap:1");
    for (when, want) in [
        ("pointerdown", "pointerdown@es [en oye pointerdown] pointerup@es"),
        ("mousedown", "pointerdown@es [en oye pointerdown] mousedown@es:1 [en oye mousedown] pointerup@es"),
        ("mouseup", "pointerdown@es [en oye pointerdown] mousedown@es:1 [en oye mousedown] pointerup@es mouseup@es:1 [en oye mouseup]"),
    ] {
        let mut t = two_buttons(&format!("en.on{when} = () => en.disabled = true;"));
        clicks(&mut t, "es", 1);
        assert_eq!(log(&mut t), want, "{when}");
    }
}

#[test]
fn una_casilla_desactivada_no_cambia() {
    let mut t = loaded("</style><input id=c type=checkbox disabled><button id=b type=button disabled>x</button>", "b.onclick = () => L.push('pulsado');");
    clicks(&mut t, "c", 2);
    clicks(&mut t, "b", 1);
    assert_eq!((t.js("c.checked + ''"), log(&mut t)), ("false".into(), String::new()));
}

// ---- a quien va el clic ----

fn page() -> Test {
    loaded(
        "#wrap div,#wrap p{margin:0;height:30px}button,input{font:16px monospace}span.x{display:inline-block;width:100px}</style>
         <div id=wrap><button id=bt><span id=s1 class=x>uno</span><span id=s2 class=x>dos</span></button>
         <a id=ln href='#ancla'><span id=a1 class=x>uno</span><span id=a2 class=x>dos</span></a>
         <p id=p1>primer parrafo de texto</p><div id=card><span id=c1>texto de tarjeta larga</span></div>
         <button id=rm><span id=r1 class=x>quita</span><span id=r2 class=x>queda</span></button>
         <label id=lab><input id=cb type=checkbox> etiqueta larga de prueba</label></div>",
        &format!(
            "{NAMES} for (const k of ['mousedown', 'mouseup', 'click', 'dblclick', 'focus', 'selectstart'])
               document.addEventListener(k, e => L.push(k + '@' + nm(e.target) + (e.detail ? ':' + e.detail : '')), true);"
        ),
    )
}

#[test]
fn el_clic_va_a_lo_que_contiene_donde_se_pulso_y_donde_se_solto() {
    let mut t = page();
    let (from, to) = (center(&mut t, "s1"), center(&mut t, "s2"));
    drag(&mut t, from, to);
    assert_eq!(log(&mut t), "mousedown@s1:1 focus@bt mouseup@s2:1 click@bt:1");
    let (from, to) = (center(&mut t, "s1"), center(&mut t, "p1"));
    drag(&mut t, from, to);
    assert!(log(&mut t).ends_with("mouseup@p1:1 click@wrap:1"));
    // Con lo pulsado quitado por un oyente, al pulsar o al soltar, no hay clic.
    for (when, release) in [("mousedown", "r2"), ("mouseup", "r1")] {
        let mut t = page();
        t.js(&format!("r1.on{when} = () => r1.remove()"));
        let from = center(&mut t, "r1");
        down(&mut t, from, 1);
        // Quitado lo de delante, lo de detras ha cambiado de sitio.
        let to = if release == "r1" { from } else { center(&mut t, release) };
        up(&mut t, to);
        assert_eq!(log(&mut t), format!("mousedown@r1:1 focus@rm mouseup@{release}:1"), "{when}");
    }
}

#[test]
fn quitar_lo_pulsado_en_mousedown_no_selecciona_lo_de_alrededor() {
    let mut t = loaded(
        "</style><div style=height:40px><button id=q>quita</button></div><div id=otro style=height:40px>texto</div>",
        "q.onmousedown = () => q.remove();",
    );
    let at = center(&mut t, "q");
    drag(&mut t, at, at);
    assert_eq!(t.js("getSelection().rangeCount"), "0");
}

/// Chrome empieza a arrastrar el enlace: moverse por el con el boton pulsado no lo sigue.
#[test]
fn arrastrar_un_enlace_no_lo_pulsa() {
    let mut t = page();
    let (from, to) = (center(&mut t, "a1"), center(&mut t, "a2"));
    drag(&mut t, from, to);
    assert!(!log(&mut t).contains("click"));
    assert_eq!(t.js("location.hash"), "");
    // Sin apenas moverse, si.
    drag(&mut t, from, (from.0 + 3, from.1));
    assert!(log(&mut t).contains("click@a1:1"));
    assert_eq!(t.js("location.hash"), "#ancla");
}

#[test]
fn seleccionar_arrastrando_tambien_da_clic() {
    let mut t = page();
    let r = t.rect("c1");
    let y = (r[1] + r[3] / 2.0) as i32;
    drag(&mut t, ((r[0] + 5.0) as i32, y), ((r[0] + 90.0) as i32, y));
    assert_eq!(log(&mut t), "mousedown@c1:1 selectstart@#text mouseup@c1:1 click@c1:1");
    assert!(t.js("String(getSelection()).length > 3") == "true");
}

/// La etiqueta cuyo texto se acaba de seleccionar arrastrando no pulsa su casilla; con un doble
/// clic, que tambien selecciona, si.
#[test]
fn seleccionar_el_texto_de_una_etiqueta_no_pulsa_su_casilla() {
    let mut t = page();
    let r = t.rect("lab");
    let y = (r[1] + r[3] / 2.0) as i32;
    drag(&mut t, ((r[0] + 40.0) as i32, y), ((r[0] + 180.0) as i32, y));
    assert_eq!(log(&mut t), "mousedown@lab:1 selectstart@#text mouseup@lab:1 click@lab:1");
    assert_eq!(t.js("cb.checked + ''"), "false");
    t.js("getSelection().removeAllRanges(); var n = 0; cb.onclick = () => n++");
    let at = ((r[0] + 60.0) as i32, y);
    for i in 1..=2 {
        down(&mut t, at, i);
        up(&mut t, at);
    }
    assert_eq!(t.js("n + ''"), "2");
}

#[test]
fn doble_clic_y_cuenta_de_clics() {
    let once = |n: u8| format!("mousedown@c1:{n} selectstart@#text mouseup@c1:{n} click@c1:{n}");
    let mut t = page();
    clicks(&mut t, "c1", 4);
    assert_eq!(log(&mut t), format!("{} {} dblclick@c1:2 {} {}", once(1), once(2), once(3), once(4)));
    // Cancelar `mousedown` o `click` no quita el doble clic.
    let mut t = page();
    t.js("document.addEventListener('mousedown', e => e.preventDefault())");
    clicks(&mut t, "c1", 2);
    assert_eq!(log(&mut t), "mousedown@c1:1 mouseup@c1:1 click@c1:1 mousedown@c1:2 mouseup@c1:2 click@c1:2 dblclick@c1:2");
    let mut t = page();
    t.js("document.addEventListener('click', e => e.preventDefault())");
    clicks(&mut t, "c1", 2);
    assert_eq!(log(&mut t), format!("{} {} dblclick@c1:2", once(1), once(2)));
    // El segundo clic, en otro elemento: el doble clic es suyo.
    let mut t = page();
    let (first, second) = (center(&mut t, "s1"), center(&mut t, "s2"));
    down(&mut t, first, 1);
    up(&mut t, first);
    down(&mut t, second, 2);
    up(&mut t, second);
    assert_eq!(log(&mut t), "mousedown@s1:1 focus@bt mouseup@s1:1 click@s1:1 mousedown@s2:2 mouseup@s2:2 click@s2:2 dblclick@s2:2");
}
