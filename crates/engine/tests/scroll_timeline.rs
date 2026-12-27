//! Animaciones ligadas a un desplazamiento (`animation-timeline`, `scroll-timeline`,
//! `view-timeline`, `animation-range`): lo que valen (como en Chrome 159, salvo donde se aparta
//! del texto de la norma), quien paga y cuanto.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::{PageBox, PrintSetup};
use sillar_gfx::Color;

const BOXES: &str = "@keyframes f { from { opacity: 0 } to { opacity: 1 } }
    body { margin: 0 } #s { width: 100px; height: 100px; overflow: auto } #c { height: 500px }
    #a { width: 10px; height: 10px; background: rgb(1, 2, 3) }";

/// Una caja que desplaza 400 px con `#a` dentro.
fn page(css: &str, body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>{BOXES} {css}</style>{body}
         <script>var a = document.getElementById('a'), s = document.getElementById('s');
         function op() {{ return a ? getComputedStyle(a).opacity : '' }}
         var seen = []; for (const n of ['animationstart', 'animationiteration', 'animationend', 'animationcancel'])
           document.addEventListener(n, e => seen.push(n.slice(9)));</script>"
    ));
    turn(&mut t);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

const PLAIN: &str = "<div id=s><div id=c><div id=a></div></div></div>";

/// Un par de fotogramas, como los pide el navegador.
fn turn(t: &mut Test) {
    for _ in 0..2 {
        t.tick(17);
        t.paint();
    }
}

fn scroll(t: &mut Test, y: u32) -> String {
    t.js(&format!("s.scrollTop = {y}"));
    turn(t);
    t.js("op()")
}

fn values(style: &str, at: &[u32]) -> Vec<String> {
    let mut t = page(&format!("#a {{ {style} }}"), PLAIN);
    at.iter().map(|&y| scroll(&mut t, y)).collect()
}

#[test]
fn el_desplazamiento_hace_de_reloj() {
    let all = [0, 100, 200, 400];
    let linear = "animation: f linear; animation-timeline: scroll()";
    assert_eq!(values(linear, &all), ["0", "0.25", "0.5", "1"]);
    // Con duracion explicita, retraso y duracion se reparten la linea en proporcion.
    assert_eq!(values("animation: f 1s linear; animation-timeline: scroll()", &all), ["0", "0.25", "0.5", "1"]);
    assert_eq!(values("animation: f 1s 1s linear; animation-timeline: scroll()", &all), ["1", "1", "0", "1"]);
    assert_eq!(values("animation: f 2s -1s linear; animation-timeline: scroll()", &[0, 200]), ["0.5", "0.75"]);
    // Con `auto` las vueltas se reparten la linea y el retraso en segundos no cuenta.
    assert_eq!(values("animation: f linear 2; animation-timeline: scroll()", &all), ["0", "0.5", "0", "1"]);
    assert_eq!(values("animation: f linear reverse; animation-timeline: scroll()", &all), ["1", "0.75", "0.5", "0"]);
    assert_eq!(values(&format!("{linear}; animation-delay: 1s"), &[0, 200]), ["0", "0.5"]);
    // Sin fin no hay como repartirla: sin efecto.
    assert_eq!(values("animation: f linear infinite; animation-timeline: scroll()", &[0, 200]), ["1", "1"]);
    // Sin recorrido (el eje horizontal aqui), sin linea o con un nombre que nadie declara.
    for none in ["scroll(x)", "none", "--nada", "scroll(self)"] {
        assert_eq!(values(&format!("animation: f linear; animation-timeline: {none}"), &[0, 200]), ["1", "1"], "{none}");
    }
}

#[test]
fn los_nombres_se_buscan_en_los_ancestros_y_el_documento_tambien_se_desplaza() {
    let by_name = "#s { scroll-timeline: --t } #a { animation: f linear; animation-timeline: --t }";
    let mut t = page(by_name, PLAIN);
    assert_eq!(scroll(&mut t, 200), "0.5");
    // El mas cercano tapa al de fuera, aunque no se pueda desplazar.
    let shadowed = format!("{by_name} #c {{ scroll-timeline-name: --t }}");
    let mut t = page(&shadowed, PLAIN);
    assert_eq!(scroll(&mut t, 200), "1");
    // `scroll(root)` y `scroll()` fuera de toda caja siguen al documento.
    for timeline in ["scroll(root)", "scroll()"] {
        let css = format!("#a {{ animation: f linear; animation-timeline: {timeline}; position: fixed; top: 0 }} #big {{ height: 3000px }}");
        let mut t = page(&css, "<div id=a></div><div id=big></div>");
        assert_eq!(t.js("op()"), "0", "{timeline}");
        t.js("scrollTo(0, (document.documentElement.scrollHeight - innerHeight) / 2)");
        turn(&mut t);
        assert_eq!(t.js("op()"), "0.5", "{timeline}");
    }
}

#[test]
fn se_mide_una_vez_por_fotograma_y_no_al_preguntar() {
    let mut t = page("#a { animation: f linear; animation-timeline: scroll() }", PLAIN);
    // Como en Chrome, justo despues de desplazar aun vale lo de antes.
    assert_eq!(t.js("s.scrollTop = 200; op()"), "0");
    turn(&mut t);
    assert_eq!(t.js("op()"), "0.5");
    // Ni reloj ni fotogramas de mas: quieta, no se vuelve a medir sola.
    assert_eq!(t.js("String(document.getAnimations()[0].playState)"), "running");
    let passes = t.page.layout_passes();
    t.tick(1000);
    t.tick(1000);
    assert_eq!((t.js("op()").as_str(), t.page.layout_passes()), ("0.5", passes));
}

