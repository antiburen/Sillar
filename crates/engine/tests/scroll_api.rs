//! `ScrollTimeline`, `ViewTimeline` y las animaciones de scripts que los siguen
//! (scroll-animations-1, web-animations-2). Los numeros salen como en Chrome 159, salvo donde la
//! norma dice otra cosa.
#![forbid(unsafe_code)]

mod common;
use common::*;

const BOXES: &str = "@keyframes f { from { opacity: 0 } to { opacity: 1 } }
    body { margin: 0 } #s { width: 100px; height: 100px; overflow: auto } #c { height: 300px; position: relative }
    #t { width: 20px; height: 20px; position: absolute; top: 150px }";

/// Una caja que desplaza 200 px, `#t` dentro y `#u` y `#w` fuera.
fn page(css: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>{BOXES} {css}</style><div id=s><div id=c><div id=t></div></div></div><div id=u></div><div id=w></div>
         <script>
         var at = v => v === null ? 'null' : typeof v === 'object' ? String(+v.value.toFixed(3)) + v.unit.replace('percent', '%') : String(v);
         var st = a => [a.playState, a.pending, at(a.currentTime), at(a.startTime)].join(' ');
         var op = e => String(+(+getComputedStyle(e).opacity).toFixed(3));
         var both = [{{ opacity: 0 }}, {{ opacity: 1 }}];
         </script>"
    ));
    turn(&mut t);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

/// Un par de fotogramas, como los pide el navegador.
fn turn(t: &mut Test) {
    for _ in 0..2 {
        t.tick(17);
        t.paint();
    }
}

fn run(t: &mut Test, code: &str) -> String {
    let out = t.js(code);
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    out
}

fn scroll(t: &mut Test, y: u32) {
    run(t, &format!("s.scrollTop = {y}"));
    turn(t);
}

/// Ejecuta, deja pasar unos fotogramas y lee.
fn after(t: &mut Test, code: &str, read: &str) -> String {
    run(t, code);
    turn(t);
    run(t, read)
}

#[test]
fn las_lineas_dicen_donde_estan() {
    let mut t = page("");
    run(&mut t, "var tl = new ScrollTimeline({ source: s }), vt = new ViewTimeline({ subject: document.getElementById('t') })");
    assert_eq!(run(&mut t, "[at(tl.currentTime), at(tl.duration), tl.source === s, tl.axis].join(' ')"), "0% 100% true block");
    assert_eq!(
        run(&mut t, "[at(vt.currentTime), vt.source === s, vt.subject.id, at(vt.startOffset), at(vt.endOffset), vt.axis].join(' ')"),
        "-41.667% true t 50px 170px block"
    );
    // Sin `source`, el documento, que aqui no desplaza nada; con `null`, ninguno.
    assert_eq!(
        run(
            &mut t,
            "[new ScrollTimeline().source === document.scrollingElement, at(new ScrollTimeline().currentTime), String(new ScrollTimeline({ source: null }).source), at(new ScrollTimeline({ source: u }).currentTime)].join(' ')"
        ),
        "true null null null"
    );
    scroll(&mut t, 100);
    assert_eq!(run(&mut t, "[at(tl.currentTime), at(vt.currentTime)].join(' ')"), "50% 41.667%");
    // La del documento sigue como estaba.
    assert_eq!(
        run(&mut t, "[typeof document.timeline.currentTime, document.timeline.duration, document.timeline instanceof AnimationTimeline].join(' ')"),
        "number  true"
    );
    for bad in [
        "new ScrollTimeline({ source: 3 })",
        "new ScrollTimeline({ axis: 'z' })",
        "new ViewTimeline()",
        "new ViewTimeline({})",
        "new ViewTimeline({ subject: s, inset: [] })",
        "new ViewTimeline({ subject: s, inset: ['10px'] })",
        "new ViewTimeline({ subject: s, inset: 'mucho' })",
        "new AnimationTimeline()",
    ] {
        assert_eq!(run(&mut t, &format!("try {{ {bad}; 'no' }} catch (e) {{ e.name }}")), "TypeError", "{bad}");
    }
    assert_eq!(
        after(
            &mut t,
            "var i = new ViewTimeline({ subject: document.getElementById('t'), inset: [CSS.px(10)] })",
            "[at(i.startOffset), at(i.endOffset)].join(' ')"
        ),
        "60px 160px"
    );
}

