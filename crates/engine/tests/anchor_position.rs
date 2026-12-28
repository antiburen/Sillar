//! Posicionamiento por ancla (css-anchor-position-1): donde acaban las cajas ancladas.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Un contenedor de 400x300 con un ancla de 100x50 en (120, 80).
const BOX: &str = "<!DOCTYPE html><style>body{margin:0}
#cb{position:relative;width:400px;height:300px}
#a{anchor-name:--a;margin-left:120px;padding-top:80px;width:100px}
#a::after{content:'';display:block;height:50px}
#a{padding-top:0;margin-top:0;position:relative;top:80px}
.t{position:absolute;width:40px;height:20px}</style>";

/// `x,y,ancho,alto` de cada elemento, como los ve un script.
fn rects(t: &mut Test, ids: &str) -> String {
    t.js(&format!(
        "'{ids}'.split(' ').map(i => {{ const e = document.getElementById(i); return [e.offsetLeft, e.offsetTop, e.offsetWidth, e.offsetHeight].join() }}).join(' ')"
    ))
}

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("{BOX}{body}"));
    t
}

#[test]
fn anchor_sides_and_sizes() {
    let mut t = page(
        "<div id=cb><div id=a></div>
         <div class=t id=below style='top:anchor(--a bottom);left:anchor(--a left)'></div>
         <div class=t id=above style='bottom:anchor(--a top);right:anchor(--a right)'></div>
         <div class=t id=mid style='position-anchor:--a;top:anchor(center);left:anchor(50%)'></div>
         <div class=t id=calc style='position-anchor:--a;top:calc(anchor(bottom) + 5px);left:min(anchor(left), 30px)'></div>
         <div class=t id=size style='position-anchor:--a;top:0;left:0;width:anchor-size(width);height:calc(anchor-size(height) / 2);margin-left:anchor-size(--a height)'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "below above mid calc size"), "120,130,40,20 180,60,40,20 170,105,40,20 30,135,40,20 50,0,100,25");
    assert_eq!(t.js("getComputedStyle(below).top + ' ' + getComputedStyle(above).bottom"), "130px 220px");
    assert_eq!(t.js("getComputedStyle(below).anchorName + ' ' + getComputedStyle(a).anchorName + ' ' + getComputedStyle(mid).positionAnchor"), "none --a --a");
}

/// Sin ancla vale la alternativa de la funcion y, sin ella, el valor inicial de la propiedad.
#[test]
fn unresolved_anchor_falls_back() {
    let mut t = page(
        "<div id=cb><div id=a></div>
         <div class=t id=f style='top:anchor(--no bottom, 7px);left:anchor(--a top, 9px)'></div>
         <div class=t id=g style='top:anchor(--no bottom);left:5px;width:anchor-size(--no width)'></div>
         <div id=s style='width:anchor-size(--a width);height:10px'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "f g s"), "9,7,40,20 5,50,0,20 0,50,400,10");
}

/// Un ancla fuera de flujo que va despues en el arbol no vale; antes, si.
#[test]
fn only_anchors_laid_out_before() {
    let mut t = page(
        "<div id=cb>
         <div class=t id=late style='top:anchor(--b bottom, 1px);left:0'></div>
         <div class=t id=b style='anchor-name:--b;top:100px;left:0'></div>
         <div class=t id=ok style='top:anchor(--b bottom, 1px);left:0'></div>
         <div style='position:relative'><div class=t id=n style='anchor-name:--n;top:200px'></div></div>
         <div class=t id=in style='top:anchor(--n bottom, 1px);left:0'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "late ok in"), "0,1,40,20 0,120,40,20 0,220,40,20");
}

/// `anchor-scope` encierra el nombre en su subarbol, por los dos lados.
#[test]
fn anchor_scope_limits_names() {
    let mut t = page(
        "<div id=cb><div style='anchor-scope:--s'><div style='anchor-name:--s;height:30px'></div>
         <div class=t id=in style='top:anchor(--s bottom, 1px)'></div></div>
         <div class=t id=out style='top:anchor(--s bottom, 1px)'></div></div>",
    );
    assert_eq!(rects(&mut t, "in out"), "0,30,40,20 0,1,40,20");
}

/// El popover tiene por ancla implicita a quien lo abrio.
#[test]
fn popover_invoker_is_the_implicit_anchor() {
    let mut t = page(
        "<button id=b style='position:absolute;left:100px;top:100px;width:50px;height:30px;padding:0;border:0' popovertarget=p></button>
         <div id=p popover style='position-anchor:auto;inset:auto;margin:0;padding:0;border:0;width:40px;height:20px;top:anchor(bottom);left:anchor(left)'></div>",
    );
    t.js("b.click()");
    assert_eq!(rects(&mut t, "p"), "100,130,40,20");
}

