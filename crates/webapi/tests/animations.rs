//! Web Animations: `Element.animate()`, `Animation` y `KeyframeEffect`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_css::values::{AnimationDirection, AnimationFillMode};
use sillar_webapi::*;

/// Pasa el tiempo como en una pagina que se ve: tareas y, si se pidio, un fotograma (los eventos
/// de las animaciones salen en el paso "actualizar animaciones y enviar eventos" del fotograma).
fn advance(w: &mut Window, sh: &Shared, ms: f64) {
    sh.now.set(sh.now.get() + ms);
    w.run_tasks(10_000);
    if w.wants_animation_frame() {
        w.run_animation_frame(sh.now.get());
        w.run_tasks(10_000);
    }
}

#[test]
fn animate_avanza_y_termina() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<div id=a></div><img id=i>';
        const a = document.getElementById('a').animate([{ opacity: 0 }, { opacity: 1, transform: 'scale(2)' }], { duration: 200, easing: 'ease-out', fill: 'forwards' });
        eq(a instanceof Animation, true); eq(a instanceof EventTarget, true);
        eq(a.playState, 'running'); eq(a.currentTime, 0); eq(a.effect.target.id, 'a');
        const k = a.effect.getKeyframes();
        eq(k.length, 2); eq(k[1].computedOffset, 1); eq(k[1].transform, 'scale(2)'); eq(k[0].opacity, '0');
        eq(a.effect.getTiming().duration, 200); eq(a.effect.getComputedTiming().endTime, 200);
        window.log = [];
        a.onfinish = e => log.push('onfinish:' + e.currentTime + ':' + (e instanceof AnimationPlaybackEvent));
        a.addEventListener('finish', () => log.push('finish'));
        a.finished.then(x => log.push('promesa:' + (x === a)));
        eq(document.getElementById('a').getAnimations()[0], a); eq(document.getAnimations().length, 1);
        // El ejemplo de GitHub: una animacion pausada sobre una imagen sin cargar.
        const b = document.getElementById('i').animate([{ opacity: 0 }, { opacity: 1 }], { duration: 200, easing: 'ease-out', fill: 'backwards' });
        b.pause(); eq(b.playState, 'paused'); b.cancel(); eq(b.playState, 'idle'); eq(b.currentTime, null);
        window.a = a;
        "#,
    );
    // El inicio sale del primer fotograma (aqui, sin que pase tiempo); hasta el, el motor la tiene
    // quieta en cero.
    assert!(sh.animations.borrow().values().next().unwrap().as_ref().is_some_and(|s| s.paused));
    advance(&mut w, &sh, 0.0);
    {
        let m = sh.animations.borrow();
        let s = m.values().next().unwrap().as_ref().unwrap();
        assert_eq!(
            s.keyframes,
            vec![
                (sillar_css::KeyframeOffset::plain(0.0), None, "opacity:0".to_string()),
                (sillar_css::KeyframeOffset::plain(1.0), None, "opacity:1;transform:scale(2)".to_string())
            ]
        );
        assert_eq!(
            (s.duration, s.fill, s.direction, s.easing.as_str(), s.paused, s.rate),
            (0.2, AnimationFillMode::Forwards, AnimationDirection::Normal, "ease-out", false, 1.0)
        );
        assert_eq!(m.values().nth(1).unwrap(), &None, "cancelada: el motor la retira");
    }
    advance(&mut w, &sh, 100.0);
    check(&mut w, "eq(a.currentTime, 100); eq(a.playState, 'running'); eq(log.length, 0);");
    advance(&mut w, &sh, 150.0);
    advance(&mut w, &sh, 1.0);
    check(
        &mut w,
        "eq(a.playState, 'finished'); eq(a.currentTime, 200); eq(log.join(), 'promesa:true,onfinish:200:true,finish'); eq(document.getAnimations().length, 1, 'rellena: sigue en efecto');",
    );
    let m = sh.animations.borrow();
    let s = m.values().next().unwrap().as_ref().unwrap();
    assert!(s.paused && (s.current_time - 0.2).abs() < 1e-6, "{s:?}");
    assert!(errors(&sh).is_empty(), "{:?}", errors(&sh));
}