#[test]
fn animate_sigue_al_desplazamiento() {
    let mut t = page("");
    run(&mut t, "var tl = new ScrollTimeline({ source: s }), a = u.animate(both, { timeline: tl }), ready = 'no'; a.ready.then(() => ready = 'si')");
    assert_eq!(run(&mut t, "st(a) + ' ' + (a.timeline === tl)"), "running true null null true");
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a) + ' ' + ready + ' ' + op(u)"), "running false 0% 0% si 0");
    assert_eq!(
        run(
            &mut t,
            "var c = a.effect.getComputedTiming(); [a.effect.getTiming().duration, at(c.duration), at(c.endTime), at(c.localTime), c.progress].join(' ')"
        ),
        "auto 100% 100% 0% 0"
    );
    scroll(&mut t, 50);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u) + ' ' + a.overallProgress"), "running false 25% 0% 0.25 0.25");
    // Los tiempos van en tantos por ciento.
    for bad in ["a.currentTime = 10", "a.startTime = 10", "a.currentTime = CSS.px(10)", "a.startTime = CSS.s(1)"] {
        assert_eq!(run(&mut t, &format!("try {{ {bad}; 'no' }} catch (e) {{ e.name }}")), "TypeError", "{bad}");
    }
    assert_eq!(after(&mut t, "a.currentTime = CSS.percent(10)", "st(a) + ' ' + op(u)"), "running false 10% 15% 0.1");
    assert_eq!(after(&mut t, "a.pause()", "st(a)"), "paused false 10% null");
    scroll(&mut t, 100);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "paused false 10% null 0.1");
    // `play()` vuelve a alinearla con su tramo, al fotograma siguiente.
    run(&mut t, "a.play()");
    assert_eq!(run(&mut t, "st(a)"), "running true 10% null");
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "running false 50% 0% 0.5");
    assert_eq!(after(&mut t, "a.reverse()", "st(a) + ' ' + a.playbackRate"), "running false 50% 100% -1");
    scroll(&mut t, 50);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "running false 75% 100% 0.75");
    assert_eq!(after(&mut t, "a.reverse(); a.finish()", "st(a)"), "finished false 100% -75%");
    assert_eq!(after(&mut t, "a.cancel()", "st(a) + ' ' + op(u)"), "idle false null null 1");
}

#[test]
fn acaba_y_vuelve_con_el_desplazamiento() {
    let mut t = page("");
    run(
        &mut t,
        "var tl = new ScrollTimeline({ source: s }), a = u.animate(both, { timeline: tl }), seen = [], done = 0;
        a.onfinish = e => seen.push(at(e.currentTime) + ',' + at(e.timelineTime)); a.finished.then(() => done++)",
    );
    turn(&mut t);
    scroll(&mut t, 200);
    turn(&mut t);
    assert_eq!(run(&mut t, "[st(a), seen, done, s.getAnimations().length, u.getAnimations().length].join(' ')"), "finished false 100% 0% 100%,100% 1 0 1");
    scroll(&mut t, 20);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "running false 10% 0% 0.1");
    scroll(&mut t, 200);
    turn(&mut t);
    assert_eq!(run(&mut t, "[seen.length, a.playState].join(' ')"), "2 finished");
}

#[test]
fn el_tramo_reparte_los_tiempos() {
    let mut t = page("");
    run(
        &mut t,
        "var vt = new ViewTimeline({ subject: document.getElementById('t') }), b = w.animate(both, { timeline: vt, rangeStart: 'entry', rangeEnd: 'exit 50%', duration: 1000, delay: 100, endDelay: 50, iterations: 2, fill: 'both' })",
    );
    scroll(&mut t, 100);
    assert_eq!(run(&mut t, "st(b)"), "running false 41.667% 0%");
    assert_eq!(
        run(
            &mut t,
            "var c = b.effect.getComputedTiming(); [c.delay, c.endDelay, at(c.duration), at(c.activeDuration), at(c.endTime), c.progress.toFixed(3)].join(' ')"
        ),
        "100 50 42.636% 85.271% 91.667% 0.877"
    );
    assert_eq!(run(&mut t, "var r = b.rangeStart, e = b.rangeEnd; [r.rangeName, at(r.offset), e.rangeName, at(e.offset)].join(' ')"), "entry 0% exit 50%");
    // Un rango nuevo: sin nombre `rangeName` es null, y una palabra que no es `normal`, un error.
    for (given, want) in [
        ("'normal'", "normal"),
        ("CSS.percent(10)", "null 10%"),
        ("CSS.px(5)", "null 5px"),
        ("{ rangeName: 'contain' }", "contain 0%"),
        ("{ offset: CSS.percent(3) }", "null 3%"),
        ("'contain 25%'", "contain 25%"),
        ("new CSSKeywordValue('normal')", "normal"),
    ] {
        let read = "typeof b.rangeStart === 'string' ? b.rangeStart : String(b.rangeStart.rangeName) + ' ' + at(b.rangeStart.offset)";
        assert_eq!(run(&mut t, &format!("b.rangeStart = {given}; {read}")), want, "{given}");
    }
    for bad in ["CSS.number(3)", "'x'", "new CSSKeywordValue('auto')", "{ rangeName: 'medio' }", "{ offset: 3 }", "'1px; color: red'", "'10%, 20%'"] {
        assert_eq!(run(&mut t, &format!("try {{ b.rangeStart = {bad}; 'no' }} catch (e) {{ e.name }}")), "TypeError", "{bad}");
    }
    // Sin linea de desplazamiento se guarda y no hace nada.
    assert_eq!(
        run(&mut t, "var d = w.animate(both, { duration: 1000, rangeStart: 'entry' }); [d.rangeStart.rangeName, d.timeline === document.timeline].join(' ')"),
        "entry true"
    );
}

