//! Los sucesos que dejan las acciones del usuario: la secuencia entera, como la de Chrome 159 con
//! la misma pagina y los mismos gestos.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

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

// ---- arrastrar o pulsar ----

const DRAGGABLES: &str = "a,img,#dv{position:absolute;top:20px;width:100px;height:50px}</style><a id=a1 href=#uno style=left:0>enlace</a>
    <img id=im src=x style=left:120px><a id=a2 href=#dos style=left:240px><img id=dentro src=x style=left:0;top:0></a>
    <div id=dv draggable=true style=left:360px>suelto</div>";

fn draggables() -> Test {
    loaded(
        DRAGGABLES,
        "var nm = n => n.id || n.nodeName;
         for (const k of ['mousedown', 'dragstart', 'pointercancel', 'dragend', 'mouseup', 'click'])
           document.addEventListener(k, e => L.push(k + '@' + nm(e.target)), true);",
    )
}

/// Pulsar en `id`, pasar por los desplazamientos de `path` y soltar en el ultimo.
fn gesture(t: &mut Test, id: &str, path: &[(i32, i32)]) -> String {
    let at = center(t, id);
    down(t, at, 1);
    let mut to = at;
    for (dx, dy) in path {
        to = (at.0 + dx, at.1 + dy);
        t.input(InputEvent::MouseMove { x: to.0, y: to.1, left: true, mods: Modifiers::default() });
    }
    log(t);
    up(t, to);
    let after = log(t);
    t.js("location.hash = ''");
    after
}

/// Como en Chrome, al pasar de cuatro pixeles lo pulsado es un arrastre, aunque se vuelva al
/// sitio antes de soltar: ni `mouseup` ni clic.
#[test]
fn moverse_cuatro_pixeles_es_arrastrar_y_ya_no_hay_clic() {
    for id in ["a1", "im", "dentro", "dv"] {
        let mut t = draggables();
        assert_eq!(gesture(&mut t, id, &[(3, -3)]), format!("mouseup@{id} click@{id}"), "{id}");
        for path in [&[(4, 0)][..], &[(0, 4)], &[(-10, 0), (0, 0)]] {
            assert_eq!(gesture(&mut t, id, path), "", "{id} {path:?}");
        }
        // Y la pulsacion siguiente es la de siempre.
        assert_eq!(gesture(&mut t, id, &[]), format!("mouseup@{id} click@{id}"), "{id}");
    }
    let mut t = draggables();
    let at = center(&mut t, "a1");
    down(&mut t, at, 1);
    log(&mut t);
    for x in [10, 30] {
        t.input(InputEvent::MouseMove { x: at.0 + x, y: at.1, left: true, mods: Modifiers::default() });
    }
    assert_eq!(log(&mut t), "dragstart@a1 pointercancel@a1 dragend@a1");
}

/// Lo que en Chrome impide el arrastre deja el clic como estaba.
#[test]
fn lo_que_impide_arrastrar_deja_el_clic() {
    let cases = [
        ("", "document.addEventListener('mousedown', e => e.preventDefault())"),
        ("", "document.addEventListener('dragstart', e => e.preventDefault())"),
        ("", "for (const e of document.querySelectorAll('a, img, #dv')) e.ondragstart = () => false"),
        ("", "for (const e of document.querySelectorAll('a, img, #dv')) e.style.webkitUserDrag = 'none'"),
        ("", "for (const e of document.querySelectorAll('a, img, #dv')) e.draggable = false"),
    ];
    for (_, script) in cases {
        let mut t = draggables();
        t.js(&format!("{script}; 0"));
        // Un enlace con `draggable=false` no impide arrastrar la imagen que lleva.
        for id in ["a1", "im", "dv"] {
            assert_eq!(gesture(&mut t, id, &[(6, 0)]), format!("mouseup@{id} click@{id}"), "{id} {script}");
        }
    }
}

#[test]
fn lo_que_se_arrastra_es_lo_mas_cercano_que_se_deja() {
    let mut t = draggables();
    let started = |t: &mut Test| {
        let at = center(t, "dentro");
        down(t, at, 1);
        log(t);
        t.input(InputEvent::MouseMove { x: at.0 + 8, y: at.1, left: true, mods: Modifiers::default() });
        let out = log(t);
        up(t, (at.0 + 8, at.1));
        out
    };
    assert!(started(&mut t).starts_with("dragstart@dentro "));
    t.js("dentro.style.webkitUserDrag = 'none'");
    assert!(started(&mut t).starts_with("dragstart@a2 "));
    // `-webkit-user-drag: element` arrastra lo que de si no se arrastra.
    let mut t = loaded("</style><div id=d style='-webkit-user-drag:element;width:80px'>texto</div>", "d.ondragstart = () => L.push('dragstart');");
    let at = center(&mut t, "d");
    drag(&mut t, at, (at.0 + 8, at.1));
    assert_eq!(log(&mut t), "dragstart");
    assert_eq!(t.js("getComputedStyle(d).webkitUserDrag"), "element");
}

// ---- Intro ----

fn press_enter(t: &mut Test, id: &str) -> String {
    t.js(&format!("document.getElementById('{id}').focus(); L.length = 0"));
    t.input(InputEvent::KeyDown { key: Key::Enter, vk: 13, mods: Modifiers::default() });
    t.input(InputEvent::KeyUp { key: Key::Enter, vk: 13, mods: Modifiers::default() });
    log(t)
}

const RECORD: &str = "var nm = n => n.id || n.nodeName;
    for (const k of ['keydown', 'keypress', 'beforeinput', 'textInput', 'input', 'change', 'click', 'invalid', 'keyup'])
      document.addEventListener(k, e => {
        let s = k + '@' + nm(e.target);
        if (k === 'keypress') s += '(' + [e.key, e.code, e.keyCode, e.charCode] + ')';
        if (k === 'beforeinput' || k === 'input') s += '(' + e.inputType + ',' + JSON.stringify(e.data) + ')';
        if (k === 'textInput') s += '(' + [e.constructor.name, JSON.stringify(e.data), e.bubbles, e.cancelable, e.composed, e.view === window] + ')';
        if (k === 'click') s += '(' + [e.detail, JSON.stringify(e.pointerType), e.pointerId, e.isTrusted] + ')';
        L.push(s);
      }, true);
    document.addEventListener('submit', e => { L.push('submit:' + (e.submitter && e.submitter.id)); e.preventDefault(); });";

fn forms_page() -> Test {
    loaded(
        "</style><form id=f><input id=a><input id=cb type=checkbox><input id=g type=range><input id=d type=date><button id=o type=button>o</button><button id=s>s</button></form>
         <form><input id=solo></form><form><input id=h1><input id=h2></form><form><input id=req required><button id=rb>b</button></form>
         <form><input id=m><button disabled>b</button></form><button id=btn>b</button><a id=ln href=#x>l</a><details><summary id=sum>r</summary>x</details>",
        RECORD,
    )
}

const ENTER: &str = "(Enter,Enter,13,13)";

#[test]
fn intro_en_un_campo_pulsa_el_boton_por_defecto() {
    let mut t = forms_page();
    let click = "click@s(0,\"\",-1,true) submit:s";
    t.js("a.focus()");
    t.text("x");
    log(&mut t);
    t.input(InputEvent::KeyDown { key: Key::Enter, vk: 13, mods: Modifiers::default() });
    assert_eq!(log(&mut t), format!("keydown@a keypress@a{ENTER} beforeinput@a(insertLineBreak,null) change@a {click}"));
    t.input(InputEvent::KeyUp { key: Key::Enter, vk: 13, mods: Modifiers::default() });
    log(&mut t);
    for id in ["cb", "g", "d"] {
        assert_eq!(press_enter(&mut t, id), format!("keydown@{id} keypress@{id}{ENTER} {click} keyup@{id}"));
    }
    let typed = |id: &str| format!("keydown@{id} keypress@{id}{ENTER} beforeinput@{id}(insertLineBreak,null)");
    // Sin boton, un solo campo se envia; dos, no. Con el boton desactivado, tampoco.
    assert_eq!(press_enter(&mut t, "solo"), format!("{} submit:null keyup@solo", typed("solo")));
    assert_eq!(press_enter(&mut t, "h1"), format!("{} keyup@h1", typed("h1")));
    assert_eq!(press_enter(&mut t, "m"), format!("{} keyup@m", typed("m")));
    assert_eq!(press_enter(&mut t, "req"), format!("{} click@rb(0,\"\",-1,true) invalid@req keyup@req", typed("req")));
    // Un campo que no se puede escribir no pide partir la linea, y se envia igual.
    t.js("a.readOnly = true");
    assert_eq!(press_enter(&mut t, "a"), format!("keydown@a keypress@a{ENTER} {click} keyup@a"));
}