#[test]
fn sucesos_pausa_y_lo_que_ven_los_scripts() {
    let css = "#a { animation: f 1s 1s linear 2; animation-timeline: scroll() }";
    let mut t = page(css, PLAIN);
    for y in [200, 400, 200, 0, 395, 399, 0] {
        scroll(&mut t, y);
        t.tick(17);
    }
    // Como Chrome: en los dos sentidos, y el extremo final sigue siendo parte de la fase activa.
    assert_eq!(t.js("seen.join()"), "start,iteration,iteration,end,start,end");

    let mut t = page("#a { animation: f linear; animation-timeline: scroll() }", PLAIN);
    scroll(&mut t, 200);
    t.js("a.style.animationPlayState = 'paused'");
    turn(&mut t);
    assert_eq!(scroll(&mut t, 400), "0.5");
    assert_eq!(t.js("document.getAnimations()[0].playState"), "paused");
    t.js("a.style.animationPlayState = 'running'");
    turn(&mut t);
    assert_eq!(t.js("op()"), "1");
    t.js("document.getAnimations()[0].pause()");
    assert_eq!(scroll(&mut t, 0), "1");
    t.js("document.getAnimations()[0].play()");
    turn(&mut t);
    assert_eq!(t.js("op()"), "0");
    // Sus tiempos van en tantos por ciento de su linea.
    assert_eq!(t.js("var x = document.getAnimations()[0]; [x.currentTime, x.startTime, x.timeline].join(';')"), "0%;0%;[object ScrollTimeline]");
    // Cancelada no hace nada ni se lista, y `play()` la devuelve a su linea.
    scroll(&mut t, 200);
    assert_eq!(t.js("x.cancel(); [x.playState, x.timeline, op(), document.getAnimations().length].join(';')"), "idle;[object ScrollTimeline];1;0");
    turn(&mut t);
    assert_eq!(scroll(&mut t, 100), "1");
    t.js("x.play()");
    turn(&mut t);
    assert_eq!(t.js("[op(), x.playState, document.getAnimations()[0] === x].join(';')"), "0.25;running;true");
    // Quitada por el estilo, lo mismo, con su aviso.
    t.js("var cancelled = 0; x.oncancel = () => cancelled++; a.style.animation = 'none'");
    turn(&mut t);
    assert_eq!(t.js("[x.playState, op(), cancelled].join(';')"), "idle;1;1");
}

#[test]
fn con_compositor_la_pagina_sigue_al_desplazamiento_del_documento() {
    let mut t = Test::scripted_composited();
    t.load(
        "<!DOCTYPE html><style>@keyframes g { to { transform: translateX(300px) } } body { margin: 0; height: 3000px }
         #a { position: fixed; width: 10px; height: 10px; background: green; animation: g linear; animation-timeline: scroll() }</style><div id=a></div>",
    );
    for _ in 0..3 {
        t.tick(17);
        t.page.commit(&mut t.host);
    }
    let range: f32 = t.js("document.documentElement.scrollHeight - innerHeight").parse().expect("recorrido");
    // Lo que hace el compositor: desplaza el y avisa; la pagina mide en su siguiente fotograma.
    t.page.scrolled(&mut t.host, (0.0, range / 2.0), 0);
    t.tick(17);
    let commit = t.page.commit(&mut t.host).expect("hay que grabar de nuevo");
    assert!(commit.frame.is_some());
    assert_eq!(t.js("getComputedStyle(document.getElementById('a')).transform"), "matrix(1, 0, 0, 1, 150, 0)");
}

#[test]
fn una_linea_de_vista_tambien_se_mide_una_vez_y_solo_si_algo_cambia() {
    let mut t = page("#a { animation: f linear; animation-timeline: view(); height: 40px } .g { height: 300px }", VIEWED);
    assert_eq!(scroll(&mut t, 270), "0.5");
    let (passes, layouts) = (t.page.timeline_passes(), t.page.layout_passes());
    t.tick(1000);
    t.tick(1000);
    t.js("op(); op()");
    assert_eq!((t.page.timeline_passes(), t.page.layout_passes()), (passes, layouts));
    // Lo que mueve la caja sin desplazar se mide al cambiar el diseno.
    t.js("s.firstElementChild.style.height = '320px'");
    turn(&mut t);
    assert_eq!(t.js("(+op()).toFixed(3)"), "0.357");
}

#[test]
fn una_pagina_sin_lineas_no_paga_nada() {
    let mut t = page("#a { animation: f 100s linear; scroll-timeline: --t; view-timeline: --v; animation-range: entry }", PLAIN);
    for y in [100, 200, 300] {
        scroll(&mut t, y);
    }
    t.js("scrollTo(0, 50)");
    turn(&mut t);
    assert_eq!(t.page.timeline_passes(), 0);
    // Y las medidas solo cuentan mientras las hay.
    t.js("a.style.animationTimeline = 'scroll()'");
    turn(&mut t);
    assert!(t.page.timeline_passes() > 0);
    t.js("a.style.animation = 'none'");
    turn(&mut t);
    let passes = t.page.timeline_passes();
    scroll(&mut t, 100);
    assert_eq!(t.page.timeline_passes(), passes);
}

#[test]
fn un_recorrido_que_depende_de_la_animacion_no_da_vueltas() {
    // El alto animado es el contenido que se desplaza, y cada medida manda el progreso al otro
    // lado del salto: con 600 px va por 0,4 (que pide 1100) y con 1100 por 0,2 (que pide 600).
    let css = "@keyframes g { 0%, 29.9% { height: 600px } 30%, 100% { height: 1100px } }
        #a { height: 600px; animation: g linear both; animation-timeline: scroll() }";
    let mut t = page(css, "<div id=s><div id=a></div></div>");
    let (timelines, layouts) = (t.page.timeline_passes(), t.page.layout_passes());
    t.js("s.scrollTop = 200");
    for _ in 0..10 {
        t.tick(17);
        t.paint();
    }
    // Una medida por el desplazamiento (600 px y 0,4 piden 1100) y una comprobacion mas por lo que
    // ella cambio (1100 px y 0,2 piden 600); despues, quieta: tres pasadas contando la del script.
    let (timelines, layouts) = (t.page.timeline_passes() - timelines, t.page.layout_passes() - layouts);
    assert_eq!(timelines, 2);
    assert!((2..=3).contains(&layouts), "{layouts}");
    assert_eq!(t.js("getComputedStyle(a).height"), "600px");
}

#[test]
fn mil_ligadas_cuestan_en_proporcion_y_solo_se_recalcula_lo_que_cambia() {
    let cost = |n: usize, timeline: &str| {
        let css =
            format!("i {{ display: inline-block; width: 1px; height: 1px; animation: f 1s 1s linear; animation-timeline: {timeline} }} #c {{ height: 500px }}");
        let mut t = page(&css, &format!("<div id=s><div id=c>{}</div></div>", "<i></i>".repeat(n)));
        // Antes de la fase activa (primera mitad) no cambia ningun valor.
        scroll(&mut t, 0);
        let before = t.page.restyled_elements();
        scroll(&mut t, 100);
        scroll(&mut t, 150);
        let idle = t.page.restyled_elements() - before;
        let (before, boxes) = (t.page.restyled_elements(), t.page.boxes_laid_out());
        scroll(&mut t, 300);
        (idle, t.page.restyled_elements() - before, t.page.boxes_laid_out() - boxes)
    };
    let (idle, moved, boxes) = cost(100, "scroll()");
    assert_eq!(idle, 0);
    assert!((100..=110).contains(&moved), "{moved}");
    // `opacity` no coloca nada de nuevo.
    assert!(boxes <= 2, "{boxes}");
    let (idle, moved, boxes) = cost(1000, "scroll()");
    assert_eq!(idle, 0);
    assert!((1000..=1010).contains(&moved), "{moved}");
    assert!(boxes <= 2, "{boxes}");
    // Con una linea de vista por elemento (todos arriba: salen al desplazar).
    let (_, moved, boxes) = cost(1000, "view()");
    assert!(moved <= 1010, "{moved}");
    assert!(boxes <= 2, "{boxes}");
}