#[test]
fn cambiar_de_linea_conserva_el_progreso() {
    let mut t = page("");
    run(&mut t, "var tl = new ScrollTimeline({ source: s }), a = u.animate(both, 1000); a.currentTime = 250; a.timeline = tl");
    // Hasta el fotograma no tiene tiempo en la nueva.
    assert_eq!(run(&mut t, "st(a)"), "running true null null");
    scroll(&mut t, 20);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "running false 10% 0% 0.1");
    assert_eq!(after(&mut t, "a.timeline = document.timeline; a.pause()", "[a.playState, a.currentTime >= 100, a.startTime].join(' ')"), "paused true ");
    assert_eq!(after(&mut t, "a.timeline = tl", "st(a).split(' ')[0]"), "paused");
    assert_eq!(after(&mut t, "a.timeline = null", "[a.timeline, Math.round(a.currentTime)].join(' ')"), " 100");
    // Y por el constructor.
    assert_eq!(
        run(
            &mut t,
            "var e = new KeyframeEffect(w, both), b = new Animation(e, tl), c = new Animation(e, null); [c.timeline, new Animation().timeline === document.timeline, new Animation(null, tl).timeline === tl].join(' ')"
        ),
        " true true"
    );
    assert_eq!(
        after(&mut t, "c.cancel(); var d = new Animation(new KeyframeEffect(w, both), tl); d.play()", "st(d) + ' ' + op(w)"),
        "running false 10% 0% 0.1"
    );
}

#[test]
fn las_de_css_dan_su_linea() {
    let mut t = page(
        "#u { animation: f linear both; animation-timeline: --s } body { timeline-scope: --s } #s { scroll-timeline: --s }
        #t { animation: f linear both; animation-timeline: view(); animation-range: entry exit 20% }",
    );
    run(&mut t, "var a = u.getAnimations()[0], b = document.getElementById('t').getAnimations()[0]");
    assert_eq!(
        run(&mut t, "[a.timeline instanceof ScrollTimeline, a.timeline.source === s, a.timeline.axis, a.timeline === a.timeline, st(a)].join(' ')"),
        "true true block true running false 0% 0%"
    );
    assert_eq!(
        run(
            &mut t,
            "[b.timeline instanceof ViewTimeline, b.timeline.subject.id, b.rangeStart.rangeName, b.rangeEnd.rangeName, at(b.rangeEnd.offset)].join(' ')"
        ),
        "true t entry exit 20%"
    );
    scroll(&mut t, 50);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u) + ' ' + at(a.effect.getComputedTiming().duration)"), "running false 25% 0% 0.25 100%");
    assert_eq!(after(&mut t, "a.pause()", "st(a)"), "paused false 25% null");
    scroll(&mut t, 100);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "paused false 25% null 0.25");
    assert_eq!(after(&mut t, "a.play()", "st(a) + ' ' + op(u)"), "running false 50% 0% 0.5");
    assert_eq!(after(&mut t, "a.currentTime = CSS.percent(10)", "st(a) + ' ' + op(u)"), "running false 10% 40% 0.1");
    // Un rango puesto por el script manda sobre el del estilo.
    assert_eq!(
        after(&mut t, "b.rangeStart = 'contain'; b.rangeEnd = 'contain'", "[b.rangeStart.rangeName, b.rangeEnd.rangeName, at(b.currentTime)].join(' ')"),
        "contain contain 25%"
    );
    // Y otra linea la deja en manos del script.
    assert_eq!(after(&mut t, "a.timeline = document.timeline", "[a.timeline === document.timeline, typeof a.currentTime].join(' ')"), "true number");
}

#[test]
fn lo_que_espera_a_una_linea_inactiva_llega_cuando_se_activa() {
    let mut t = page("");
    run(&mut t, "var tl = new ScrollTimeline({ source: u }), a = w.animate(both, { timeline: tl }), ready = 'no'; a.ready.then(() => ready = 'si')");
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a) + ' ' + ready"), "running true null null no");
    // Sin que la pagina pida fotogramas, al activarse la linea.
    run(&mut t, "u.style.cssText = 'height: 10px; overflow: auto'; u.innerHTML = '<div style=height:50px></div>'");
    turn(&mut t);
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a) + ' ' + ready"), "running false 0% 0% si");
}