/// Una cadena larga de anclas se coloca en una pasada y sin desbordar la pila.
#[test]
fn long_chains_are_placed_once() {
    let mut body = String::from("<div id=cb><div id=a0 style='position:absolute;anchor-name:--c0;width:1px;height:1px'></div>");
    for i in 1..3000 {
        body.push_str(&format!(
            "<div id=a{i} style='position:absolute;anchor-name:--c{i};position-anchor:--c{};left:anchor(right);top:0;width:1px;height:1px'></div>",
            i - 1
        ));
    }
    let mut t = page(&body);
    assert_eq!(t.js("a2999.offsetLeft"), "2999");
}

#[test]
fn position_area_picks_a_region() {
    let mut t = page(
        "<style>.t{position-anchor:--a;width:auto;height:auto;align-self:stretch;justify-self:stretch}</style>
         <div id=cb><div id=a></div>
         <div class=t id=tl style='position-area:top left'></div>
         <div class=t id=br style='position-area:bottom right'></div>
         <div class=t id=span style='position-area:center span-all'></div>
         <div class=t id=fit style='position-area:bottom;width:40px;height:20px;align-self:normal;justify-self:normal'></div>
         <div class=t id=side style='position-area:left center;width:40px;height:20px;align-self:normal;justify-self:normal'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "tl br span fit side"), "0,0,120,80 220,130,180,170 0,80,400,50 150,130,40,20 80,95,40,20");
    assert_eq!(
        t.js("fit.style.positionArea = 'inline-start block-start'; getComputedStyle(fit).positionArea + '|' + fit.style.positionArea"),
        "start|block-start inline-start"
    );
}

/// `anchor-center` centra sobre el ancla y mete en el bloque contenedor lo que se saldria.
#[test]
fn anchor_center() {
    let mut t = page(
        "<div id=cb><div id=a></div>
         <div id=e style='anchor-name:--e;position:absolute;left:380px;top:0;width:10px;height:10px'></div>
         <div class=t id=c style='position-anchor:--a;justify-self:anchor-center;top:0'></div>
         <div class=t id=edge style='position-anchor:--e;justify-self:anchor-center;top:30px'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "c edge"), "150,0,40,20 360,30,40,20");
}

/// Los rectangulos de pantalla, `x,y`.
fn on_screen(t: &mut Test, ids: &str) -> String {
    t.js(&format!("'{ids}'.split(' ').map(i => {{ const r = document.getElementById(i).getBoundingClientRect(); return [r.x, r.y].join() }}).join(' ')"))
}

/// La caja anclada sigue al scroll de su ancla sin estar dentro del contenedor, solo en los ejes
/// en que la mira, y las que se anclan a ella la siguen.
#[test]
fn follows_the_scroll_of_the_anchor() {
    let mut t = page(
        "<div id=cb><div id=s style='width:300px;height:200px;overflow:hidden'>
           <div style='height:100px'></div><div id=n style='anchor-name:--n;width:50px;height:20px;margin-left:60px'></div>
           <div style='height:600px;width:900px'></div></div>
         <div class=t id=q style='anchor-name:--q;position-anchor:--n;top:anchor(bottom);left:anchor(left)'></div>
         <div class=t id=q2 style='position-anchor:--q;top:anchor(bottom);left:anchor(right)'></div>
         <div class=t id=half style='position-anchor:--n;top:anchor(bottom);left:5px'></div>
         <div class=t id=other style='top:anchor(--n bottom);left:anchor(--n right)'></div>
         <div class=t id=fixed style='position:fixed;position-anchor:--n;position-area:right bottom'></div>
         </div>",
    );
    assert_eq!(on_screen(&mut t, "q q2 half other fixed"), "60,120 100,140 5,120 110,120 110,120");
    t.js("s.scrollTop = 30; s.scrollLeft = 10");
    assert_eq!(on_screen(&mut t, "n q q2 half other fixed"), "50,70 50,90 90,110 5,90 110,120 100,90");
    assert_eq!(t.js("q.offsetTop + ' ' + q.offsetLeft"), "90 50");
}