#[test]
fn control_de_la_reproduccion() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<p id=p></p>';
        const p = document.getElementById('p');
        const a = p.animate({ opacity: [1, 0.5, 0], offset: [0, 0.2], easing: 'steps(2)' }, 1000);
        const k = a.effect.getKeyframes();
        eq(k.map(f => f.computedOffset).join(), '0,0.2,1'); eq(k[1].easing, 'steps(2)');
        a.pause(); a.currentTime = 250; eq(a.playState, 'paused'); eq(a.startTime, null);
        a.playbackRate = 2; eq(a.currentTime, 250);
        a.play(); eq(a.playState, 'running');
        window.a = a;
        let rejected = '';
        a.finished.catch(e => { rejected = e.name; });
        window.check = () => rejected;
        throws(() => p.animate([{ opacity: 1, offset: 0.8 }, { opacity: 0, offset: 0.2 }]), 'TypeError');
        throws(() => p.animate([], { duration: -1 }), 'TypeError');
        const inf = p.animate([], { iterations: Infinity, duration: 10 });
        throws(() => inf.finish(), 'InvalidStateError');
        inf.cancel();
        const e = new KeyframeEffect(p, { color: ['red', 'blue'] }, { duration: 50, delay: 10 });
        const b = new Animation(e, document.timeline);
        eq(b.playState, 'idle'); b.play(); eq(b.effect.getComputedTiming().progress, null, 'antes del retraso');
        window.b = b;
        "#,
    );
    advance(&mut w, &sh, 0.0);
    advance(&mut w, &sh, 40.0);
    check(&mut w, "eq(a.currentTime, 330); eq(b.playState, 'running'); eq(b.effect.getComputedTiming().progress, 0.6);");
    // `reverse()` deja la velocidad pendiente hasta `ready`; al cancelar se pone igual.
    check(
        &mut w,
        "a.reverse(); eq(a.playbackRate, 2); eq(a.pending, true); eq(a.currentTime, 330); a.cancel(); eq(a.playState, 'idle'); eq(a.playbackRate, -2);",
    );
    w.run_tasks(100);
    check(
        &mut w,
        "eq(check(), 'AbortError'); b.finish(); eq(b.currentTime, 60); eq(b.playState, 'finished'); eq(document.getAnimations().length, 0, 'sin relleno no queda en efecto');",
    );
    assert!(errors(&sh).is_empty(), "{:?}", errors(&sh));
}

#[test]
fn las_tapadas_se_retiran() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<p id=p></p>';
        const p = document.getElementById('p');
        window.list = [];
        for (let i = 0; i < 5; i++) { const x = p.animate({ opacity: [0, 1] }, { duration: 10, fill: 'forwards' }); x.finish(); list.push(x); }
        // Se retiran en el siguiente fotograma, no en el acto.
        eq(p.getAnimations().length, 5);
        "#,
    );
    advance(&mut w, &sh, 16.0);
    check(
        &mut w,
        r#"
        const p = document.getElementById('p');
        eq(p.getAnimations().length, 1); eq(list[0].replaceState, 'removed'); eq(list[4].replaceState, 'active');
        const q = p.animate({ transform: ['none', 'scale(2)'] }, { duration: 10, fill: 'forwards' }); q.finish();
        "#,
    );
    advance(&mut w, &sh, 16.0);
    check(&mut w, "eq(document.getElementById('p').getAnimations().length, 2, 'otra propiedad no tapa');");
    assert!(errors(&sh).is_empty(), "{:?}", errors(&sh));
}

/// El tiempo actual fijado se lee tal cual, la linea de tiempo es la del fotograma en sus
/// callbacks y los eventos de las animaciones salen al empezar el
/// fotograma, antes de los `requestAnimationFrame`: antes el reloj se leia en directo (con saltos
/// de 0,1 ms) y los eventos iban en un temporizador, y unas pruebas de web-platform-tests pasaban
/// o no segun el instante.
#[test]
fn reloj_y_eventos_deterministas() {
    let (mut w, sh) = window();
    // Un reloj con decimales: restar y volver a sumar pierde bits.
    sh.now.set(sh.now.get() + 98765.4321);
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<div id=a></div>';
        const a = document.getElementById('a').animate(null, 100000);
        for (const v of [-1000, 0, 0.1, 1234.567, 5000, 99999.9]) {
          a.currentTime = v;
          eq(a.currentTime, v); eq(a.effect.getComputedTiming().localTime, v);
        }
        window.order = [];
        requestAnimationFrame(t => { order.push('raf'); order.push(document.timeline.currentTime === t); });
        a.oncancel = () => order.push('cancel');
        a.cancel();
        "#,
    );
    sh.now.set(sh.now.get() + 1.0);
    w.run_tasks(10_000);
    check(&mut w, "eq(order.join(), '', 'sin fotograma no hay eventos ni callbacks');");
    advance(&mut w, &sh, 16.0);
    check(&mut w, "eq(order.join(), 'cancel,raf,true');");
}