#[test]
fn un_nombre_que_nadie_declara_no_deja_sin_linea_para_siempre() {
    let mut t = page("#u { animation: f 1s linear; animation-timeline: --nada }");
    assert_eq!(run(&mut t, "var a = u.getAnimations()[0]; String(a.timeline) + ' ' + a.currentTime"), "null null");
    assert_eq!(after(&mut t, "u.style.animationTimeline = 'auto'", "[a.timeline === document.timeline, typeof a.currentTime].join(' ')"), "true number");
}

#[test]
fn quitar_la_linea_a_una_de_css_la_cancela_y_no_la_deja_esperando() {
    let mut t = page("#u { animation: f 100s linear }");
    run(&mut t, "var seen = [], ready = 'no'; u.addEventListener('animationcancel', () => seen.push('cancel')); var a = u.getAnimations()[0]");
    turn(&mut t);
    run(&mut t, "a.timeline = null; a.ready.then(() => ready = 'si')");
    turn(&mut t);
    turn(&mut t);
    assert_eq!(run(&mut t, "[seen, ready, a.pending, a.timeline].join(' ')"), "cancel si false ");
}

#[test]
fn un_salto_mas_alla_del_final_se_conserva_y_finish_avisa_en_el_momento() {
    let mut t = page("");
    run(&mut t, "var tl = new ScrollTimeline({ source: s }), a = u.animate(both, { timeline: tl }), done = 'no'; a.finished.then(() => done = 'si')");
    turn(&mut t);
    assert_eq!(run(&mut t, "a.startTime = CSS.percent(-110); st(a)"), "finished false 110% -110%");
    assert_eq!(after(&mut t, "1", "st(a) + ' ' + done + ' ' + op(u)"), "finished false 110% -110% si 1");
    // Vuelta atras: vuelve a estar en marcha.
    assert_eq!(after(&mut t, "a.startTime = CSS.percent(-10)", "st(a) + ' ' + op(u)"), "running false 10% -10% 0.1");
    scroll(&mut t, 200);
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a)"), "finished false 100% -10%");
    scroll(&mut t, 0);
    assert_eq!(run(&mut t, "st(a) + ' ' + op(u)"), "running false 10% -10% 0.1");
    // Sin velocidad no hay inicio infinito, y la linea no hace falta que avance.
    assert_eq!(after(&mut t, "a.playbackRate = 0; a.currentTime = CSS.percent(30)", "a.playbackRate + ' ' + at(a.currentTime) + ' ' + op(u)"), "0 30% 0.3");
    assert_eq!(after(&mut t, "a.reverse()", "Object.is(a.playbackRate, 0) + ''"), "true");
    assert_eq!(run(&mut t, "a.playbackRate = 1; a.startTime = null; a.playState"), "paused");
    assert_eq!(run(&mut t, "try { new Animation(new KeyframeEffect(w, both), null).reverse(); 'no' } catch (e) { e.name }"), "InvalidStateError");
}

#[test]
fn una_sin_elemento_avisa_igual_y_sin_linea_activa_finish_deja_lo_pendiente() {
    let mut t = page("");
    run(
        &mut t,
        "var tl = new ScrollTimeline({ source: s }), a = u.animate(both, { timeline: tl }), done = 'no'; a.effect.target = null; a.finished.then(() => done = 'si')",
    );
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a) + ' ' + done + ' ' + op(u)"), "running false 0% 0% no 1");
    scroll(&mut t, 200);
    turn(&mut t);
    assert_eq!(run(&mut t, "st(a) + ' ' + done"), "finished false 100% 0% si");
    run(&mut t, "var b = w.animate(both, { timeline: new ScrollTimeline({ source: u }) }), end = 'no'; b.finished.then(() => end = 'si'); b.finish()");
    turn(&mut t);
    assert_eq!(run(&mut t, "st(b) + ' ' + end"), "finished true 100% null si");
}

#[test]
fn una_linea_de_vista_por_elemento_se_activa_entera_en_un_fotograma() {
    let mut t = page("#c div { width: 2px; height: 2px }");
    run(
        &mut t,
        "var all = []; for (let i = 0; i < 300; i++) { const e = c.appendChild(document.createElement('div')); all.push(e.animate(both, { timeline: new ViewTimeline({ subject: e }) })); } var n = 0; all.forEach(a => a.ready.then(() => n++))",
    );
    let before = t.page.layout_passes();
    turn(&mut t);
    assert!(t.page.layout_passes() - before <= 4, "{}", t.page.layout_passes() - before);
    assert_eq!(run(&mut t, "[n, all.filter(a => a.pending).length, all[0].playState].join(' ')"), "300 0 running");
}