/// `position-visibility` quita del pintado y del puntero la caja entera: cuando su ancla se sale
/// de la vista, cuando falta un ancla que pide o cuando no cabe.
#[test]
fn position_visibility_hides_the_whole_box() {
    let mut t = page(
        "<style>.t{width:50px;height:30px}</style>
         <div id=cb><div id=s style='width:200px;height:100px;overflow:hidden'>
           <div id=n style='anchor-name:--n;width:50px;height:40px'></div><div style='height:600px'></div></div>
         <div class=t id=seen style='position-anchor:--n;position-area:bottom right'><div id=kid style='position:relative;z-index:1;visibility:visible;width:10px;height:10px'></div></div>
         <div class=t id=keep style='position-anchor:--n;position-visibility:always;left:anchor(left);top:anchor(bottom)'></div>
         <div class=t id=miss style='position-anchor:--no;position-visibility:anchor-valid;top:anchor(bottom,150px);left:200px'></div>
         <div class=t id=big style='position-visibility:no-overflow;left:390px;top:250px'></div>
         </div>",
    );
    let at = |t: &mut Test, points: &str| {
        t.js(&format!(
            "'{points}'.split(' ').map(p => {{ const [x, y] = p.split(','); const e = document.elementFromPoint(+x, +y); return e ? e.id || e.localName : '-' }}).join(' ')"
        ))
    };
    assert_eq!(at(&mut t, "80,60 55,45 20,60 210,160 395,260"), "seen kid keep cb cb");
    t.js("s.scrollTop = 40");
    assert_eq!(at(&mut t, "80,20 55,5 20,20"), "div div keep");
    t.js("s.scrollTop = 0; seen.style.positionVisibility = 'no-overflow'; big.style.left = '10px'");
    assert_eq!(at(&mut t, "80,60 55,45 15,260"), "seen kid big");
    assert_eq!(
        t.js("getComputedStyle(miss).positionVisibility + ' ' + getComputedStyle(keep).positionVisibility + ' ' + getComputedStyle(cb).positionVisibility"),
        "anchor-valid always anchor-visible"
    );
}

/// La primera alternativa que quepa, y se conserva mientras siga cabiendo aunque las de antes
/// vuelvan a caber; la regla gana al atributo `style` y pierde con `!important`.
#[test]
fn position_try_fallbacks_pick_what_fits() {
    let mut t = page(
        "<style>
         @position-try --no { left: 390px; }
         @position-try --below { top: anchor(bottom); bottom: auto; }
         @position-try --style { left: 7px; top: 9px; width: 50px; }
         #p { position-anchor: --a; bottom: anchor(top); left: anchor(left); position-try-fallbacks: --no, --missing, --below; }
         #w { left: 500px; top: 1px !important; position-try: --style; }
         </style>
         <div id=cb><div id=a></div>
         <div class=t id=p></div>
         <div class=t id=w style='left:600px'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "p w"), "120,60,40,20 7,1,50,20");
    // Arriba ya no cabe: abajo. Al volver a caber arriba, se queda abajo.
    t.js("a.style.top = '0px'");
    assert_eq!(rects(&mut t, "p"), "120,50,40,20");
    t.js("a.style.top = '80px'");
    assert_eq!(rects(&mut t, "p"), "120,130,40,20");
    // Si cambia la lista se olvida la elegida.
    t.js("p.style.positionTryFallbacks = '--below, --no'");
    assert_eq!(rects(&mut t, "p"), "120,60,40,20");
    assert_eq!(t.js("getComputedStyle(p).positionTryFallbacks + '|' + getComputedStyle(w).positionTry"), "--below, --no|--style");
}

/// Las vueltas cambian lados, margenes y lo que se mira del ancla; con `flip-start`, los ejes.
#[test]
fn try_tactics_flip_the_box() {
    let mut t = page(
        "<style>.t{position-anchor:--a;position-try-fallbacks:var(--f)}
         #b{top:anchor(bottom);left:anchor(right);margin:2px 0 0 4px}</style>
         <div id=cb style='width:300px'><div id=a></div><div class=t id=b></div></div>",
    );
    assert_eq!(rects(&mut t, "b"), "224,132,40,20");
    t.js("cb.style.width = '230px'; b.style.setProperty('--f', 'flip-inline')");
    assert_eq!(rects(&mut t, "b"), "76,132,40,20");
    t.js("cb.style.width = '400px'; cb.style.height = '140px'; b.style.setProperty('--f', 'flip-block')");
    assert_eq!(rects(&mut t, "b"), "224,58,40,20");
    t.js("b.style.setProperty('--f', 'flip-start')");
    assert_eq!(rects(&mut t, "b"), "224,132,40,20");
}