#[test]
fn composite_llega_con_cada_fotograma() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<div id=a></div>';
        const a = document.getElementById('a').animate([{ width: '1px' }, { width: '2px', composite: 'accumulate' }, { width: '3px', composite: 'replace' }], { duration: 200, composite: 'add' });
        eq(a.effect.composite, 'add');
        eq(a.effect.getKeyframes().map(k => k.composite).join(), 'auto,accumulate,replace');
        // Fuera de la enumeracion: el atributo no cambia; en una opcion, se lanza.
        a.effect.composite = 'nada'; eq(a.effect.composite, 'add');
        let name; try { document.body.animate([], { composite: 'nada' }); } catch (e) { name = e.name; }
        eq(name, 'TypeError');
        "#,
    );
    let m = sh.animations.borrow();
    let css: Vec<&str> = m.values().next().unwrap().as_ref().unwrap().keyframes.iter().map(|k| k.2.as_str()).collect();
    assert_eq!(css, ["width:1px;animation-composition:add", "width:2px;animation-composition:accumulate", "width:3px"]);
}

/// `getTiming()`, `getComputedTiming()` y `updateTiming()`, con los textos de Chrome.
#[test]
fn los_tiempos_se_leen_y_se_validan_como_en_chrome() {
    let (mut w, _s) = window_with("<!DOCTYPE html><div id=a></div>", Default::default());
    check(
        &mut w,
        "var a = document.getElementById('a'), k = new KeyframeEffect(a, null, 100);
         eq(Object.getOwnPropertyNames(AnimationEffect.prototype).join(), 'getTiming,getComputedTiming,updateTiming,constructor');
         eq(Object.keys(k.getTiming()).join(), 'delay,direction,duration,easing,endDelay,fill,iterationStart,iterations');
         eq(Object.keys(k.getComputedTiming()).join(), 'delay,direction,duration,easing,endDelay,fill,iterationStart,iterations,activeDuration,currentIteration,endTime,localTime,progress');
         var message = function (f) { try { f(); return 'no'; } catch (e) { return e.name + ': ' + e.message; } };
         var update = function (o) { return message(function () { k.updateTiming(o); }); };
         var pre = \"TypeError: Failed to execute 'updateTiming' on 'AnimationEffect': \";
         eq(update({ duration: -1 }), pre + 'duration must be non-negative or auto');
         eq(update({ duration: '100' }), pre + 'duration must be non-negative or auto');
         eq(update({ iterations: -1 }), pre + 'iterationCount must be non-negative');
         eq(update({ easing: 'nope' }), pre + \"'nope' is not a valid value for easing\");
         eq(update({ delay: Infinity }), pre + \"Failed to read the 'delay' property from 'OptionalEffectTiming': The provided double value is non-finite.\");
         eq(update(5), pre + \"The provided value is not of type 'OptionalEffectTiming'.\");
         eq(message(function () { a.animate(null, { easing: 'steps(0)' }); }), \"TypeError: Failed to execute 'animate' on 'Element': 'steps(0)' is not a valid value for easing\");
         eq(message(function () { new KeyframeEffect(a, null, { fill: 'x' }); }), \"TypeError: Failed to construct 'KeyframeEffect': Failed to read the 'fill' property from 'EffectTiming': The provided value 'x' is not a valid enum value of type FillMode.\");
         eq(k.getTiming().duration, 100, 'un error no cambia nada');
         var shown = function (e) { k.updateTiming({ easing: e }); return k.getTiming().easing; };
         eq(['Ease-In', 'step-start', 'step-end', 'steps(2, end)', 'cubic-bezier(.1, 2, .3, 4)', 'linear(0, 0.5 25% 75%, 1)'].map(shown).join(' | '),
            'ease-in | steps(1, start) | steps(1) | steps(2) | cubic-bezier(0.1, 2, 0.3, 4) | linear(0 0%, 0.5 25%, 0.5 75%, 1 100%)');
         var half = a.animate(null, { duration: 100, easing: 'linear(0, 1 25%, 0)' }); half.pause(); half.currentTime = 25;
         eq(half.effect.getComputedTiming().progress, 1); half.currentTime = 62.5; eq(half.effect.getComputedTiming().progress, 0.5);
         var two = a.animate(null, { duration: 1000, iterations: 2 }); two.pause(); two.currentTime = 1500; eq(two.overallProgress, 0.75);
         eq(new Animation(k).overallProgress, null); eq(document.timeline.duration, null);
         var endless = a.animate(null, { duration: 10, iterations: Infinity }); eq(endless.overallProgress, 0);",
    );
}