#[test]
fn recorrer_muchas_con_linea_propia_no_mide_tras_cada_cambio() {
    let mut t = page("#c div { width: 2px; height: 2px }");
    run(
        &mut t,
        "var all = []; for (let i = 0; i < 300; i++) { const e = c.appendChild(document.createElement('div')); all.push(e.animate(both, { timeline: new ViewTimeline({ subject: e }) })); }",
    );
    turn(&mut t);
    turn(&mut t);
    let before = t.page.layout_passes();
    run(&mut t, "all.forEach(a => a.pause())");
    assert!(t.page.layout_passes() - before <= 4, "{}", t.page.layout_passes() - before);
    assert_eq!(run(&mut t, "[all.filter(a => a.playState === 'paused').length, typeof all[299].currentTime.value].join(' ')"), "300 number");
    turn(&mut t);
    run(&mut t, "all.forEach(a => a.play())");
    turn(&mut t);
    assert_eq!(run(&mut t, "all.filter(a => a.playState === 'running').length + ''"), "300");
}

#[test]
fn numeros_que_no_caben() {
    let mut t = page("");
    run(&mut t, "var tl = new ScrollTimeline({ source: s }), a = u.animate(both, { timeline: tl }), d = w.animate(both, 1000)");
    turn(&mut t);
    for bad in [
        "d.currentTime = Infinity",
        "d.currentTime = NaN",
        "d.startTime = -Infinity",
        "a.currentTime = CSS.percent(Infinity)",
        "a.startTime = CSS.percent(NaN)",
    ] {
        assert_eq!(run(&mut t, &format!("try {{ {bad}; 'no' }} catch (e) {{ e.name }}")), "TypeError", "{bad}");
    }
    for big in ["1e38", "-1e38", "1e300", "-1e300"] {
        after(&mut t, &format!("a.currentTime = CSS.percent({big}); a.startTime = CSS.percent({big}); a.playbackRate = {big}"), "st(a) + op(u)");
        after(&mut t, "a.playbackRate = 1", "st(a) + op(u)");
        after(&mut t, &format!("a.rangeStart = CSS.percent({big}); a.rangeEnd = CSS.px({big})"), "st(a) + op(u)");
        after(&mut t, &format!("a.effect.updateTiming({{ duration: 1e38, delay: {big} }})"), "st(a) + op(u)");
        after(&mut t, "a.effect.updateTiming({ duration: 'auto', delay: 0 }); a.rangeStart = 'normal'; a.rangeEnd = 'normal'", "st(a)");
    }
    assert_eq!(after(&mut t, "a.play()", "st(a).split(' ')[0]"), "running");
}

#[test]
fn get_animations_da_las_que_estan_en_curso_o_surten_efecto() {
    let mut t = page("");
    let n = "w.getAnimations().length + ''";
    // En una linea de desplazamiento, acabada antes del final de la linea y sin relleno.
    run(&mut t, "var a = w.animate(both, { timeline: new ScrollTimeline({ source: s }), rangeEnd: '50%' })");
    turn(&mut t);
    scroll(&mut t, 150);
    assert_eq!(run(&mut t, "a.playState + ' ' + w.getAnimations().length"), "finished 1");
    assert_eq!(run(&mut t, "a.cancel(); w.getAnimations().length + ''"), "0");
    // En la del documento: antes de empezar, solo si va hacia delante o rellena hacia atras.
    run(&mut t, "var b = w.animate(both, { duration: 1000, delay: 1000 })");
    assert_eq!(run(&mut t, n), "1");
    assert_eq!(run(&mut t, "b.pause(); b.currentTime = 500; b.playbackRate = -1; w.getAnimations().length + ''"), "0");
    assert_eq!(run(&mut t, "b.effect.updateTiming({ fill: 'backwards' }); w.getAnimations().length + ''"), "1");
    // Parada pasado el final: solo si rellena hacia delante.
    assert_eq!(run(&mut t, "b.playbackRate = 1; b.effect.updateTiming({ fill: 'none' }); b.currentTime = 2000; w.getAnimations().length + ''"), "0");
    assert_eq!(run(&mut t, "b.effect.updateTiming({ fill: 'forwards' }); w.getAnimations().length + ''"), "1");
    assert_eq!(run(&mut t, "b.cancel(); w.animate(both, 0); w.getAnimations().length + ''"), "0");
    // Invertida y acabada en el principio: la deja en la lista el relleno hacia atras, no el otro, y
    // sin surtir efecto no retira a la que habia debajo.
    run(
        &mut t,
        "var under = u.animate(both, { duration: 1000, fill: 'forwards' }), over = u.animate(both, { duration: 1000, fill: 'forwards' }); over.pause(); over.reverse(); under.finish(); over.finish()",
    );
    turn(&mut t);
    assert_eq!(run(&mut t, "[under.replaceState, u.getAnimations().length, u.getAnimations()[0] === under].join(' ')"), "active 1 true");
    // Con relleno hacia atras si surte efecto en el principio, y entonces la retira.
    run(&mut t, "over.effect.updateTiming({ fill: 'backwards' }); over.play(); over.finish()");
    turn(&mut t);
    assert_eq!(run(&mut t, "[under.replaceState, u.getAnimations().length, u.getAnimations()[0] === over].join(' ')"), "removed 1 true");
}