/// `position-try-order` mira primero las que dejan mas sitio; `position-area` vale de alternativa.
#[test]
fn position_try_order_and_areas() {
    let mut t = page(
        "<style>.t{position-anchor:--a;left:900px;top:0}
         @position-try --r { left: anchor(right); }
         @position-try --l { left: auto; right: anchor(left); }
         @position-try --b { left: 0; top: anchor(bottom); }
         #w{position-try:most-width --l, --r} #n{position-try:--l, --r} #h{position-try:most-height --r, --b}</style>
         <div id=cb><div id=a></div>
         <div class=t id=w></div><div class=t id=n></div><div class=t id=h></div></div>",
    );
    // A la derecha del ancla quedan 180px y a la izquierda 120; debajo, 170 frente a los 300 de alto.
    assert_eq!(rects(&mut t, "w n h"), "220,0,40,20 80,0,40,20 220,0,40,20");
    let mut t = page(
        "<style>.t{position-anchor:--a;width:150px;height:20px;position-area:left}
         #w{position-try:most-width right, bottom span-all} #n{position-try:right, bottom span-all}</style>
         <div id=cb><div id=a></div><div class=t id=w></div><div class=t id=n></div></div>",
    );
    assert_eq!(rects(&mut t, "n w"), "220,95,150,20 95,130,150,20");
}

/// Al desplazar el ancla se eligen otra vez las que dejan de caber.
#[test]
fn scrolling_picks_another_fallback() {
    let mut t = page(
        "<style>@position-try --below { top: anchor(bottom); bottom: auto; }
         #p{position-anchor:--n;bottom:anchor(top);left:anchor(left);position-try-fallbacks:flip-block}</style>
         <div id=cb><div id=s style='width:300px;height:200px;overflow:hidden'>
           <div style='height:100px'></div><div id=n style='anchor-name:--n;width:50px;height:20px'></div>
           <div style='height:600px'></div></div>
         <div class=t id=p></div></div>",
    );
    assert_eq!(on_screen(&mut t, "p"), "0,80");
    t.js("s.scrollTop = 90");
    assert_eq!(on_screen(&mut t, "n p"), "0,10 0,30");
    t.js("s.scrollTop = 70");
    assert_eq!(on_screen(&mut t, "n p"), "0,30 0,50");
    t.js("s.scrollTop = 0");
    assert_eq!(on_screen(&mut t, "p"), "0,120");
}

/// `CSSPositionTryRule`: solo guarda lo que vale en ella y sus cambios mueven la caja.
#[test]
fn position_try_rule_object() {
    let mut t = page(
        "<style id=st>@position-try --p { left: 30px; color: red; top: 1px !important; inset-block-end: auto }</style>
         <style>#p{left:999px;position-try-fallbacks:--p}</style>
         <div id=cb><div class=t id=p></div></div>",
    );
    assert_eq!(
        t.js("const r = st.sheet.cssRules[0]; [r.constructor.name, r.name, r.style.constructor.name, r.style.length, r.cssText].join('|')"),
        "CSSPositionTryRule|--p|CSSPositionTryDescriptors|2|@position-try --p { left: 30px; inset-block-end: auto; }"
    );
    assert_eq!(rects(&mut t, "p"), "30,0,40,20");
    t.js("r.style.marginLeft = '5px'; r.style.setProperty('position', 'static')");
    assert_eq!(rects(&mut t, "p"), "35,0,40,20");
    assert_eq!(
        t.js("r.style.cssText + ' ' + CSS.supports('position-try', 'most-width --x, flip-block') + CSS.supports('position-try-fallbacks', '--x --y')"),
        "left: 30px; inset-block-end: auto; margin-left: 5px; truefalse"
    );
}

/// El ancla puede ser una caja en linea de las propias lineas del bloque contenedor, tambien
/// cuando este es en linea.
#[test]
fn inline_anchors_in_the_containing_block_lines() {
    let mut t = page(
        "<style>body{font:10px/10px monospace}.t{position-anchor:--i;top:anchor(bottom);left:anchor(left);width:anchor-size(width);height:5px}
         span.a{anchor-name:--i}</style>
         <div style='position:relative'>hola <span class=a id=i>12345</span><div class=t id=t></div></div>
         <div style='position:relative'>uno <span style='position:relative'>dos <span class=a id=j>123</span><div class=t id=u></div></span></div>",
    );
    // Contra la caja del ancla: lo que mide una letra depende de las fuentes del equipo.
    let fits = "((p, a) => { const [r, s] = [p, a].map(e => e.getBoundingClientRect()), near = (x, y) => Math.abs(x - y) < 0.05;
        return [near(r.left, s.left), near(r.top, s.bottom), near(r.width, s.width), r.height, s.left > 15, s.width > 10].join() })";
    assert_eq!(t.js(&format!("{fits}(t, i) + ' ' + {fits}(u, j)")), "true,true,true,5,true,true true,true,true,5,true,true");
}