#[test]
fn cancelar_intro_no_envia() {
    let mut t = forms_page();
    for (kind, seen) in [
        ("keydown", "keydown@a keyup@a".to_string()),
        ("keypress", format!("keydown@a keypress@a{ENTER} keyup@a")),
        ("beforeinput", format!("keydown@a keypress@a{ENTER} beforeinput@a(insertLineBreak,null) keyup@a")),
        ("click", format!("keydown@a keypress@a{ENTER} beforeinput@a(insertLineBreak,null) click@s(0,\"\",-1,true) keyup@a")),
    ] {
        t.js(&format!("var stop = e => e.preventDefault(); addEventListener('{kind}', stop, true); 0"));
        assert_eq!(press_enter(&mut t, "a"), seen);
        t.js(&format!("removeEventListener('{kind}', stop, true)"));
    }
}

#[test]
fn intro_en_botones_y_enlaces() {
    let mut t = forms_page();
    for id in ["btn", "o", "sum"] {
        assert_eq!(press_enter(&mut t, id), format!("keydown@{id} keypress@{id}{ENTER} click@{id}(0,\"\",-1,true) keyup@{id}"));
    }
    // Un enlace se sigue sin `keypress`.
    assert_eq!(press_enter(&mut t, "ln"), "keydown@ln click@ln(0,\"\",-1,true) keyup@ln");
    assert_eq!(t.js("location.hash"), "#x");
    // Si `keydown` mueve el foco, Intro es de lo que ahora lo tiene.
    t.js("a.onkeydown = () => btn.focus()");
    assert_eq!(press_enter(&mut t, "a"), format!("keydown@a keypress@btn{ENTER} click@btn(0,\"\",-1,true) keyup@btn"));
}

#[test]
fn text_input_va_entre_before_input_e_input_y_puede_impedirlo() {
    let text = |id: &str, data: &str| format!("textInput@{id}(TextEvent,{data},true,true,true,true)");
    let mut t = loaded("</style><input id=i><textarea id=ta></textarea><div id=ce contenteditable>x</div>", RECORD);
    t.js("i.focus()");
    t.text("q");
    assert_eq!(log(&mut t), format!("keypress@i(q,,113,113) beforeinput@i(insertText,\"q\") {} input@i(insertText,\"q\")", text("i", "\"q\"")));
    assert_eq!(
        press_enter(&mut t, "ta"),
        format!("keydown@ta keypress@ta{ENTER} beforeinput@ta(insertLineBreak,null) {} input@ta(insertLineBreak,null) keyup@ta", text("ta", "\"\\n\""))
    );
    let seen = press_enter(&mut t, "ce");
    assert!(seen.starts_with(&format!("keydown@ce keypress@ce{ENTER} beforeinput@ce(insertParagraph,null) {} input@ce(", text("ce", "\"\\n\""))), "{seen}");
    t.js("addEventListener('textInput', e => e.preventDefault(), true); ta.value = ''; ce.textContent = 'x'");
    for id in ["i", "ta", "ce"] {
        t.js(&format!("{id}.focus(); L.length = 0"));
        t.text("z");
        let seen = log(&mut t);
        assert!(seen.ends_with(&text(id, "\"z\"")), "{id}: {seen}");
    }
    assert_eq!((t.value("i"), t.value("ta"), t.js("ce.textContent")), ("q".into(), String::new(), "x".into()));
}

/// Con `pointerdown` impedido no hay sucesos de raton mientras dura la pulsacion, ni foco, ni
/// seleccion, ni arrastre; el clic, si.
#[test]
fn impedir_pointerdown_deja_solo_los_de_puntero_y_el_clic() {
    let mut t = loaded(
        "#i,#d,#a,#p{position:absolute;left:0;width:200px;height:30px}#i{top:0}#d{top:40px}#a{top:80px}#p{top:120px}</style>
         <input id=i><div id=d draggable=true>suelto</div><a id=a href=#ancla>enlace</a><p id=p>texto</p>",
        "var nm = n => n.id || n.nodeName;
         for (const k of ['pointerdown', 'mousedown', 'selectstart', 'focus', 'dragstart', 'pointercancel', 'pointermove', 'mousemove', 'pointerup', 'mouseup', 'click'])
           document.addEventListener(k, e => L.push(k + '@' + nm(e.target)), true);
         addEventListener('pointerdown', e => e.preventDefault(), true);",
    );
    for id in ["i", "d", "a", "p"] {
        let at = center(&mut t, id);
        t.move_to(at.0, at.1);
        log(&mut t);
        down(&mut t, at, 1);
        t.input(InputEvent::MouseMove { x: at.0 + 9, y: at.1, left: true, mods: Modifiers::default() });
        up(&mut t, (at.0 + 9, at.1));
        // Entre pulsar y soltar, ni un suceso de raton.
        let seen = log(&mut t);
        assert!(seen.contains(&format!("pointerdown@{id} pointermove@{id} pointerup@{id} click@{id}")), "{seen}");
    }
    assert_eq!(t.js("document.activeElement.nodeName + ' ' + String(getSelection())"), "BODY ");
    // Suelto el boton, los de raton vuelven.
    let at = center(&mut t, "p");
    t.move_to(at.0 + 1, at.1);
    assert_eq!(log(&mut t), "pointermove@p mousemove@p");
}

/// Sin quien lleve el arrastre, el que la pagina no cancela acaba en el acto: `pointercancel` y
/// `dragend` sin efecto, y la lista se queda como estaba.
#[test]
fn un_arrastre_que_nadie_lleva_se_cancela_al_empezar() {
    let mut t = loaded(
        "li{width:200px;height:30px}ul{margin:0;padding:0}</style><ul id=u><li id=a draggable=true>uno</li><li id=b draggable=true>dos</li></ul>",
        "var dt;
         for (const k of ['pointerdown', 'mousedown', 'dragstart', 'pointercancel', 'drag', 'dragover', 'drop', 'dragend', 'pointerup', 'mouseup', 'click', 'mousemove'])
           document.addEventListener(k, e => {
             if (k === 'dragstart') { dt = e.dataTransfer; dt.setData('text/plain', 'x'); e.target.classList.add('arrastrando'); }
             if (k === 'dragend') { e.target.classList.remove('arrastrando'); L.push(e.dataTransfer.dropEffect); }
             L.push(k + '@' + e.target.id);
           }, true);",
    );
    let (from, to) = (center(&mut t, "a"), center(&mut t, "b"));
    drag(&mut t, from, to);
    // Desde que se pulsa: ni `drag`, ni `dragover`, ni `mouseup`, ni clic.
    let seen = log(&mut t);
    assert!(seen.contains("pointerdown@a mousedown@a mousemove@b dragstart@a pointercancel@b none dragend@a"), "{seen}");
    assert!(!["drag@", "dragover", "drop", "mouseup", "pointerup", "click"].iter().any(|k| seen.contains(k)), "{seen}");
    assert_eq!(t.js("[a.className, u.textContent, dt.types.length, dt.getData('text/plain'), dt.items.length].join()"), ",unodos,0,,0");
    // La pagina tampoco puede escribir ya en el.
    assert_eq!(t.js("dt.setData('text/plain', 'y'); dt.getData('text/plain')"), "");
}

// ---- donde esta el raton en la pantalla ----

/// Pantalla de 1920x1080, ventana en (200, 100) y el viewport del documento en (210, 180), en px
/// fisicos.
fn on_screen(t: &mut Test) {
    let r = |x, y, width, height| sillar_webapi::Rect { x, y, width, height };
    let screen = r(0.0, 0.0, 1920.0, 1080.0);
    let info = sillar_webapi::ScreenInfo { screen, avail: screen, window: r(200.0, 100.0, 1000.0, 800.0), view: r(210.0, 180.0, 800.0, 600.0), zoom: 0.0 };
    t.page.set_screen(&mut t.host, info);
}