#[test]
fn reverse_sigue_desde_donde_esta_y_la_velocidad_llega_con_ready() {
    let mut t = page("");
    run(
        &mut t,
        "var a = w.animate(both, 1000), say = () => [a.playState, a.pending, Math.round(a.currentTime / 100) * 100, a.startTime === null, a.playbackRate].join(' ')",
    );
    turn(&mut t);
    // En marcha: ni salta al final ni cambia de sitio; la velocidad, al quedar lista.
    assert_eq!(run(&mut t, "a.currentTime = 300; a.reverse(); say()"), "running true 300 false 1");
    turn(&mut t);
    assert_eq!(run(&mut t, "say()"), "running false 300 false -1");
    // Parada: sigue desde su tiempo, y dos veces se anulan.
    run(&mut t, "a.pause(); a.currentTime = 600");
    turn(&mut t);
    assert_eq!(run(&mut t, "a.playbackRate = 1; a.reverse(); a.reverse(); say()"), "running true 600 true 1");
    turn(&mut t);
    assert_eq!(run(&mut t, "say()"), "running false 600 false 1");
    // Acabada: vuelve desde el final.
    run(&mut t, "a.finish()");
    turn(&mut t);
    assert_eq!(run(&mut t, "a.reverse(); say()"), "running true 1000 true 1");
    turn(&mut t);
    assert_eq!(run(&mut t, "say()"), "running false 1000 false -1");
    // Con velocidad cero queda en marcha y donde estaba; sin fin no se puede invertir.
    assert_eq!(run(&mut t, "a.currentTime = 500; a.playbackRate = 0; a.reverse(); say()"), "running true 500 true 0");
    assert_eq!(
        run(
            &mut t,
            "var i = w.animate(both, { duration: 1000, iterations: Infinity }); i.cancel(); try { i.reverse(); 'no' } catch (e) { e.name + ' ' + i.playbackRate }"
        ),
        "InvalidStateError 1"
    );
}

#[test]
fn play_toma_el_inicio_del_fotograma_que_la_deja_lista() {
    let mut t = page("");
    // Creada en una tarea: pendiente hasta el fotograma, con el tiempo guardado; dos, a la vez.
    run(&mut t, "var a = w.animate(both, 100000), b, log = []; a.ready.then(() => log.push(Math.round(a.currentTime)))");
    assert_eq!(run(&mut t, "[a.pending, a.playState, a.startTime, a.currentTime].join(' ')"), "true running  0");
    t.tick(5);
    run(&mut t, "b = w.animate(both, 100000)");
    turn(&mut t);
    assert_eq!(run(&mut t, "[a.pending, a.startTime === b.startTime, log].join(' ')"), "false true 0");
    // Creada en un `requestAnimationFrame`: empieza en ese mismo fotograma.
    run(&mut t, "var c, at; requestAnimationFrame(time => { at = time; c = w.animate(both, 100000); })");
    turn(&mut t);
    assert_eq!(run(&mut t, "[c.pending, c.startTime === at].join(' ')"), "false true");
    // Sin duracion: `finished` no espera al fotograma.
    run(&mut t, "var done = []; var z = w.animate(both, 0); z.finished.then(() => done.push('fin')); z.ready.then(() => done.push('lista'))");
    assert_eq!(run(&mut t, "done.join()"), "fin");
    turn(&mut t);
    assert_eq!(run(&mut t, "done.join()"), "fin,lista");
}

#[test]
fn lo_que_espera_a_ready_no_pierde_su_sitio() {
    let mut t = page("");
    // Puesta pasado el final antes de estar lista: se conserva.
    run(&mut t, "var a = w.animate(both, 1000); a.currentTime = 2000");
    turn(&mut t);
    assert_eq!(run(&mut t, "[a.playState, a.currentTime].join(' ')"), "finished 2000");
    // `play()` sobre una pausa sin cumplir: el inicio es el que habia.
    run(&mut t, "var b = w.animate(both, 100000), was = document.timeline.currentTime - 5000; b.startTime = was; b.pause(); b.play()");
    turn(&mut t);
    assert_eq!(run(&mut t, "[b.startTime === was, b.pending, b.playState].join(' ')"), "true false running");
}

