//! Animaciones ligadas a un desplazamiento (`animation-timeline`, `scroll-timeline`): lo que
//! valen (como en Chrome 159), quien paga y cuanto.
#![forbid(unsafe_code)]

mod common;
use common::*;
use rsm_engine::{PageBox, PrintSetup};
use rsm_gfx::Color;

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
    // Sus tiempos en tanto por ciento y su linea aun no se dan: nada de numeros de un reloj.
    assert_eq!(t.js("var x = document.getAnimations()[0]; [x.currentTime, x.startTime, x.timeline].join(';')"), ";;");
    // Cancelada no hace nada ni se lista, y `play()` la devuelve a su linea.
    scroll(&mut t, 200);
    assert_eq!(t.js("x.cancel(); [x.playState, x.timeline, op(), document.getAnimations().length].join(';')"), "idle;;1;0");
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
fn una_pagina_sin_lineas_no_paga_nada() {
    let mut t = page("#a { animation: f 100s linear; scroll-timeline: --t }", PLAIN);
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
    let cost = |n: usize| {
        let css = "i { display: inline-block; width: 1px; height: 1px; animation: f 1s 1s linear; animation-timeline: scroll() } #c { height: 500px }";
        let mut t = page(css, &format!("<div id=s><div id=c>{}</div></div>", "<i></i>".repeat(n)));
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
    let (idle, moved, boxes) = cost(100);
    assert_eq!(idle, 0);
    assert!((100..=110).contains(&moved), "{moved}");
    // `opacity` no coloca nada de nuevo.
    assert!(boxes <= 2, "{boxes}");
    let (idle, moved, boxes) = cost(1000);
    assert_eq!(idle, 0);
    assert!((1000..=1010).contains(&moved), "{moved}");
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
    ] {
        assert_eq!(read(property, value), format!("true|{property}: {text};|{text}"));
    }
    // Como en Chrome, `auto` es la duracion inicial y se computa a `0s`.
    assert_eq!(read("animation-duration", "auto"), "true|animation-duration: auto;|0s");
    for (property, value) in [
        ("animation-timeline", "foo"),
        ("animation-timeline", "scroll(root root)"),
        ("animation-timeline", "view()"),
        ("scroll-timeline-name", "b"),
        ("view-timeline-name", "--a"),
        ("animation-range", "entry"),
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