const PLACES: &str = "const n = v => +v.toFixed(2);
    for (const k of ['pointerdown', 'pointermove', 'mousemove', 'mousedown', 'click', 'wheel'])
      addEventListener(k, e => L.push(k + ':' + [e.clientX, e.clientY, e.screenX, e.screenY].map(n)));";

fn visit(t: &mut Test, (x, y): (i32, i32)) -> String {
    down(t, (x, y), 1);
    up(t, (x, y));
    t.input(InputEvent::Wheel { x, y, dx: 0.0, dy: -1.0, precise: false, mods: Modifiers::default() });
    // Cada suceso una vez: aqui cuenta donde dice estar, no cuantas veces se mueve.
    let mut seen: Vec<String> = Vec::new();
    for e in log(t).split(' ') {
        if !seen.iter().any(|s| s == e) {
            seen.push(e.into());
        }
    }
    seen.join(" ")
}

/// Como Chrome: `screenX` es la posicion en la pantalla en DIP (no la del documento), los
/// `MouseEvent` y el clic llevan enteros y los de puntero decimales, y el zoom de la pagina no
/// cambia nada de la pantalla.
#[test]
fn screen_x_es_la_posicion_en_la_pantalla() {
    let mut t = loaded("</style>", PLACES);
    on_screen(&mut t);
    let same = |p: &str, m: &str| format!("pointermove:{p} mousemove:{m} pointerdown:{p} mousedown:{m} click:{m} wheel:{m}");
    assert_eq!(visit(&mut t, (101, 91)), same("101,91,311,271", "101,91,311,271"));
    assert_eq!(t.js("[screenX, screenY, screen.width]"), "200,100,1920");

    let mut t = Test { page: Test::sized(800, 600, 1.5).page, ..Test::scripted() };
    t.load(&format!("<!DOCTYPE html><style>body{{margin:0}}</style><script>var L = [];\n{PLACES}</script>"));
    on_screen(&mut t);
    assert_eq!(visit(&mut t, (100, 91)), same("66.67,60.67,206.67,180.67", "66,60,206,180"));
    assert_eq!(t.js("[screenX, screenY, screen.width]"), "133,67,1280");

    let mut t = loaded("</style>", PLACES);
    on_screen(&mut t);
    t.page.set_zoom(&mut t.host, 2.0);
    assert_eq!(visit(&mut t, (101, 91)), same("50.5,45.5,311,271", "50,45,311,271"));
    assert_eq!(t.js("[screenX, screenY, screen.width, matchMedia('(device-width: 1920px)').matches]"), "200,100,1920,true");
}

// ---- botones derecho y central, `:active`, movimientos ----

/// Cada suceso con su destino y, los del raton, `button`, `buttons` y `detail`.
const NOTE: &str = "const nm = n => n.id || (n.nodeName || '').toLowerCase();
    const note = e => { let x = e.type + '@' + nm(e.target);
      if (e instanceof MouseEvent && !e.type.endsWith('move')) x += '(' + e.button + ',' + e.buttons + ',' + e.detail + ')';
      if (e.type.endsWith('move')) x += '(' + e.buttons + ')';
      if (e instanceof KeyboardEvent) x += '(' + e.key + ',' + e.keyCode + ',' + e.charCode + ')';
      L.push(x); if (PD[e.type]) e.preventDefault(); };
    var PD = {};
    for (const t of ['pointerdown', 'mousedown', 'pointermove', 'mousemove', 'pointerup', 'mouseup', 'click', 'auxclick',
      'contextmenu', 'selectstart', 'focus', 'blur', 'dragstart', 'pointercancel', 'keypress', 'beforeinput', 'input', 'change', 'submit'])
      document.addEventListener(t, note, true);";

fn buttons_page() -> Test {
    loaded(
        "div>*{display:block;width:200px;height:30px;margin:0;padding:0;border:0}</style>
        <div id=w><div id=t tabindex=-1>texto de arriba</div><input id=i value='abc def ghi'><button id=b>boton</button>
        <button id=off disabled>no</button><a id=a href='#x'>enlace</a></div>",
        NOTE,
    )
}

fn press_with(t: &mut Test, (x, y): (i32, i32), button: MouseButton) {
    t.input(InputEvent::MouseDown { button, x, y, clicks: 1, mods: Modifiers::default() });
}

fn release_with(t: &mut Test, (x, y): (i32, i32), button: MouseButton) {
    t.input(InputEvent::MouseUp { button, x, y, mods: Modifiers::default() });
}

/// Pone el raton sobre `id`, vacia el registro y pulsa y suelta `button`.
fn aux_click(t: &mut Test, id: &str, button: MouseButton) -> String {
    t.js("document.activeElement.blur(); 0");
    let at = center(t, id);
    t.move_to(at.0, at.1);
    log(t);
    press_with(t, at, button);
    release_with(t, at, button);
    log(t)
}

#[test]
fn derecho_y_central_avisan_como_el_izquierdo_y_llevan_el_foco() {
    let mut t = buttons_page();
    for id in ["b", "a"] {
        assert_eq!(
            aux_click(&mut t, id, MouseButton::Right),
            "pointerdown@ID(2,2,0) mousedown@ID(2,2,1) focus@ID pointerup@ID(2,0,0) mouseup@ID(2,0,1) auxclick@ID(2,0,1) contextmenu@ID(2,0,0)"
                .replace("ID", id)
        );
        assert_eq!(t.js("document.activeElement.id"), id);
        assert_eq!(
            aux_click(&mut t, id, MouseButton::Middle),
            "pointerdown@ID(1,4,0) mousedown@ID(1,4,1) focus@ID pointerup@ID(1,0,0) mouseup@ID(1,0,1) auxclick@ID(1,0,1)".replace("ID", id)
        );
    }
    // El enlace pulsado con el central se abre detras; impedir `auxclick` lo evita.
    let asked = t.host.navigations.len();
    t.js("PD.auxclick = 1; 0");
    aux_click(&mut t, "a", MouseButton::Middle);
    assert_eq!(t.host.navigations.len(), asked);
}

#[test]
fn derecho_en_lo_desactivado_y_con_lo_impedido() {
    let mut t = buttons_page();
    assert_eq!(aux_click(&mut t, "off", MouseButton::Right), "pointerdown@off(2,2,0) pointerup@off(2,0,0) auxclick@off(2,0,1) contextmenu@off(2,0,0)");
    t.js("PD.mousedown = 1; 0");
    assert_eq!(
        aux_click(&mut t, "i", MouseButton::Right),
        "pointerdown@i(2,2,0) mousedown@i(2,2,1) pointerup@i(2,0,0) mouseup@i(2,0,1) auxclick@i(2,0,1) contextmenu@i(2,0,0)"
    );
    assert_eq!(t.js("document.activeElement.tagName"), "BODY");
    t.js("PD = { pointerdown: 1 }; 0");
    assert_eq!(aux_click(&mut t, "i", MouseButton::Right), "pointerdown@i(2,2,0) pointerup@i(2,0,0) auxclick@i(2,0,1) contextmenu@i(2,0,0)");
    assert!(t.host.menus.len() == 3);
    // Impedir `contextmenu` deja sin menu.
    t.js("PD = { contextmenu: 1 }; 0");
    aux_click(&mut t, "i", MouseButton::Right);
    assert_eq!(t.host.menus.len(), 3);
}

#[test]
fn soltar_el_derecho_en_otro_sitio_y_con_otro_boton_pulsado() {
    let mut t = buttons_page();
    let (b, above) = (center(&mut t, "b"), center(&mut t, "t"));
    t.move_to(b.0, b.1);
    log(&mut t);
    press_with(&mut t, b, MouseButton::Right);
    t.move_to(above.0, above.1);
    release_with(&mut t, above, MouseButton::Right);
    assert_eq!(
        log(&mut t),
        "pointerdown@b(2,2,0) mousedown@b(2,2,1) focus@b pointermove@t(2) mousemove@t(2) pointerup@t(2,0,0) mouseup@t(2,0,1) auxclick@w(2,0,1) contextmenu@t(2,0,0)"
    );
    // Derecho con el izquierdo pulsado: no hay otro `pointerdown` ni `pointerup`, y el izquierdo se
    // queda sin clic.
    t.js("document.activeElement.blur(); 0");
    t.move_to(b.0, b.1);
    log(&mut t);
    press_with(&mut t, b, MouseButton::Left);
    press_with(&mut t, b, MouseButton::Right);
    release_with(&mut t, b, MouseButton::Right);
    release_with(&mut t, b, MouseButton::Left);
    let heard = log(&mut t);
    assert_eq!(
        heard,
        "pointerdown@b(0,1,0) mousedown@b(0,1,1) focus@b pointermove@b(3) mousedown@b(2,3,1) pointermove@b(1) mouseup@b(2,1,1) \
         auxclick@b(2,1,1) contextmenu@b(2,1,0) pointerup@b(0,0,0) mouseup@b(0,0,1)"
    );
}