#[test]
fn mil_animate_no_miden_ni_disenan_de_mas() {
    let mut t = page("#c div { width: 2px; height: 2px }");
    turn(&mut t);
    let before = t.page.layout_passes();
    run(&mut t, "var all = []; for (let i = 0; i < 1000; i++) all.push(c.appendChild(document.createElement('div')).animate(both, 100000))");
    turn(&mut t);
    assert!(t.page.layout_passes() - before <= 4, "{}", t.page.layout_passes() - before);
    assert_eq!(t.page.timeline_passes(), 0);
    assert_eq!(run(&mut t, "all.filter(a => !a.pending && a.playState === 'running').length + ''"), "1000");
}

// La cubierta de `#t` va de 50 a 170 px de desplazamiento y la contenida de 70 a 150.
const RANGED: &str = "var vt = new ViewTimeline({ subject: document.getElementById('t') }), el = document.getElementById('t'),
    over = [{ offset: 'cover 0%', opacity: 0 }, { offset: { rangeName: 'cover', offset: CSS.percent(100) }, opacity: 1 }],
    opts = { timeline: vt, rangeStart: 'contain 0%', rangeEnd: 'contain 100%', fill: 'both' },
    ks = a => a.effect.getKeyframes().map(k => (typeof k.offset === 'object' && k.offset ? k.offset.rangeName + ' ' + at(k.offset.offset) : String(k.offset)) + '=' + (k.computedOffset === null ? null : +k.computedOffset.toFixed(6))).join(', ')";

#[test]
fn los_fotogramas_de_un_guion_van_en_tramos_con_nombre() {
    let mut t = page("");
    run(&mut t, RANGED);
    assert_eq!(after(&mut t, "var a = el.animate(over, opts)", "ks(a)"), "cover 0%=-0.25, cover 100%=1.25");
    for (y, opacity) in [(70, "0.167"), (110, "0.5"), (150, "0.833")] {
        scroll(&mut t, y);
        assert_eq!(run(&mut t, "op(el)"), opacity, "desplazado {y}");
    }
    // Con un retraso siguen clavados a su sitio del desplazamiento.
    scroll(&mut t, 130);
    assert_eq!(after(&mut t, "a.effect.updateTiming({ delay: 100, duration: 100 })", "[op(el), ks(a)].join(' ')"), "0.667 cover 0%=-1.5, cover 100%=1.5");
    // En la del documento no hay tramos: no cuentan; al volver, si.
    assert_eq!(after(&mut t, "a.timeline = document.timeline", "[op(el), ks(a)].join(' ')"), "1 cover 0%=null, cover 100%=null");
    assert_eq!(after(&mut t, "a.effect.updateTiming({ delay: 0, duration: 'auto' }); a.timeline = vt", "op(el)"), "0.667");
    // Ni en la de un desplazamiento.
    assert_eq!(
        after(&mut t, "a.cancel(); a = el.animate(over, { timeline: new ScrollTimeline({ source: s }), fill: 'both' })", "[op(el), ks(a)].join(' ')"),
        "1 cover 0%=null, cover 100%=null"
    );
    // Las demas se reparten sin contarlos, y el orden entre ellos es libre.
    assert_eq!(
        after(&mut t, "a.cancel(); a = el.animate([{ offset: .2 }, over[0], {}, {}, over[1], { offset: .8, opacity: 1 }], opts)", "ks(a)"),
        "0.2=0.2, cover 0%=-0.25, null=0.4, null=0.6, cover 100%=1.25, 0.8=0.8"
    );
    assert_eq!(run(&mut t, "a.effect.setKeyframes([{ offset: 'contain 75%' }, { offset: 'contain 25%' }]); ks(a)"), "contain 75%=0.75, contain 25%=0.25");
    // Cambiar de fotogramas una que ya seguia la linea.
    assert_eq!(
        after(&mut t, "a.effect.setKeyframes({ opacity: [0, 1], offset: ['entry 0%', 'exit 100%'] })", "[op(el), ks(a)].join(' ')"),
        "0.667 entry 0%=-0.25, exit 100%=1.25"
    );
}

#[test]
fn posiciones_de_fotograma_escritas_como_texto() {
    let mut t = page("");
    assert_eq!(
        run(
            &mut t,
            "['0.5', '50%', 'calc(20% + 30%)', 'from', ' TO ', CSS.percent(25), { offset: CSS.percent(75) }]
             .map(o => new KeyframeEffect(u, [{ offset: o }]).getKeyframes()[0].offset).join(' ')"
        ),
        "0.5 0.5 0.5 0 1 0.25 0.75"
    );
    for bad in [
        "'-1'",
        "'2'",
        "'-10%'",
        "'110%'",
        "''",
        "'entry'",
        "'entry 3px'",
        "'here 0%'",
        "'cover 50% eureka'",
        "'0.5 eureka'",
        "CSS.px(1)",
        "true",
        "{ rangeName: 'Entry', offset: CSS.percent(0) }",
        "{ rangeName: 'somewhere', offset: CSS.percent(0) }",
        "{ rangeName: 'entry', offset: CSS.px(0) }",
        "{ rangeName: 'entry' }",
    ] {
        let made = format!("try {{ new KeyframeEffect(u, [{{ offset: {bad} }}]); 'vale' }} catch (e) {{ e.name }}");
        assert_eq!(run(&mut t, &made), "TypeError", "{bad}");
    }
    // Tambien sin ningun fotograma al que darlas; un numero que sobra no se mira.
    let without = "['here 0%', ['2'], [{ rangeName: 'x', offset: CSS.percent(0) }], 2, [null, 5]]
        .map(o => { try { new KeyframeEffect(u, { offset: o }); return 'vale' } catch (e) { return e.name } }).join(' ')";
    assert_eq!(run(&mut t, without), "TypeError TypeError TypeError vale vale");
}