/// Los computados de margenes y topes son los usados al colocar.
#[test]
fn computed_values_of_placed_boxes() {
    let mut t = page(
        "<style>@position-try --p { left: 7px; min-width: 3px; }</style>
         <div id=cb style='width:200px'><div id=a></div>
         <div class=t id=m style='position-anchor:--a;margin-left:anchor-size(--no width, 6%)'></div>
         <div class=t id=n style='position-anchor:--a;position-area:bottom right;margin:auto;max-width:anchor-size(width)'></div>
         <div class=t id=o style='left:900px;position-try-fallbacks:--p'></div></div>",
    );
    assert_eq!(
        t.js("[getComputedStyle(m).marginLeft, getComputedStyle(n).marginTop, getComputedStyle(n).maxWidth, getComputedStyle(o).minWidth].join()"),
        "12px,0px,100px,3px"
    );
}

/// Nadie se ancla a si mismo y de dos que se nombran solo vale el que ya esta colocado.
#[test]
fn anchors_cannot_form_cycles() {
    let mut t = page(
        "<div id=cb>
         <div class=t id=me style='anchor-name:--me;top:anchor(--me bottom, 3px);left:0'></div>
         <div class=t id=p style='anchor-name:--p;top:anchor(--q bottom, 7px);left:0'></div>
         <div class=t id=q style='anchor-name:--q;top:anchor(--p bottom, 9px);left:0'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "me p q"), "0,3,40,20 0,7,40,20 0,27,40,20");
}

/// Solo se prueban las 32 primeras alternativas, por larga que sea la lista.
#[test]
fn fallback_list_is_capped() {
    let list = |before: usize, last: &str| format!("{}{last}", "--no,".repeat(before));
    let mut t = page(&format!(
        "<style>@position-try --no {{ left: 2000px }} @position-try --ok {{ left: 10px }}
         .t {{ position-anchor: --a; left: 900px; top: 0 }}
         #a {{ top: 250px }} .f {{ left: 0; top: anchor(bottom) }}</style><div id=cb><div id=a></div>
         <div class=t id=rule style='position-try-fallbacks:{}'></div>
         <div class=t id=rule2 style='position-try-fallbacks:{}'></div>
         <div class='t f' id=flip style='position-try-fallbacks:{}'></div>
         <div class='t f' id=flip2 style='position-try-fallbacks:{}'></div>
         </div>",
        list(31, "--ok"),
        list(32, "--ok"),
        list(31, "flip-block"),
        list(32, "flip-block"),
    ));
    assert_eq!(rects(&mut t, "rule rule2 flip flip2"), "10,0,40,20 900,0,40,20 0,230,40,20 0,300,40,20");
}

#[test]
fn logical_and_relative_sides() {
    let mut t = page(
        "<div id=cb><div id=a></div>
         <div class=t id=io style='position-anchor:--a;top:anchor(outside);left:anchor(inside)'></div>
         <div class=t id=oi style='position-anchor:--a;bottom:anchor(inside);right:anchor(outside)'></div>
         <div class=t id=end style='position-anchor:--a;top:anchor(end);left:anchor(self-end)'></div>
         <div class=t id=start style='position-anchor:--a;top:anchor(self-start);left:anchor(start)'></div>
         </div>",
    );
    assert_eq!(rects(&mut t, "io oi end start"), "120,130,40,20 80,110,40,20 220,130,40,20 120,80,40,20");
}

/// Cuando la alternativa recordada deja de caber se vuelve a probar tambien el estilo base.
#[test]
fn goes_back_to_the_base_style() {
    let mut t = page(
        "<div id=cb><div id=a></div>
         <div class=t id=m style='position-anchor:--a;top:anchor(bottom);left:0;position-try-fallbacks:flip-block'></div>
         </div>",
    );
    t.js("a.style.top = '250px'");
    assert_eq!(rects(&mut t, "m"), "0,230,40,20");
    t.js("a.style.top = '0px'");
    assert_eq!(rects(&mut t, "m"), "0,50,40,20");
}