#[test]
fn en_el_texto_hay_selectstart_y_en_un_enlace_no() {
    let mut t = buttons_page();
    for button in [MouseButton::Right, MouseButton::Middle] {
        assert!(aux_click(&mut t, "t", button).contains(" selectstart@"), "{button:?}");
        assert!(!aux_click(&mut t, "a", button).contains("selectstart"), "{button:?}");
    }
}

#[test]
fn el_derecho_pone_el_cursor_salvo_sobre_lo_seleccionado() {
    let mut t = buttons_page();
    t.click_on("i");
    let r = t.rect("i");
    let y = (r[1] + r[3] / 2.0) as i32;
    let at = |t: &mut Test, x: i32, button| {
        t.js("i.setSelectionRange(0, 3); 0");
        t.move_to(x, y);
        press_with(t, (x, y), button);
        release_with(t, (x, y), button);
        t.js("i.selectionStart + '-' + i.selectionEnd")
    };
    for button in [MouseButton::Right, MouseButton::Middle] {
        assert_eq!(at(&mut t, 8, button), "0-3");
        assert_eq!(at(&mut t, 190, button), "11-11");
    }
    // En el texto de la pagina, igual: fuera de lo seleccionado la seleccion se recoge.
    let r = t.rect("t");
    let y = (r[1] + r[3] / 2.0) as i32;
    for (x, left) in [(8, "texto"), (150, "")] {
        t.js("getSelection().setBaseAndExtent(document.getElementById('t').firstChild, 0, document.getElementById('t').firstChild, 5); 0");
        t.move_to(x, y);
        press_with(&mut t, (x, y), MouseButton::Right);
        release_with(&mut t, (x, y), MouseButton::Right);
        assert_eq!(t.js("String(getSelection())"), left);
    }
}

#[test]
fn active_no_depende_de_los_oyentes_ni_de_estar_desactivado() {
    let mut t = buttons_page();
    t.js("var seen = () => L.push(['t', 'b', 'off', 'w'].filter(id => document.getElementById(id).matches(':active')).join());
        for (const k of ['pointerdown', 'mousedown']) document.addEventListener(k, seen, true); 0");
    for (button, id) in [(MouseButton::Left, "b"), (MouseButton::Right, "b"), (MouseButton::Middle, "t"), (MouseButton::Left, "off")] {
        for cancelled in ["", "mousedown", "pointerdown"] {
            t.js(&format!("PD = {{ '{cancelled}': 1 }}; 0"));
            let at = center(&mut t, id);
            t.move_to(at.0, at.1);
            press_with(&mut t, at, button);
            assert_eq!(t.js(&format!("document.getElementById('{id}').matches(':active')")), "true", "{button:?} {id} {cancelled}");
            release_with(&mut t, at, button);
            assert_eq!(t.js(&format!("document.getElementById('{id}').matches(':active')")), "false");
        }
    }
    // Ya lo ven los oyentes de la pulsacion.
    t.js("PD = {}; 0");
    log(&mut t);
    let at = center(&mut t, "off");
    press_with(&mut t, at, MouseButton::Left);
    assert!(log(&mut t).ends_with("off,w"));
}

#[test]
fn solo_moverse_da_mousemove() {
    let mut t = loaded(
        "div{height:40px}#sc{height:80px;overflow:auto}</style><div id=t>quieto</div><div id=sc><div id=s1>uno</div><div id=s2>dos</div><div id=s3>tres</div></div>",
        &format!("{NOTE} for (const k of ['pointerover', 'mouseover']) document.addEventListener(k, note, true);"),
    );
    let at = center(&mut t, "s1");
    t.move_to(at.0, at.1);
    log(&mut t);
    for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
        press_with(&mut t, at, button);
        release_with(&mut t, at, button);
        let heard = log(&mut t);
        assert!(heard.contains("mouseup@s1") && !heard.contains("move"), "{heard}");
    }
    // Al desplazarse lo de debajo del raton quieto cambia: hay `over`, no hay `move`.
    t.input(InputEvent::Wheel { x: at.0, y: at.1, dx: 0.0, dy: -40.0, precise: true, mods: Modifiers::default() });
    for _ in 0..20 {
        t.tick(20);
    }
    assert_eq!(t.js("sc.scrollTop"), "40");
    assert_eq!(log(&mut t), "pointerover@s2(-1,0,0) mouseover@s2(0,0,0)");
    t.move_to(at.0, at.1);
    assert_eq!(log(&mut t), "pointermove@s2(0) mousemove@s2(0)");
}

#[test]
fn el_movimiento_que_empieza_un_arrastre_llega_antes_que_dragstart() {
    let mut t = loaded(
        "</style><a id=a href='#x' style='display:block;width:100px;height:30px'>enlace</a><div id=v style='height:200px'>vacio</div>",
        &format!("{NOTE} for (const k of ['pointerover', 'mouseover']) document.addEventListener(k, note, true); PD.dragstart = 1;"),
    );
    let (a, v) = (center(&mut t, "a"), center(&mut t, "v"));
    down(&mut t, a, 1);
    log(&mut t);
    t.input(InputEvent::MouseMove { x: v.0, y: v.1, left: true, mods: Modifiers::default() });
    assert_eq!(log(&mut t), "pointerover@v(-1,1,0) mouseover@v(0,1,0) pointermove@v(1) mousemove@v(1) dragstart@a(0,1,0)");
}

// ---- Control+Intro ----

#[test]
fn control_intro_solo_se_anuncia() {
    let mut t = loaded(
        "</style><form id=f><input id=i value=uno><textarea id=ta>dos</textarea><button id=b>boton</button><input id=c type=checkbox></form>\
         <div id=ce contenteditable>tres</div><a id=a href='#x'>enlace</a>",
        &format!("{NOTE} document.addEventListener('click', e => L.push(e.ctrlKey ? 'ctrl' : ''), true); f.onsubmit = e => e.preventDefault();"),
    );
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    for id in ["i", "ta", "b", "c", "ce"] {
        t.js(&format!("document.getElementById('{id}').focus(); 0"));
        log(&mut t);
        t.key_with(Key::Enter, ctrl);
        assert_eq!(log(&mut t), format!("keypress@{id}(Enter,10,10)"));
    }
    assert_eq!((t.value("ta"), t.js("ce.textContent")), ("dos".into(), "tres".into()));
    t.js("a.focus(); 0");
    log(&mut t);
    t.key_with(Key::Enter, ctrl);
    assert_eq!(log(&mut t), "click@a(0,0,0) ctrl");
}

// ---- el foco de lo que ya no puede tenerlo ----

const FOCUS: &str = "const nm = n => n ? n.id || n.nodeName.toLowerCase() : '-';
    for (const t of ['blur', 'focusout', 'change', 'focus'])
      document.addEventListener(t, e => L.push(t + '@' + nm(e.target) + (t === 'blur' || t === 'focusout'
        ? '[' + nm(document.activeElement) + ',' + nm(e.relatedTarget) + (e.target.isConnected ? '' : ',suelto') + ']' : '')), true);";

fn focus_page() -> Test {
    loaded(
        "</style><div id=w><input id=i value=abc><div id=p><input id=q></div><button id=b>boton</button><div id=d tabindex=0>caja</div>\
         <div id=ce contenteditable>editable</div><fieldset id=fs><input id=fi></fieldset><a id=l href='#x'>enlace</a>\
         <dialog id=dg open>dialogo</dialog></div>",
        FOCUS,
    )
}

fn focus_on(t: &mut Test, id: &str) {
    t.js(&format!("document.getElementById('{id}').focus(); L.length = 0; 0"));
    assert_eq!(t.js("document.activeElement.id"), id);
}