// El pintado empieza donde dice `iterationStart`, como `getComputedTiming()` (web-animations-1 4.8).
#[test]
fn iteration_start_cuenta_tambien_al_pintar() {
    let mut t = page("");
    run(
        &mut t,
        "var made = (o, time) => { const a = u.animate([{ opacity: 0 }, { opacity: 1 }], Object.assign({ duration: 1000, fill: 'both' }, o)); a.pause(); a.currentTime = time; return a }",
    );
    for (options, time, opacity) in [
        ("{ iterationStart: .25 }", 500, "0.75"),
        ("{ iterationStart: .75 }", 500, "0.25"),
        ("{ iterationStart: 1, direction: 'alternate', iterations: 2 }", 250, "0.75"),
        // Al final y antes de empezar.
        ("{ iterationStart: .5 }", 2000, "0.5"),
        ("{ iterationStart: .5, delay: 100 }", 0, "0.5"),
        ("{ iterationStart: 1, iterations: 0 }", 500, "0"),
        ("{ iterationStart: .25, iterations: Infinity, duration: 0 }", 500, "0.25"),
    ] {
        let read = after(&mut t, &format!("var a = made({options}, {time})"), "[op(u), +(+a.effect.getComputedTiming().progress).toFixed(3)].join(' ')");
        assert_eq!(read, format!("{opacity} {opacity}"), "{options}");
        run(&mut t, "a.cancel()");
    }
}

#[test]
fn solo_paga_quien_usa_una_linea_de_desplazamiento() {
    let mut t = page("");
    run(&mut t, "var d = w.animate(both, 1000); d.currentTime = 500; d.rangeStart = 'entry'; w.getAnimations().length");
    scroll(&mut t, 50);
    assert_eq!(t.page.timeline_passes(), 0);
    run(&mut t, "d.cancel(); var a = u.animate(both, { timeline: new ScrollTimeline({ source: s }) })");
    turn(&mut t);
    assert!(t.page.timeline_passes() > 0);
    // Sin cambios no se vuelve a medir, ni se recalcula el diseno.
    let (passes, layouts) = (t.page.timeline_passes(), t.page.layout_passes());
    turn(&mut t);
    assert_eq!((t.page.timeline_passes(), t.page.layout_passes()), (passes, layouts));
    // Cancelada, ya no la hay.
    after(&mut t, "a.cancel()", "1");
    let passes = t.page.timeline_passes();
    scroll(&mut t, 100);
    assert_eq!(t.page.timeline_passes(), passes);
}

#[test]
fn cien_animate_en_una_linea_disenan_lo_mismo_que_uno() {
    let mut t = page("");
    run(
        &mut t,
        "var tl = new ScrollTimeline({ source: s }), vt = e => new ViewTimeline({ subject: e }), mk = () => c.appendChild(document.createElement('div'))",
    );
    turn(&mut t);
    let mut cost = |code: &str| {
        let before = t.page.layout_passes();
        run(&mut t, code);
        let spent = t.page.layout_passes() - before;
        turn(&mut t);
        spent
    };
    let one = cost("mk().animate(both, { timeline: tl })");
    assert_eq!(cost("for (let i = 0; i < 100; i++) mk().animate(both, { timeline: tl })"), one);
}

#[test]
fn mil_animaciones_de_scripts_cuestan_en_proporcion() {
    let mut t = page("");
    run(
        &mut t,
        "var tl = new ScrollTimeline({ source: s }), list = []; for (let i = 0; i < 1000; i++) { const e = document.createElement('div'); c.appendChild(e); list.push(e.animate(both, { timeline: tl })); }",
    );
    turn(&mut t);
    let passes = t.page.timeline_passes();
    scroll(&mut t, 50);
    // Una pasada por desplazamiento, no una por animacion.
    assert!(t.page.timeline_passes() - passes <= 2, "{}", t.page.timeline_passes() - passes);
    assert_eq!(run(&mut t, "[at(list[0].currentTime), at(list[999].currentTime), op(list[999].effect.target)].join(' ')"), "25% 25% 0.25");
}