#[test]
fn con_movimiento_reducido_manda_la_pagina_y_se_imprime() {
    let css = "#a { animation: f linear; animation-timeline: scroll() } @media (prefers-reduced-motion) { #a { animation: none } }";
    let mut t = page(css, PLAIN);
    assert_eq!(scroll(&mut t, 200), "0.5");
    t.page.set_reduced_motion(&mut t.host, true);
    turn(&mut t);
    let passes = t.page.timeline_passes();
    assert_eq!(scroll(&mut t, 100), "1");
    assert_eq!(t.page.timeline_passes(), passes);
    t.page.set_reduced_motion(&mut t.host, false);
    turn(&mut t);
    let setup = PrintSetup { paper: PageBox { width: 200.0, height: 300.0, margin: [10.0; 4] }, scale: 1.0, backgrounds: true };
    assert!(!t.page.print(&mut t.host, &setup, &mut || false).expect("se pagina").is_empty());
    turn(&mut t);
    assert_eq!(scroll(&mut t, 300), "0.75");
}

#[test]
fn como_se_leen_y_se_escriben() {
    let mut t = page("", PLAIN);
    let mut read = |property: &str, value: &str| {
        t.js(&format!(
            "a.style.cssText = ''; a.style.setProperty('{property}', '{value}');
             [CSS.supports('{property}', '{value}'), a.style.cssText, getComputedStyle(a).getPropertyValue('{property}')].join('|')"
        ))
    };
    for (property, value, text) in [
        ("animation-timeline", "scroll(block nearest)", "scroll()"),
        ("animation-timeline", "scroll(inline root)", "scroll(root inline)"),
        ("animation-timeline", "scroll(self y)", "scroll(self y)"),
        ("animation-timeline", "--a, none, auto", "--a, none, auto"),
        ("scroll-timeline", "--a block, --b inline", "--a, --b inline"),
        ("scroll-timeline-name", "none, --b", "none, --b"),
        ("scroll-timeline-axis", "x, y", "x, y"),
        ("timeline-scope", "none", "none"),
        ("timeline-scope", "all", "all"),
        ("timeline-scope", "--a,--b", "--a, --b"),
        ("animation-timeline", "view(block auto)", "view()"),
        ("animation-timeline", "view(auto auto)", "view()"),
        ("animation-timeline", "view(inline 1px 2px)", "view(inline 1px 2px)"),
        ("animation-timeline", "view(10% x)", "view(x 10%)"),
        ("view-timeline", "--a", "--a"),
        ("view-timeline", "--a 1px 1px inline", "--a inline 1px"),
        ("view-timeline", "--a block auto, --b y", "--a, --b y"),
        ("view-timeline-name", "none, --b", "none, --b"),
        ("view-timeline-inset", "1px 1px, auto 2%", "1px, auto 2%"),
        ("animation-range", "normal normal", "normal"),
        ("animation-range", "entry 0% entry 100%", "entry"),
        ("animation-range", "entry 10% entry 100%", "entry 10%"),
        ("animation-range", "entry 0% exit 100%", "entry exit"),
        // Se escribe de forma que vuelva a dar lo mismo (Chrome escribe `entry 100%` y `0%`).
        ("animation-range", "entry 0% 100%", "entry 0% 100%"),
        ("animation-range", "0% 100%", "0% 100%"),
        ("animation-range", "10% normal, exit-crossing", "10%, exit-crossing"),
        ("animation-range-start", "cover 0%", "cover"),
        ("animation-range-end", "contain 100%", "contain"),
        ("animation-range-end", "20px", "20px"),
    ] {
        assert_eq!(read(property, value), format!("true|{property}: {text};|{text}"));
    }
    // Como en Chrome, `auto` es la duracion inicial y se computa a `0s`.
    assert_eq!(read("animation-duration", "auto"), "true|animation-duration: auto;|0s");
    for (property, value) in [
        ("animation-timeline", "foo"),
        ("animation-timeline", "scroll(root root)"),
        ("animation-timeline", "view(x y)"),
        ("animation-timeline", "view(1px 2px 3px)"),
        ("scroll-timeline-name", "b"),
        ("view-timeline-name", "b"),
        ("view-timeline-inset", "1s"),
        ("animation-range", "entry 1"),
        ("animation-range", "entry exit cover"),
        ("animation-range-start", "entry exit"),
        ("timeline-scope", "a"),
        ("timeline-scope", "all, --a"),
    ] {
        assert!(read(property, value).starts_with("false|"), "{property}: {value}");
    }
}