fn gone(id: &str) -> String {
    format!("blur@{id}[body,-] focusout@{id}[body,-]")
}

/// HTML, «removing steps», paso 2: el foco vuelve al cuerpo sin `blur`, `focusout` ni `change`.
#[test]
fn quitar_lo_enfocado_no_avisa() {
    for (id, how) in [
        ("i", "i.remove()"),
        ("q", "p.remove()"),
        ("i", "w.appendChild(i)"),
        ("q", "p.innerHTML = ''"),
        ("b", "b.replaceWith(document.createElement('span'))"),
        ("d", "w.removeChild(d)"),
    ] {
        let mut t = focus_page();
        focus_on(&mut t, id);
        t.js(&format!("{how}; L.push('hecho'); 0"));
        t.tick(20).tick(20);
        assert_eq!(log(&mut t), "hecho", "{how}");
        assert_eq!(t.js("document.activeElement.tagName + ' ' + w.matches(':focus-within')"), "BODY false", "{how}");
    }
    // Lo escrito se olvida con el foco: ni al quitarlo ni al dejarlo despues sale su `change`.
    let mut t = focus_page();
    focus_on(&mut t, "i");
    t.text("z");
    log(&mut t);
    t.js("const x = i; x.remove(); w.appendChild(x); x.focus(); x.blur(); 0");
    assert_eq!(log(&mut t), "focus@i blur@i[body,-] focusout@i[body,-]");
    // `moveBefore` no lo toca.
    let mut t = focus_page();
    focus_on(&mut t, "i");
    t.js("w.moveBefore(i, null); 0");
    assert_eq!((log(&mut t), t.js("document.activeElement.id")), (String::new(), "i".into()));
}

#[test]
fn lo_que_deja_de_poder_enfocarse_pierde_el_foco_al_pintar() {
    for (id, how) in [
        ("b", "b.disabled = true"),
        ("i", "i.disabled = true"),
        ("fi", "fs.disabled = true"),
        ("b", "b.inert = true"),
        ("q", "p.style.display = 'none'"),
        ("b", "b.style.visibility = 'hidden'"),
        ("d", "d.hidden = true"),
        ("d", "d.removeAttribute('tabindex')"),
        ("i", "i.type = 'hidden'"),
        ("q", "p.hidden = true"),
        ("ce", "ce.removeAttribute('contenteditable')"),
        ("l", "l.removeAttribute('href')"),
    ] {
        let mut t = focus_page();
        focus_on(&mut t, id);
        t.js(&format!("{how}; L.push('hecho'); 0"));
        assert_eq!(log(&mut t), "hecho", "{how}");
        t.tick(20).tick(20);
        assert_eq!(log(&mut t), gone(id), "{how}");
        assert_eq!(t.js("document.activeElement.tagName"), "BODY");
        // Y las teclas ya no le llegan.
        t.text("x");
        assert_eq!(t.value("i"), "abc");
    }
    // Lo que sigue pudiendo tenerlo lo conserva.
    for (id, how) in [("i", "i.readOnly = true"), ("i", "i.style.opacity = 0"), ("dg", "dg.textContent = 'otro'")] {
        let mut t = focus_page();
        focus_on(&mut t, id);
        t.js(&format!("{how}; 0"));
        t.tick(20).tick(20);
        assert_eq!((log(&mut t), t.js("document.activeElement.id")), (String::new(), id.into()), "{how}");
    }
}

// ---- lo que dicen los sucesos de puntero ----

/// Un `pointermove` del navegador trae el propio movimiento; los clics no son de un puntero
/// principal y el del teclado no dice de que aparato viene.
#[test]
fn los_sucesos_de_puntero_dicen_lo_que_en_chrome() {
    let mut t = loaded(
        "</style><button id=b style='width:200px;height:100px'>b</button>",
        "addEventListener('pointermove', e => { const c = e.getCoalescedEvents(), f = c[0];
           window.move = [c.length, f && f.type, f && f.isTrusted, f !== e, f === e.getCoalescedEvents()[0], f && [f.bubbles, f.cancelable, f.composed],
             f && f.target === e.target, f && f.clientX === e.clientX, f && f.screenY === e.screenY, f && f.timeStamp === e.timeStamp,
             f && f.movementX === e.movementX, e.getPredictedEvents().length].join(); });
         for (const k of ['pointerdown', 'pointerup', 'click', 'auxclick', 'contextmenu'])
           addEventListener(k, e => L.push([k, e.isPrimary, e.persistentDeviceId, !!e.sourceCapabilities].join()));",
    );
    let at = center(&mut t, "b");
    t.move_to(at.0, at.1);
    assert_eq!(t.js("window.move"), "1,pointermove,true,true,true,false,false,false,true,true,true,true,true,0");
    assert_eq!(t.js("new PointerEvent('pointermove').getCoalescedEvents().length"), "0");
    down(&mut t, at, 1);
    up(&mut t, at);
    assert_eq!(log(&mut t), "pointerdown,true,1,false pointerup,true,1,false click,false,0,true");
    t.click_with(at.0, at.1, MouseButton::Right, Modifiers::default());
    assert_eq!(log(&mut t), "pointerdown,true,1,false pointerup,true,1,false auxclick,false,0,true contextmenu,false,0,true");
    // El clic del teclado no viene de ningun aparato.
    t.input(InputEvent::KeyDown { key: Key::Enter, vk: 0x0D, mods: Modifiers::default() });
    assert_eq!(log(&mut t), "click,false,0,false");
}

/// `movementX` es lo que se movio en la pantalla, en DIP: el zoom de la pagina no lo cambia.
#[test]
fn movement_x_es_de_la_pantalla_y_no_del_documento() {
    let mut t = loaded("</style>", "addEventListener('mousemove', e => L.push([e.movementX, e.movementY, e.clientX].join()));");
    t.page.set_zoom(&mut t.host, 2.0);
    t.move_to(100, 90);
    log(&mut t);
    t.move_to(111, 95);
    assert_eq!(log(&mut t), "11,5,55");
}

/// Los sucesos de una misma pulsacion comparten la hora, como en Chrome; los de la siguiente, no.
#[test]
fn los_sucesos_de_una_entrada_comparten_la_hora() {
    let mut t = loaded(
        "</style><button id=b style='width:200px;height:100px'>b</button>",
        "for (const k of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click']) addEventListener(k, e => L.push(e.timeStamp));",
    );
    // El reloj avanza en cada lectura: sin compartirla, cada suceso tendria su hora.
    t.page.set_manual_clock_step(std::time::Duration::from_millis(5));
    t.move_to(50, 50);
    down(&mut t, (50, 50), 1);
    assert_eq!(t.js("L.length + ' ' + (L[0] === L[1])"), "2 true");
    up(&mut t, (50, 50));
    assert_eq!(t.js("L.length + ' ' + new Set(L.slice(2)).size + ' ' + (L[2] > L[0])"), "5 1 true");
}

// ---- teclado como en Chrome ----

const KEYS: &str = "const nm = n => n.id || n.nodeName.toLowerCase();
    for (const k of ['keydown', 'keypress', 'keyup', 'click'])
      addEventListener(k, e => { let x = k + '@' + nm(e.target); if (e.repeat) x += '+'; L.push(x); if (PD === k) e.preventDefault(); }, true);
    var PD = '';";

/// El Espacio hace su clic al soltar, si sigue con el foco y no se impidio; Intro, al pulsar.
#[test]
fn el_espacio_pulsa_al_soltar() {
    let mut t =
        loaded("</style><button id=b>b</button><input type=checkbox id=c><details><summary id=s>s</summary>x</details><div id=d tabindex=0>d</div>", KEYS);
    let space = |t: &mut Test, again: bool| {
        t.input(InputEvent::KeyDown { key: Key::Space, vk: 0x20, mods: Modifiers::default() });
        if again {
            t.input(InputEvent::KeyDetail { scancode: 0x39, repeat: true });
            t.input(InputEvent::KeyDown { key: Key::Space, vk: 0x20, mods: Modifiers::default() });
            t.input(InputEvent::KeyDetail { scancode: 0x39, repeat: false });
        }
        t.text(" ");
    };
    let release = |t: &mut Test| t.input(InputEvent::KeyUp { key: Key::Space, vk: 0x20, mods: Modifiers::default() }).host.zooms.len();
    for id in ["b", "c", "s"] {
        t.js(&format!("document.getElementById('{id}').focus()"));
        space(&mut t, false);
        assert_eq!(log(&mut t), format!("keydown@{id} keypress@{id}"), "{id}");
        release(&mut t);
        assert_eq!(log(&mut t), format!("keyup@{id} click@{id}"), "{id}");
    }
    assert_eq!(t.js("[document.getElementById('c').checked, document.querySelector('details').open]"), "true,true");
    t.js("document.getElementById('b').focus()");
    space(&mut t, true);
    release(&mut t);
    assert_eq!(log(&mut t), "keydown@b keydown@b+ keypress@b keyup@b click@b");
    t.js("PD = 'keyup'");
    space(&mut t, false);
    release(&mut t);
    assert_eq!(log(&mut t), "keydown@b keypress@b keyup@b");
    t.js("PD = ''");
    space(&mut t, false);
    t.js("document.getElementById('d').focus()");
    release(&mut t);
    assert_eq!(log(&mut t), "keydown@b keypress@b keyup@d");
}

/// Sin nada enfocado las teclas van a `body`, y lo que se teclea fuera de un campo tambien avisa
/// con `keypress`.
#[test]
fn las_letras_fuera_de_un_campo_dan_keypress() {
    let mut t = loaded(
        "</style><p>x</p>",
        "addEventListener('keydown', e => L.push('down@' + e.target.nodeName));
        addEventListener('keypress', e => L.push([e.target.nodeName, e.key, e.code, e.keyCode, e.charCode].join()));
        addEventListener('keyup', e => L.push('up@' + e.target.nodeName));",
    );
    stroke(&mut t, 0x41, "a");
    assert_eq!(log(&mut t), "down@BODY BODY,a,KeyA,97,97 up@BODY");
}

/// `code` sale de la posicion de la tecla y `location` dice cual de las dos o si es del teclado
/// numerico.
#[test]
fn code_y_location_son_los_de_la_tecla_pulsada() {
    let mut t = loaded("</style>", "addEventListener('keydown', e => L.push([e.key, e.code, e.location, e.repeat].join()));");
    for (scancode, key, vk, seen) in [
        (0, Key::Other, 0x10, "Shift,ShiftLeft,1,false"),
        (0x36, Key::Other, 0x10, "Shift,ShiftRight,2,false"),
        (0x1D, Key::Other, 0x11, "Control,ControlLeft,1,false"),
        (0x11D, Key::Other, 0x11, "Control,ControlRight,2,false"),
        (0x138, Key::Other, 0x12, "Alt,AltRight,2,false"),
        (0x47, Key::Other, 0x67, "7,Numpad7,3,false"),
        (0x47, Key::Home, 0x24, "Home,Numpad7,3,false"),
        (0x147, Key::Home, 0x24, "Home,Home,0,false"),
        (0x11C, Key::Enter, 0x0D, "Enter,NumpadEnter,3,false"),
        (0x2C, Key::Other, 0x5A, "z,KeyZ,0,false"),
    ] {
        t.input(InputEvent::KeyDetail { scancode, repeat: false });
        t.input(InputEvent::KeyDown { key, vk, mods: Modifiers::default() });
        assert_eq!(log(&mut t), seen, "{scancode:#x}");
        t.input(InputEvent::KeyUp { key, vk, mods: Modifiers::default() });
    }
    t.input(InputEvent::KeyDetail { scancode: 0x1E, repeat: true });
    key_down(&mut t, 0x41);
    assert_eq!(log(&mut t), "a,KeyA,0,true");
}

/// Flechas y rueda en un `number`, como Chrome: el paso de `stepUp()`, con `beforeinput`, `input`
/// y, solo con las flechas, `change`. La rueda lo da al salir del campo.
#[test]
fn flechas_y_rueda_dan_pasos_en_un_number() {
    let mut t = loaded(
        "</style><input id=i type=number value=5 step=10 min=0 max=20><input id=j type=number step=any>",
        "for (const x of 'beforeinput input change wheel'.split(' '))
           addEventListener(x, e => L.push(x + (e.inputType ? '/' + e.inputType : '') + '=' + e.target.value), true);",
    );
    t.click_on("i");
    for (key, seen) in [
        (Key::Up, "beforeinput/insertText=5 input=10 change=10"),
        (Key::Up, "beforeinput/insertText=10 input=20 change=20"),
        (Key::Up, ""),
        (Key::Down, "beforeinput/insertText=20 input=10 change=10"),
    ] {
        t.key(key);
        assert_eq!(log(&mut t), seen);
    }
    // En la rueda, `dy` positivo es hacia arriba.
    let (x, y) = center(&mut t, "i");
    t.move_to(x, y);
    t.input(InputEvent::Wheel { x, y, dx: 0.0, dy: 1.0, precise: false, mods: Modifiers::default() });
    t.settle();
    assert_eq!(log(&mut t), "wheel=10 beforeinput/insertText=10 input=20");
    t.js("document.activeElement.blur()");
    assert_eq!(log(&mut t), "change=20");
    // Sin el foco, la rueda es de la pagina.
    t.input(InputEvent::Wheel { x, y, dx: 0.0, dy: 1.0, precise: false, mods: Modifiers::default() });
    t.settle();
    assert_eq!(log(&mut t), "wheel=20");
    t.click_on("j");
    t.key(Key::Down);
    assert_eq!(t.js("j.value"), "-1");
}

/// Lo que se teclea a medias en un `number` no es aun un valor, pero no se pierde.
#[test]
fn en_un_number_se_puede_escribir_un_negativo_y_un_decimal() {
    let mut t = loaded("</style><input id=i type=number step=any><input id=k type=number value=abc>", "");
    assert_eq!(t.js("k.value + '|' + k.validity.badInput"), "|false");
    for (typed, value) in [("-5", "-5"), ("1.5", "1.5"), ("1e5", "1e5"), ("+3", "3"), ("1x2", "12")] {
        t.click_on("i");
        for c in typed.chars() {
            t.text(&c.to_string());
        }
        assert_eq!(t.js("i.value"), value, "{typed}");
        t.js("i.value = ''; i.blur()");
    }
    t.click_on("i");
    t.text("-");
    assert_eq!(t.js("[i.value, i.validity.badInput, i.validity.valid, i.matches(':invalid')].join()"), ",true,false,true");
    assert_eq!(t.value("i"), "-");
    t.text("7");
    assert_eq!(t.js("i.value + '|' + i.validity.badInput"), "-7|false");
}

/// Elegir en la lista de un `<select>` avisa con `input`, `change` y `click`; la misma, solo con
/// `click` (Chrome). Con la lista cerrada no hay `click`.
#[test]
fn elegir_en_la_lista_de_un_select_acaba_en_click() {
    let mut t = loaded(
        "</style><select id=s><option>a</option><option>b</option></select>",
        "for (const x of 'input change click'.split(' ')) s.addEventListener(x, () => L.push(x + '=' + s.value));",
    );
    t.click_on("s");
    assert_eq!(log(&mut t), "click=a");
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(log(&mut t), "input=b change=b click=b");
    t.click_on("s");
    assert_eq!(log(&mut t), "click=b");
    t.key(Key::Enter);
    assert_eq!(log(&mut t), "click=b");
}