#[test]
fn la_abreviatura_lleva_la_linea_y_vuelve_a_dar_lo_mismo() {
    // css-animations-2 4.13, escrita como manda CSSOM: lo mas corto que se lee igual.
    let mut t = page("", PLAIN);
    for (value, text) in [
        ("f --x", "f --x"),
        // Un `--x` suelto nombra los fotogramas clave, que van antes en la gramatica.
        ("--x", "--x"),
        ("none none --x", "none none --x"),
        ("both none --x", "both none --x"),
        ("none foo none", "none foo none"),
        ("f scroll()", "f scroll()"),
        ("scroll(root) f 1s linear", "1s linear f scroll(root)"),
        ("0s f scroll()", "0s f scroll()"),
        ("auto 1s f", "auto 1s f"),
        ("f linear", "linear f"),
        ("f scroll(), 2s g --x", "f scroll(), 2s g --x"),
    ] {
        assert_eq!(t.js(&format!("a.style.cssText = ''; a.style.animation = '{value}'; a.style.animation")), text, "{value}");
    }
    assert_eq!(t.js("a.style.cssText = 'animation: f scroll()'; getComputedStyle(a).animation"), "f scroll()");
    assert_eq!(t.js("a.style.cssText = 'animation: f 1s; animation-timeline: --x'; a.style.animation"), "1s f --x");
    assert_eq!(t.js("a.style.cssText = 'animation: f 1s; animation-timeline: auto, auto'; a.style.animation"), "");
    assert_eq!(t.js("a.style.cssText = 'animation: f'; a.style.animationTimeline = 'scroll()'; a.style.animation = 'g'; a.style.animationTimeline"), "auto");
    // Un `auto` solo vale para todas las capas.
    assert_eq!(t.js("a.style.cssText = 'animation: f, g'; a.style.animationTimeline = 'auto'; a.style.animation"), "f, g");
    // Cualquier combinacion de las partes que se confunden se escribe y se lee igual.
    let lost = t.js(
        "const parts = ['animationName', 'animationDuration', 'animationTimingFunction', 'animationDelay', 'animationIterationCount',
             'animationDirection', 'animationFillMode', 'animationPlayState', 'animationTimeline'];
         const read = () => parts.map(p => a.style[p]);
         const lost = [];
         let n = 0;
         for (const name of ['none', 'f', '--x', 'auto', 'ease', 'infinite', 'normal', 'both', 'paused'])
         for (const duration of ['auto', '0s', '1s']) for (const delay of ['0s', '1s']) for (const fill of ['none', 'both'])
         for (const timeline of ['auto', 'none', '--x', '--y', 'scroll()']) {
             a.style.cssText = '';
             a.style.animation = 'x';
             Object.assign(a.style, { animationName: name, animationDuration: duration, animationDelay: delay, animationFillMode: fill, animationTimeline: timeline });
             const one = read(), text = a.style.animation;
             a.style.cssText = '';
             a.style.animation = text;
             const two = read();
             // Con el reloj `0s` y `auto` son lo mismo.
             if (timeline === 'auto' && one[1] === '0s') one[1] = two[1];
             if (one.join() !== two.join()) lost.push(text + ' <- ' + one.join());
             n++;
         }
         n + ' ' + lost.slice(0, 5).join(' ; ')",
    );
    assert_eq!(lost, "540 ");
}

#[test]
fn los_nombres_valen_en_todo_el_documento_salvo_lo_que_se_acota() {
    // scroll-animations-1 4.2 y apendice B.
    let css =
        "#a { animation: f linear; animation-timeline: --t } .t { scroll-timeline: --t; width: 100px; height: 100px; overflow: auto } .in { height: 500px }
        .scope { timeline-scope: --t } .all { timeline-scope: all } .other { timeline-scope: --u }";
    let timeline = |id: &str| format!("<div class=t id={id}><div class=in></div></div>");
    let (s, later, a) = (timeline("s"), timeline("s2"), "<div id=a></div>");
    // Lo que se ve con `#s` desplazado a la mitad y el resto arriba.
    for (body, shown) in [
        // Un hermano, antes o despues.
        (format!("{s}{a}"), "0.5"),
        (format!("{a}{s}"), "0.5"),
        (format!("<div>{a}</div><div><div>{s}</div></div>"), "0.5"),
        // De varios, el ultimo en el orden del arbol.
        (format!("{a}{s}{later}"), "0"),
        (format!("{a}{later}{s}"), "0.5"),
        // `timeline-scope` no deja ver fuera ni desde fuera: sin declarante, la linea esta inactiva.
        (format!("<div class=scope>{a}</div>{s}"), "1"),
        (format!("{a}<div class=scope>{s}</div>"), "1"),
        (format!("{a}<div class=all>{s}</div>"), "1"),
        (format!("<div class=scope>{a}{s}</div>{later}"), "0.5"),
        (format!("{a}{s}<div class=scope>{later}</div>"), "0.5"),
        // Otro nombre no acota este.
        (format!("<div class=other>{a}</div>{s}"), "0.5"),
    ] {
        let mut t = page(css, &body);
        assert_eq!(scroll(&mut t, 200), shown, "{body}");
    }
    // El propio declarante que ademas acota solo lo ven sus descendientes.
    let own = format!("{css} #s {{ timeline-scope: --t }}");
    let mut t = page(&own, &format!("{s}{a}"));
    assert_eq!(scroll(&mut t, 200), "1");
    let mut t = page(&own, "<div class=t id=s><div class=in><div id=a></div></div></div>");
    assert_eq!(scroll(&mut t, 200), "0.5");
    // Lo que cambia despues se vuelve a buscar.
    let mut t = page(css, &format!("<div id=box>{a}</div>{s}"));
    assert_eq!(scroll(&mut t, 200), "0.5");
    for (script, shown) in [
        ("box.className = 'scope'", "1"),
        ("box.className = ''", "0.5"),
        ("box.insertAdjacentHTML('afterend', ''); document.body.appendChild(s.cloneNode(true)).id = 's2'", "0"),
        ("s2.remove()", "0.5"),
        ("s.style.scrollTimelineName = 'none'", "1"),
    ] {
        t.js(script);
        turn(&mut t);
        assert_eq!(t.js("op()"), shown, "{script}");
    }
}

#[test]
fn buscar_nombres_no_recorre_el_arbol_por_cada_animacion() {
    let cost = |named: &str, n: usize| {
        let body = format!("<div id=s><div id=c><div id=a></div>{}</div></div>", "<p><i></i></p>".repeat(n));
        let css = format!("#s {{ scroll-timeline: --t }} i {{ animation: f linear; animation-timeline: {named} }}");
        let mut t = page(&format!("#c {{ overflow: hidden }} {css}"), &body);
        for y in [50, 100, 150, 200, 250] {
            scroll(&mut t, y);
        }
        t.page.timeline_name_visits()
    };
    // Sin nombres no hay indice.
    assert_eq!(cost("scroll()", 200), 0);
    assert_eq!(cost("auto", 200), 0);
    // Con 200 que lo siguen: el arbol una vez y despues lo que se recalcula, no 200 veces.
    let visits = cost("--t", 200);
    assert!((400..3000).contains(&visits), "{visits}");
}

#[test]
fn como_dice_la_norma_en_los_bordes() {
    // Infinitas vueltas: duracion cero (scroll-animations-1 4.1). Se ve el final si el relleno lo
    // dice, y empieza y acaba de una vez, como en Chrome.
    for (style, shown) in [("", "1"), ("animation-fill-mode: both", "1")] {
        let mut t = page(
            &format!(
                "@keyframes h {{ from {{ opacity: 0 }} to {{ opacity: 0.5 }} }} #a {{ animation: h linear infinite; animation-timeline: scroll(); {style} }}"
            ),
            PLAIN,
        );
        let shown = if style.is_empty() { shown } else { "0.5" };
        assert_eq!(scroll(&mut t, 200), shown, "{style}");
        assert_eq!(t.js("seen.join()"), "start,end", "{style}");
    }
    // Vueltas sin fin duran cero: acabada con cualquier tiempo (web-animations-1 4.5.17).
    let mut t = page("#a { animation: f linear infinite; animation-timeline: scroll() }", PLAIN);
    t.js("var done = 0; a.getAnimations()[0].finished.then(() => done++)");
    turn(&mut t);
    assert_eq!(t.js("[a.getAnimations()[0].playState, done].join()"), "finished,1");
    // Sin duracion, acabada esta en cuanto hay recorrido.
    let mut t = page("#a { animation: f 0s linear; animation-timeline: scroll() }", PLAIN);
    scroll(&mut t, 100);
    assert_eq!(t.js("a.getAnimations()[0].playState"), "finished");
    // `animationiteration` hacia atras cuenta el borde que se cruza (css-animations-2 5.1).
    let mut t = page("#a { animation: f 1s linear 4; animation-timeline: scroll() }", PLAIN);
    t.js("var at = []; a.addEventListener('animationiteration', e => at.push(e.elapsedTime))");
    for y in [0, 150, 350, 150, 0] {
        scroll(&mut t, y);
    }
    assert_eq!(t.js("at.join()"), "1,3,2,1");
    // La duracion `auto` solo se lee como `0s` con el reloj (css-animations-2 4.1).
    let duration = "getComputedStyle(a).animationDuration";
    assert_eq!(t.js(&format!("a.style.cssText = 'animation: f'; {duration}")), "0s");
    assert_eq!(t.js(&format!("a.style.cssText = 'animation: f; animation-timeline: scroll()'; {duration}")), "auto");
    assert_eq!(t.js(&format!("a.style.cssText = 'animation: f, f; animation-timeline: scroll(), auto'; {duration}")), "auto, auto");
}