/// `:user-valid` y `:user-invalid` cuentan desde que el usuario confirma un cambio o intenta
/// enviar, y lo ven igual el estilo y `matches` (Chrome).
#[test]
fn user_invalid_llega_al_confirmar_o_al_enviar() {
    let mut t = loaded(
        "input:user-invalid,select:user-invalid{position:relative;z-index:1}input:user-valid{position:relative;z-index:2}</style>
         <form onsubmit=return(false)><input id=i required><input id=c type=checkbox required><select id=s required><option value=''>-</option></select>
         <input id=p pattern='[0-9]+' value=a><button id=b>b</button><button id=r type=reset>r</button></form><button id=o>o</button>",
        "i.onchange = () => L.push('change=' + i.matches(':user-valid'));
         var seen = () => [i, c, s, p].map(e => (e.matches(':user-invalid') ? 'I' : e.matches(':user-valid') ? 'V' : '-') + getComputedStyle(e).zIndex).join(' ');",
    );
    let none = "-auto -auto -auto -auto";
    t.click_on("i");
    t.text("a");
    assert_eq!(t.js("seen()"), none);
    t.key(Key::Tab);
    assert_eq!(t.js("seen()"), "V2 -auto -auto -auto");
    assert_eq!(log(&mut t), "change=true");
    t.click_on("i");
    t.key(Key::Backspace);
    assert_eq!(t.js("seen()"), "I1 -auto -auto -auto");
    t.click_on("r");
    assert_eq!(t.js("seen()"), none);
    // Escribir y borrar cuenta aunque no haya `change`.
    t.click_on("i");
    t.text("a");
    t.key(Key::Backspace);
    t.click_on("o");
    assert_eq!(t.js("seen()"), "I1 -auto -auto -auto");
    t.click_on("r");
    // Ni `reportValidity` ni un `click()` de la pagina son el usuario.
    t.js("c.click(); c.click(); document.forms[0].reportValidity()");
    assert_eq!(t.js("seen()"), none);
    t.click_on("c");
    assert_eq!(t.js("seen()"), "-auto V2 -auto -auto");
    t.click_on("b");
    assert_eq!(t.js("seen()"), "I1 V2 I1 I1");
    assert_eq!(
        t.js("[c.matches(':valid'), s.matches(':invalid'), p.matches(':invalid'), document.forms[0].matches(':invalid')].join()"),
        "true,true,true,true"
    );
    t.click_on("r");
    assert_eq!(t.js("seen()"), none);
}

/// `:invalid` en un selector: a un grupo de radios le falta uno a todos, y un `form` o un
/// `fieldset` lo es por cualquiera de sus controles, tambien desde fuera o dentro de una sombra.
#[test]
fn invalid_en_grupos_de_radios_formularios_y_campos() {
    let mut t = loaded(
        "</style><form id=f><fieldset id=o><input type=radio name=r id=a required><input type=radio name=r id=b></fieldset></form>
         <form id=g></form><fieldset id=p><input id=c pattern='[0-9]+' value=x form=g></fieldset><div id=h></div>",
        "var bad = (root = document) => [...root.querySelectorAll(':invalid')].map(e => e.id).join();",
    );
    assert_eq!(t.js("bad()"), "f,o,a,b,g,p,c");
    assert_eq!(t.js("b.checked = true; c.value = '1'; bad()"), "");
    assert_eq!(t.js("[f.matches(':valid'), a.matches(':valid'), o.matches(':invalid')].join()"), "true,true,false");
    assert_eq!(t.js("h.attachShadow({mode: 'open'}).innerHTML = '<form id=i><input id=j required></form>'; bad(h.shadowRoot)"), "i,j");
    // Un elemento personalizado que no se valida conserva sus indicadores, pero no casa ni cuenta.
    t.js("customElements.define('x-a', class extends HTMLElement { static formAssociated = true; constructor() { super(); this.i = this.attachInternals(); this.i.setValidity({customError: true}, 'c'); } }); g.innerHTML = '<fieldset disabled><x-a id=k></x-a></fieldset>'");
    assert_eq!(t.js("[k.matches(':invalid'), g.matches(':valid'), bad(g)].join()"), "false,true,");
    assert_eq!(t.js("g.firstChild.disabled = false; [k.matches(':invalid'), g.matches(':invalid')].join()"), "true,true");
}

// ---- beforeinput e input (Input Events 2) ----

/// Cada `beforeinput` e `input`: su `inputType`, su `data`, si se puede impedir y los rangos.
const EDITS: &str = "for (const k of ['beforeinput', 'input']) addEventListener(k, e =>
    L.push([k[0], e.inputType, JSON.stringify(e.data), +e.cancelable, e.getTargetRanges().length].join('/')), true);";

#[test]
fn borrar_y_deshacer_en_un_campo_se_anuncian() {
    let mut t = loaded("</style><input id=i value='uno dos'>", EDITS);
    let ctrl = Modifiers { ctrl: true, ..Modifiers::default() };
    t.js("i.focus(); i.setSelectionRange(7, 7); 0");
    t.key(Key::Backspace);
    assert_eq!(log(&mut t), "b/deleteContentBackward/null/1/0 i/deleteContentBackward/null/0/0");
    t.key_with(Key::Backspace, ctrl);
    assert_eq!(log(&mut t), "b/deleteWordBackward/null/1/0 i/deleteWordBackward/null/0/0");
    t.js("i.setSelectionRange(0, 0); 0");
    t.key(Key::Delete);
    assert_eq!(log(&mut t), "b/deleteContentForward/null/1/0 i/deleteContentForward/null/0/0");
    t.key_with(Key::Delete, ctrl);
    assert_eq!(log(&mut t), "b/deleteWordForward/null/1/0 i/deleteWordForward/null/0/0");
    // Sin nada que borrar, o impedido, solo el primero.
    t.js("i.value = 'ab'; i.setSelectionRange(0, 0); 0");
    t.key(Key::Backspace);
    assert_eq!(log(&mut t), "b/deleteContentBackward/null/1/0");
    t.js("i.addEventListener('beforeinput', e => e.preventDefault(), { once: true }); i.select(); 0");
    t.key_with(Key::Delete, ctrl);
    assert_eq!((log(&mut t), t.js("i.value")), ("b/deleteContentForward/null/1/0".into(), "ab".into()));
    // Deshacer y rehacer: sin texto, y sin nada que hacer, ningun aviso.
    t.js("i.value = 'ab'; i.setSelectionRange(2, 2); 0");
    t.page.edit(&mut t.host, EditCommand::Undo, 1, None);
    assert_eq!(log(&mut t), "");
    t.text("c");
    log(&mut t);
    t.page.edit(&mut t.host, EditCommand::Undo, 1, None);
    assert_eq!(log(&mut t), "b/historyUndo/null/1/0 i/historyUndo/null/0/0");
    t.page.edit(&mut t.host, EditCommand::Redo, 1, None);
    assert_eq!((log(&mut t), t.js("i.value")), ("b/historyRedo/null/1/0 i/historyRedo/null/0/0".into(), "abc".into()));
}

#[test]
fn pegar_y_cortar_en_un_campo_dan_su_tipo_y_su_texto() {
    let mut t = loaded("</style><input id=i>", EDITS);
    t.js("i.focus(); 0");
    let clip = Clipboard { text: Some("xy".into()), ..Clipboard::default() };
    t.page.edit(&mut t.host, EditCommand::Paste, 1, Some(&clip));
    assert_eq!(log(&mut t), "b/insertFromPaste/\"xy\"/1/0 i/insertFromPaste/\"xy\"/0/0");
    t.js("i.select(); 0");
    t.page.edit(&mut t.host, EditCommand::Cut, 2, None);
    assert_eq!((log(&mut t), t.js("i.value")), ("b/deleteByCut/null/1/0 i/deleteByCut/null/0/0".into(), "".into()));
}

#[test]
fn en_un_editable_se_anuncia_aunque_no_haya_que_borrar() {
    let mut t = loaded("</style><div id=i contenteditable=plaintext-only>ab</div>", EDITS);
    t.js("i.focus(); getSelection().collapse(i.firstChild, 0); 0");
    t.key(Key::Backspace);
    assert_eq!(log(&mut t), "b/deleteContentBackward/null/1/1");
    t.key(Key::Delete);
    assert_eq!(log(&mut t), "b/deleteContentForward/null/1/1 i/deleteContentForward/null/0/0");
    t.page.edit(&mut t.host, EditCommand::Undo, 1, None);
    assert_eq!(log(&mut t), "b/historyUndo/null/1/0 i/historyUndo/null/0/0");
}

// ---- foco y etiquetas como en Chrome ----

/// Cada suceso de foco con su objetivo, quien es el activo mientras se oye y, si no es de
/// confianza, `!`.
const WHO: &str = "const nm = n => n.id || n.nodeName.toLowerCase();
    for (const k of ['focus', 'blur', 'focusin', 'focusout', 'change'])
      document.addEventListener(k, e => L.push(k + (e.isTrusted ? '' : '!') + '@' + nm(e.target) + '=' + nm(document.activeElement)), true);";