#[test]
fn cancelar_tras_haber_acabado_no_deja_un_rechazo_suelto() {
    let mut t = page("#a { animation: f linear; animation-timeline: scroll() }", PLAIN);
    t.js("var x = document.getAnimations()[0], done = 0; x.finished.then(() => done++)");
    scroll(&mut t, 400);
    scroll(&mut t, 100);
    // La promesa nueva de `finished` nadie la ha pedido: al cancelar se rechaza ya atendida.
    t.js("x.cancel()");
    turn(&mut t);
    assert_eq!(t.js("done"), "1");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn lo_que_desplaza_un_fotograma_lo_recoge_el_siguiente() {
    // scroll-animations-1 5.1: las lineas se miden una vez, antes de los callbacks.
    let mut t = page("#a { animation: f linear; animation-timeline: scroll() }", PLAIN);
    t.js("requestAnimationFrame(() => s.scrollTop = 200)");
    t.tick(17);
    t.paint();
    assert_eq!(t.js("[s.scrollTop, op()].join()"), "200,0");
    turn(&mut t);
    assert_eq!(t.js("op()"), "0.5");
}

#[test]
fn al_imprimir_la_linea_del_documento_no_esta_activa() {
    // scroll-animations-1 2.1: en papel no hay desplazamiento del documento.
    let css = "@keyframes c { from { background-color: rgb(10, 20, 30) } to { background-color: rgb(40, 50, 60) } }
        #a { width: 100px; height: 100px; background-color: rgb(1, 2, 3); animation: c linear both; animation-timeline: scroll(root) } #big { height: 3000px }";
    let mut t = page(css, "<div id=a></div><div id=big></div>");
    t.js("scrollTo(0, (document.documentElement.scrollHeight - innerHeight) / 2)");
    turn(&mut t);
    let seen = "getComputedStyle(a).backgroundColor";
    assert_eq!(t.js(seen), "rgb(25, 35, 45)");
    let setup = PrintSetup { paper: PageBox { width: 200.0, height: 300.0, margin: [10.0; 4] }, scale: 1.0, backgrounds: true };
    let pages = t.page.print(&mut t.host, &setup, &mut || false).expect("se pagina");
    assert_eq!(fills(&pages[0].list, Color::rgb(1, 2, 3)).len(), 1);
    turn(&mut t);
    assert_eq!(t.js(seen), "rgb(25, 35, 45)");
}

/// Una caja de 40 px a 300 del principio de `#s`, que ensena 100 y desplaza 540.
const VIEWED: &str = "<div id=s><div class=g></div><div id=a></div><div class=g></div></div>";

/// La opacidad de `#a` en cada desplazamiento, como `posicion:valor`.
fn seen(css: &str, body: &str, at: &[i32]) -> String {
    let mut t = page(&format!("#s {{ position: relative }} .g {{ height: 300px }} #a {{ height: 40px; opacity: 0.99 }} {css}"), body);
    at.iter()
        .map(|y| {
            t.js(&format!("s.scrollTop = {y}"));
            turn(&mut t);
            format!("{y}:{}", t.js("+(+op()).toFixed(3)"))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const AT: [i32; 10] = [0, 190, 200, 220, 240, 270, 300, 320, 340, 400];
const VIEW: &str = "animation: f linear both; animation-timeline: view()";

fn viewed(extra: &str) -> String {
    seen(&format!("#a {{ {VIEW}; {extra} }}"), VIEWED, &AT)
}

#[test]
fn la_linea_de_vista_sigue_como_se_ve_la_caja() {
    let cover = "0:0 190:0 200:0 220:0.143 240:0.286 270:0.5 300:0.714 320:0.857 340:1 400:1";
    assert_eq!(viewed(""), cover);
    let entry = "0:0 190:0 200:0 220:0.5 240:1 270:1 300:1 320:1 340:1 400:1";
    let exit = "0:0 190:0 200:0 220:0 240:0 270:0 300:0 320:0.5 340:1 400:1";
    for (range, expected) in [
        ("cover", cover),
        ("contain", "0:0 190:0 200:0 220:0 240:0 270:0.5 300:1 320:1 340:1 400:1"),
        ("entry", entry),
        ("exit", exit),
        ("entry-crossing", entry),
        ("exit-crossing", exit),
        ("scroll", "0:0 190:0.352 200:0.37 220:0.407 240:0.444 270:0.5 300:0.556 320:0.593 340:0.63 400:0.741"),
        ("25% 75%", "0:0 190:0 200:0 220:0 240:0.071 270:0.5 300:0.929 320:1 340:1 400:1"),
        ("20px 60px", "0:0 190:0 200:0 220:0 240:0.5 270:1 300:1 320:1 340:1 400:1"),
        ("entry 50% exit 50%", "0:0 190:0 200:0 220:0 240:0.2 270:0.5 300:0.8 320:1 340:1 400:1"),
        ("contain calc(10px + 10%) exit 50%", "0:0 190:0 200:0 220:0 240:0 270:0.219 300:0.688 320:1 340:1 400:1"),
        // Vacio y del reves: antes de su principio sin empezar, despues acabada.
        ("50% 50%", "0:0 190:0 200:0 220:0 240:0 270:1 300:1 320:1 340:1 400:1"),
        ("75% 25%", "0:0 190:0 200:0 220:0 240:0 270:0 300:0 320:1 340:1 400:1"),
    ] {
        assert_eq!(viewed(&format!("animation-range: {range}")), expected, "{range}");
    }
    assert_eq!(viewed("animation-range: entry 1em; font-size: 10px"), "0:0 190:0 200:0 220:0.333 240:1 270:1 300:1 320:1 340:1 400:1");
    // Sin relleno, fuera del tramo no hay efecto; su final solo cuenta en un tope del recorrido.
    let none = "#a { animation: f linear; animation-timeline: view() }";
    assert_eq!(seen(none, VIEWED, &AT), "0:0.99 190:0.99 200:0 220:0.143 240:0.286 270:0.5 300:0.714 320:0.857 340:0.99 400:0.99");
    // Retraso y duracion se reparten el tramo.
    let timed = "#a { animation: f 3s 1s linear; animation-timeline: view() }";
    assert_eq!(seen(timed, VIEWED, &AT), "0:0.99 190:0.99 200:0.99 220:0.99 240:0.048 270:0.333 300:0.619 320:0.81 340:0.99 400:0.99");
    // Dos vueltas alternas, y sin duracion.
    assert_eq!(
        viewed("animation: f linear 2 alternate both; animation-timeline: view()"),
        "0:0 190:0 200:0 220:0.286 240:0.571 270:1 300:0.571 320:0.286 340:0 400:0"
    );
    assert_eq!(viewed("animation: f 0s both; animation-timeline: view()"), "0:0 190:0 200:1 220:1 240:1 270:1 300:1 320:1 340:1 400:1");
}

/// Los de porcentaje van delante, en orden, y los de tramos detras como se declararon
/// (css-animations-2 3.2); y se miden al pedirlos aunque no haya pasado un fotograma.
#[test]
fn los_scripts_ven_los_fotogramas_en_su_orden() {
    let css = "@keyframes k { cover 100% { opacity: 1 } cover 0% { opacity: 0 } 50% { opacity: 0.5 } }
               .g { height: 300px } #a { height: 40px }";
    let mut t = page(css, VIEWED);
    let got = t.js("a.style.cssText = 'animation: k linear both; animation-timeline: view(); animation-range: contain';
         a.getAnimations()[0].effect.getKeyframes()
          .map(f => `${f.offset.rangeName || f.offset}:${f.computedOffset === null ? null : +f.computedOffset.toFixed(3)}`).join()");
    // Con fotogramas antes de 0 % y despues de 100 % no se genera `from` ni `to`.
    assert_eq!(got, "0.5:0.5,cover:1.667,cover:-0.667");
}

/// `animation` devuelve el tramo a su valor inicial y no sabe escribir otro.
#[test]
fn la_abreviatura_solo_reinicia_el_tramo() {
    let mut t = page("", PLAIN);
    let got = t.js("a.style.animationRange = 'entry'; a.style.animation = 'f 1s'; var r = [a.style.animationRange];
         for (const v of ['entry', 'normal, normal']) { a.style.animationRangeStart = v; r.push(a.style.animation, getComputedStyle(a).animation) }
         r.join('|')");
    assert_eq!(got, "normal||||");
}

/// Lo de las transiciones y animaciones no se anima: en un fotograma no cuenta.
#[test]
fn un_fotograma_no_cambia_ni_la_linea_ni_el_tramo() {
    let k = "@keyframes k { from, to { opacity: 0.5; animation-timeline: --otra; animation-range: entry; view-timeline-name: --v } }";
    let got = seen(&format!("{k} #a {{ animation: k linear; animation-timeline: view() }}"), VIEWED, &[270]);
    assert_eq!(got, "270:0.5");
    let mut t = page(&format!("{k} .g {{ height: 300px }} #a {{ height: 40px; animation: k linear; animation-timeline: view() }}"), VIEWED);
    scroll(&mut t, 270);
    assert_eq!(
        t.js("[getComputedStyle(a).animationTimeline, getComputedStyle(a).animationRange, getComputedStyle(a).viewTimelineName].join()"),
        "view(),normal,none"
    );
}

/// Con una caja mayor que la zona visible, `contain` es mientras la cubre y `entry` y `exit` lo
/// que entra y sale antes y despues (scroll-animations-1 3.1).
#[test]
fn una_caja_mayor_que_la_zona_visible() {
    let at = [0, 200, 250, 300, 350, 400, 450, 500, 540];
    let tall = |range: &str| seen(&format!("#a {{ {VIEW}; animation-range: {range}; height: 200px }}"), VIEWED, &at);
    assert_eq!(tall("cover"), "0:0 200:0 250:0.167 300:0.333 350:0.5 400:0.667 450:0.833 500:1 540:1");
    assert_eq!(tall("contain"), "0:0 200:0 250:0 300:0 350:0.5 400:1 450:1 500:1 540:1");
    assert_eq!(tall("entry"), "0:0 200:0 250:0.5 300:1 350:1 400:1 450:1 500:1 540:1");
    assert_eq!(tall("exit"), "0:0 200:0 250:0 300:0 350:0 400:0 450:0.5 500:1 540:1");
    assert_eq!(tall("entry-crossing"), "0:0 200:0 250:0.25 300:0.5 350:0.75 400:1 450:1 500:1 540:1");
    assert_eq!(tall("exit-crossing"), "0:0 200:0 250:0 300:0 350:0.25 400:0.5 450:0.75 500:1 540:1");
}

/// `position: sticky` junta varias posiciones en una condicion: cada tramo toma la primera o la
/// ultima que dice la norma.
#[test]
fn una_caja_pegada_alarga_los_tramos() {
    let at = [0, 200, 240, 280, 300, 340, 400, 440, 480, 500, 540];
    let body = "<div id=s><div class=g></div><div id=w style='height: 200px'><div id=a></div></div><div class=g></div></div>";
    let top = |range: &str| seen(&format!("#a {{ {VIEW}; animation-range: {range}; position: sticky; top: 0 }}"), body, &at);
    assert_eq!(top("cover"), "0:0 200:0 240:0.133 280:0.267 300:0.333 340:0.467 400:0.667 440:0.8 480:0.933 500:1 540:1");
    assert_eq!(top("contain"), "0:0 200:0 240:0 280:0.182 300:0.273 340:0.455 400:0.727 440:0.909 480:1 500:1 540:1");
    let entry = "0:0 200:0 240:1 280:1 300:1 340:1 400:1 440:1 480:1 500:1 540:1";
    let exit = "0:0 200:0 240:0 280:0 300:0 340:0 400:0 440:0 480:0.5 500:1 540:1";
    assert_eq!([top("entry"), top("entry-crossing")], [entry, entry]);
    assert_eq!([top("exit"), top("exit-crossing")], [exit, exit]);
    // Pegada abajo, con un margen, y pegada por un ancestro.
    let low = "<div id=s><div class=g></div><div style='height: 200px; display: flex; flex-direction: column; justify-content: flex-end'>\
               <div id=a></div></div><div class=g></div></div>";
    let at_low = [0, 100, 140, 200, 240, 300, 340, 400, 480, 540];
    let bottom = seen(&format!("#a {{ {VIEW}; position: sticky; bottom: 0 }}"), low, &at_low);
    assert_eq!(bottom, "0:0 100:0 140:0 200:0 240:0.133 300:0.333 340:0.467 400:0.667 480:0.933 540:1");
    let spaced = seen(&format!("#a {{ {VIEW}; animation-range: contain; position: sticky; top: 20px }}"), body, &AT);
    assert_eq!(spaced, "0:0 190:0 200:0 220:0 240:0 270:0.136 300:0.273 320:0.364 340:0.455 400:0.727");
    let nested = "<div id=s><div class=g></div><div style='height: 200px'><div style='position: sticky; top: 0; height: 60px'>\
                  <div id=a></div></div></div><div class=g></div></div>";
    assert_eq!(seen(&format!("#a {{ {VIEW} }}"), nested, &AT), "0:0 190:0 200:0 220:0.071 240:0.143 270:0.25 300:0.357 320:0.429 340:0.5 400:0.714");
    // Mayor que la zona y pegada de 300 a 500: la cubre entera de 300 a 600. Chrome empieza
    // `contain` en 500; la norma pide la primera posicion que cumpla cualquiera de las dos.
    let large = "<div id=s><div class=g></div><div style='height: 400px'><div id=a></div></div><div class=g></div></div>";
    let big = format!("#a {{ {VIEW}; animation-range: contain; position: sticky; top: 0; height: 200px }}");
    assert_eq!(seen(&big, large, &[200, 300, 400, 450, 600, 700]), "200:0 300:0 400:0.333 450:0.5 600:1 700:1");
}

#[test]
fn los_margenes_y_lo_que_mueve_o_no_la_caja() {
    let inset = |v: &str| seen(&format!("#a {{ animation: f linear both; animation-timeline: view({v}) }}"), VIEWED, &AT);
    assert_eq!(inset("block 10px 20px"), "0:0 190:0 200:0 220:0 240:0.182 270:0.455 300:0.727 320:0.909 340:1 400:1");
    assert_eq!(inset("10%"), "0:0 190:0 200:0 220:0.083 240:0.25 270:0.5 300:0.75 320:0.917 340:1 400:1");
    assert_eq!(inset("-20px"), "0:0 190:0.056 200:0.111 220:0.222 240:0.333 270:0.5 300:0.667 320:0.778 340:0.889 400:1");
    assert_eq!(inset("40px"), "0:0 190:0 200:0 220:0 240:0 270:0.5 300:1 320:1 340:1 400:1");
    let none = "0:0.99 190:0.99 200:0.99 220:0.99 240:0.99 270:0.99 300:0.99 320:0.99 340:0.99 400:0.99";
    // Margenes que se cruzan, y numeros fuera de toda escala: sin recorrido.
    for v in ["80px", "200px", "1e38px", "1e39px"] {
        assert_eq!(inset(v), none, "{v}");
    }
    // `auto` es lo que diga `scroll-padding`.
    let padded = seen(&format!("#s {{ scroll-padding: 10px 0 20px 0 }} #a {{ {VIEW} }}"), VIEWED, &AT);
    assert_eq!(padded, inset("10px 20px"));
    // Las transformaciones no cuentan; `relative` y la posicion absoluta si.
    assert_eq!(viewed("transform: translateY(100px)"), viewed(""));
    assert_eq!(viewed("position: relative; top: 50px"), "0:0 190:0 200:0 220:0 240:0 270:0.143 300:0.357 320:0.5 340:0.643 400:1");
    assert_eq!(viewed("position: absolute; top: 320px"), "0:0 190:0 200:0 220:0 240:0.143 270:0.357 300:0.571 320:0.714 340:0.857 400:1");
    // Sin caja, fija (no la mueve nadie) o la de un pseudoelemento: inactiva.
    assert_eq!(viewed("display: none"), none);
    assert_eq!(viewed("position: fixed; top: 10px"), none);
    // Sin nada que desplazar, tambien.
    assert_eq!(seen(&format!("#a {{ {VIEW} }}"), "<div id=s><div id=a></div></div>", &[0]), "0:0.99");
}

/// En un eje horizontal, y de derecha a izquierda, donde se desplaza hacia los negativos y el
/// principio de la caja es el derecho.
#[test]
fn en_horizontal_y_de_derecha_a_izquierda() {
    let row = |direction: &str, timeline: &str, sign: i32| {
        let css = format!(
            "#s {{ display: flex; direction: {direction} }} #s > * {{ flex: none }} .g {{ width: 300px; height: 10px }}
             #a {{ animation: f linear both; animation-timeline: {timeline} }}"
        );
        let mut t = page(&css, VIEWED);
        [200, 220, 270, 300]
            .map(|x| {
                t.js(&format!("s.scrollLeft = {}", x * sign));
                turn(&mut t);
                t.js("+(+op()).toFixed(3)")
            })
            .join(" ")
    };
    for (direction, sign) in [("ltr", 1), ("rtl", -1)] {
        assert_eq!(row(direction, "view(inline)", sign), "0 0.182 0.636 0.909", "{direction}");
        // El primer margen es el del principio.
        assert_eq!(row(direction, "view(inline 10px 0px)", sign), "0 0.2 0.7 1", "{direction}");
    }
}

#[test]
fn las_lineas_de_vista_con_nombre() {
    let named = |decl: &str, body: &str| seen(&format!("#a {{ animation: f linear both; animation-timeline: --v }} {decl}"), body, &AT);
    assert_eq!(named("#a { view-timeline: --v }", VIEWED), viewed(""));
    assert_eq!(named("#a { view-timeline: --v block 10px 20px }", VIEWED), "0:0 190:0 200:0 220:0 240:0.182 270:0.455 300:0.727 320:0.909 340:1 400:1");
    // La de un hermano, por `timeline-scope`.
    let sibling = "<div id=w><div id=a></div><div id=s><div class=g></div><div id=b></div><div class=g></div></div></div>";
    assert_eq!(named("#w { timeline-scope: --v } #b { view-timeline: --v; height: 40px }", sibling), viewed(""));
    // En el mismo elemento la de un desplazamiento gana: aqui el de `#a`, que no tiene recorrido.
    let both = named("#a { view-timeline: --v; scroll-timeline: --v; overflow: auto }", VIEWED);
    assert!(both.starts_with("0:0.99 190:0.99 200:0.99"), "{both}");
    // Un nombre puesto despues se encuentra. La primera `.g` mide 300 y esta al principio.
    let css = "#a { animation: f linear; animation-timeline: --v; height: 40px } .g { height: 300px }";
    let mut t = page(css, VIEWED);
    assert_eq!(scroll(&mut t, 270), "1", "nadie declara --v");
    t.js("s.firstElementChild.style.viewTimelineName = '--v'");
    turn(&mut t);
    assert_eq!(t.js("op()"), "0.925");
}

#[test]
fn los_fotogramas_en_tramos_con_nombre() {
    let k = "@keyframes k { entry 0% { opacity: 0.1 } entry 100% { opacity: 0.5 } exit 0% { opacity: 0.6 } exit 100% { opacity: 0.9 } }
             @keyframes m { entry 50% { opacity: 0.25 } }";
    let run = |style: &str| seen(&format!("{k} #a {{ {style} }}"), VIEWED, &AT);
    assert_eq!(run("animation: k linear both; animation-timeline: view()"), "0:0.1 190:0.1 200:0.1 220:0.3 240:0.5 270:0.55 300:0.6 320:0.75 340:0.9 400:0.9");
    // Las posiciones son del tramo que ocupa la animacion: fuera de el se salen de [0, 1].
    assert_eq!(
        run("animation: k linear both; animation-timeline: view(); animation-range: entry"),
        "0:0.1 190:0.1 200:0.1 220:0.3 240:0.5 270:0.5 300:0.5 320:0.5 340:0.5 400:0.5"
    );
    // Solo falta `from` y `to` donde no hay nada en el extremo ni mas alla.
    assert_eq!(
        run("animation: m linear; animation-timeline: view()"),
        "0:0.99 190:0.99 200:0.99 220:0.25 240:0.373 270:0.558 300:0.743 320:0.867 340:0.99 400:0.99"
    );
    // Sin tramos con nombre (el reloj, un desplazamiento) no cuentan (scroll-animations-1 4.1).
    // Chrome, en un desplazamiento, toma el porcentaje como de la linea entera.
    let none = "0:0.99 190:0.99 200:0.99 220:0.99 240:0.99 270:0.99 300:0.99 320:0.99 340:0.99 400:0.99";
    assert_eq!(run("animation: k 1000s linear both"), none);
    assert_eq!(run("animation: k linear both; animation-timeline: scroll()"), none);
    // Lo que ven los scripts.
    let mut t = page(&format!("{k} .g {{ height: 300px }} #a {{ height: 40px; animation: k linear both; animation-timeline: view() }}"), VIEWED);
    assert_eq!(
        t.js("a.getAnimations()[0].effect.getKeyframes().map(f => `${f.offset.rangeName} ${f.offset.offset} ${+f.computedOffset.toFixed(3)} ${f.opacity}`).join(';')"),
        "entry 0% 0 0.1;entry 100% 0.286 0.5;exit 0% 0.714 0.6;exit 100% 1 0.9"
    );
    assert_eq!(
        t.js("var k = [...document.styleSheets[0].cssRules].find(r => r.name === 'k');
              [k.cssRules[0].keyText, k.findRule('entry 0%') === k.cssRules[0], k.findRule('0%')].join()"),
        "entry 0%,true,"
    );
    // Sin linea activa se listan igual, sin posicion calculada.
    t.js("a.style.position = 'fixed'");
    assert_eq!(
        t.js("a.getAnimations()[0].effect.getKeyframes().map(f => `${f.offset.rangeName} ${f.computedOffset}`).join()"),
        "entry null,entry null,exit null,exit null"
    );
    t.js("a.style.position = ''; k.cssRules[0].keyText = 'cover 0%'; k.appendRule('contain -50% { opacity: 0 }'); k.deleteRule('exit 100%')");
    turn(&mut t);
    assert_eq!(t.js("[...k.cssRules].map(r => r.keyText).join()"), "cover 0%,entry 100%,exit 0%,contain -50%");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn rangos_y_posiciones_fuera_de_escala() {
    for range in [
        "cover 1e38% cover 2e38%",
        "cover 0% cover 1e39px",
        "calc(0px / 0) calc(1px * infinity)",
        "calc(-1px * infinity) calc(0% / 0)",
        "exit 1e38px entry -1e38px",
        "-1e38% 1e38%",
    ] {
        let values = viewed(&format!("animation-range: {range}"));
        assert!(!values.contains("NaN") && !values.contains("inf"), "{range}: {values}");
    }
    assert_eq!(viewed("animation-range: cover 1e38% cover 2e38%").matches(":0 ").count(), 9);
    let k = "@keyframes k { entry 1e40% { opacity: 0.1 } cover -1e38% { opacity: 0.2 } exit 50% { opacity: 0.5 } }";
    for range in ["normal", "50% 50%", "entry 0px entry 0.0000001px", "cover 1e38% cover 2e38%"] {
        let values = seen(&format!("{k} #a {{ animation: k linear both; animation-timeline: view(); animation-range: {range} }}"), VIEWED, &AT);
        assert!(!values.contains("NaN") && !values.contains("inf"), "{range}: {values}");
    }
}