#[test]
fn el_foco_que_mueve_un_guion_es_del_navegador_y_al_perderlo_no_lo_tiene_nadie() {
    let mut t = loaded(
        "</style><input id=a><input id=b><input id=c>",
        &format!(
            "{WHO} var mode = ''; a.addEventListener('blur', () => {{ if (mode === 'other') c.focus(); if (mode === 'keep') a.focus(); if (mode === 'off') b.disabled = true; if (mode === 'gone') b.remove(); }});"
        ),
    );
    t.js("a.focus()");
    assert_eq!(log(&mut t), "focus@a=a focusin@a=a");
    t.js("b.focus()");
    assert_eq!(log(&mut t), "blur@a=body focusout@a=body focus@b=b focusin@b=b");
    t.js("b.blur()");
    assert_eq!(log(&mut t), "blur@b=body focusout@b=body");
    // Lo que hace un oyente de `blur` manda: el destino de antes ya no recibe el foco.
    for (mode, heard) in [
        ("other", "blur@a=body focus@c=c focusin@c=c focusout@a=c"),
        ("keep", "blur@a=body focus@a=a focusin@a=a focusout@a=a"),
        ("off", "blur@a=body focusout@a=body"),
        ("gone", "blur@a=body focusout@a=body"),
    ] {
        t.js(&format!("mode = ''; a.focus(); L.length = 0; mode = '{mode}'; b.focus()"));
        assert_eq!(log(&mut t), heard, "{mode}");
        // El ultimo caso quita `b`.
        t.js("mode = ''; if (window.b) b.disabled = false; document.activeElement.blur(); L.length = 0");
    }
}

/// El `change` de lo escrito sale sin foco en nadie, y enfocar desde el no corta lo que sigue.
#[test]
fn el_change_de_un_campo_sale_antes_de_blur_sin_nadie_enfocado() {
    let mut t = loaded("</style><input id=a><input id=b><input id=c>", &format!("{WHO} var to = null; a.addEventListener('change', () => to && to.focus());"));
    for (to, heard) in [
        ("null", "change@a=body blur@a=body focusout@a=body focus@b=b focusin@b=b"),
        ("c", "change@a=body focus@c=c focusin@c=c blur@a=c focusout@a=c"),
        ("a", "change@a=body focus@a=a focusin@a=a blur@a=a focusout@a=a"),
    ] {
        t.click_on("a");
        t.text("x");
        t.js(&format!("to = {to}; L.length = 0; b.focus()"));
        assert_eq!(log(&mut t), heard, "{to}");
        t.js("to = null; document.activeElement.blur(); L.length = 0");
    }
}

#[test]
fn el_clic_de_una_etiqueta_llega_a_su_control_como_en_chrome() {
    let mut t = loaded(
        "label,input{display:block;width:200px;height:30px}</style><input type=checkbox id=c><label id=l for=c>uno</label>",
        "const nm = n => n.id || n.nodeName.toLowerCase();
         for (const k of ['click', 'focus', 'input', 'change'])
           document.addEventListener(k, e => {
             let x = k + (e.isTrusted ? '' : '!') + '@' + nm(e.target);
             if (k === 'click') x += [e.detail, e.pointerType, e.pointerId, e.shiftKey, e.clientX > 0, e.clientY > 0].join();
             if (k === 'input') x += e.composed;
             L.push(x);
           }, true);",
    );
    let at = center(&mut t, "l");
    t.move_to(at.0, at.1);
    let mods = Modifiers { shift: true, ..Modifiers::default() };
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x: at.0, y: at.1, clicks: 1, mods });
    t.input(InputEvent::MouseUp { button: MouseButton::Left, x: at.0, y: at.1, mods });
    // El foco llega antes que el clic que pasa la etiqueta, con los datos del suyo.
    assert_eq!(log(&mut t), "click@l1,mouse,1,true,true,true focus@c click@c1,mouse,1,true,true,true input@ctrue change@c");
    assert_eq!(t.js("c.checked"), "true");
    // El de un guion pasa como de un guion.
    t.js("c.blur(); l.click()");
    assert_eq!(log(&mut t), "click!@l0,,-1,false,false,false focus@c click!@c0,,-1,false,false,false input@ctrue change@c");
}

// ---- popovers y punteros ----

#[test]
fn un_popover_se_cierra_al_soltar_donde_se_pulso() {
    let mut t = loaded(
        "div{width:100px;height:50px}#p{left:300px;top:0;margin:0}</style><div id=o></div><div id=p popover><div id=in></div></div>",
        "for (const k of ['pointerdown', 'mouseup', 'beforetoggle', 'click']) document.addEventListener(k, () => L.push(k), true);
         var open = () => { p.showPopover(); L.length = 0; };",
    );
    let out = center(&mut t, "o");
    t.js("open()");
    t.click_on("o");
    assert_eq!(log(&mut t), "pointerdown mouseup beforetoggle click");
    assert_eq!(t.js("p.matches(':popover-open')"), "false");
    // Pulsar dentro y soltar fuera, o al reves, no lo cierra.
    t.js("open()");
    let inside = center(&mut t, "in");
    drag(&mut t, inside, out);
    assert_eq!(t.js("p.matches(':popover-open')"), "true");
    drag(&mut t, out, inside);
    assert_eq!(t.js("p.matches(':popover-open')"), "true");
}

#[test]
fn pointerrawupdate_va_delante_de_cada_movimiento_en_un_contexto_seguro() {
    let page = "<!DOCTYPE html><style>div{width:100px;height:50px}</style><div id=o></div><script>var L = [], raw;
        o.onpointerrawupdate = e => { raw = e; L.push('raw:' + [e.bubbles, e.cancelable, e.button, e.getCoalescedEvents().length, e.getCoalescedEvents()[0].type]); };
        o.onpointermove = e => L.push('move:' + (!!raw && raw.timeStamp === e.timeStamp));</script>";
    let mut t = Test::scripted();
    t.load(page);
    t.move_to(10, 10);
    assert_eq!(log(&mut t), "raw:true,false,-1,1,pointerrawupdate move:true");
    // Pulsar sin moverse no lo da.
    let (button, mods) = (MouseButton::Left, Modifiers::default());
    t.input(InputEvent::MouseDown { button, x: 10, y: 10, clicks: 1, mods });
    t.input(InputEvent::MouseUp { button, x: 10, y: 10, mods });
    assert_eq!(log(&mut t), "");
    let mut t = Test::scripted();
    t.load_as("http://example.test/", "text/html; charset=utf-8", page.as_bytes());
    t.move_to(10, 10);
    assert_eq!(log(&mut t), "move:false");
}

#[test]
fn un_puntero_de_un_guion_da_los_sucesos_que_le_dieron() {
    let mut t = loaded("</style>", "");
    t.js("var c = [new PointerEvent('pointermove', {clientX: 3})]; var e = new PointerEvent('pointermove', {coalescedEvents: c, predictedEvents: c}); c.length = 0;");
    let seen = t.js("var a = e.getCoalescedEvents(); [a.length, a[0].clientX, e.getCoalescedEvents()[0] === a[0], a === e.getCoalescedEvents(), e.getPredictedEvents().length, new PointerEvent('x').getCoalescedEvents().length].join()");
    assert_eq!(seen, "1,3,true,false,1,0");
    assert_eq!(t.js("try { new PointerEvent('x', {coalescedEvents: [new MouseEvent('x')]}) } catch (x) { x.name }"), "TypeError");
}

#[test]
fn los_sucesos_de_arrastre_dicen_donde_estan_en_la_pantalla() {
    let mut t = loaded(
        "div{width:100px;height:50px}</style><div id=a draggable=true>a</div><div id=b></div>",
        "for (const k of ['dragstart', 'dragenter', 'drop']) document.addEventListener(k, e => L.push(k + ':' + (e.screenX - e.clientX) + ',' + (e.screenY - e.clientY)), true);
         document.addEventListener('dragover', e => e.preventDefault());",
    );
    on_screen(&mut t);
    let (from, to) = (center(&mut t, "a"), center(&mut t, "b"));
    drag(&mut t, from, to);
    assert_eq!(log(&mut t), "dragstart:210,180");
    // Lo que dice el que lleva el arrastre: donde esta el raton en cada paso.
    let offer = sillar_drag::Offer { items: vec![("text/plain".into(), "x".into())], ..Default::default() };
    let (x, y) = to;
    t.page.drag(&mut t.host, sillar_drag::Tell::Step { x, y, mods: Default::default(), source: false, over: true, offer });
    assert_eq!(log(&mut t), "dragenter:210,180");
}
