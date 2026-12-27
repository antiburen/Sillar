//! Lo que Typed OM pide a las primitivas se crea en Rust pieza a pieza: nada de ello puede caer en
//! una recoleccion a medio hacer.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;
use std::time::{Duration, Instant};

#[test]
fn las_piezas_sobreviven_a_recolectar_en_cada_reserva() {
    let (mut w, _s) = window_with("<!DOCTYPE html><div id=a></div>", Default::default());
    // La primera vez, sin estres: evaluar el guion no es lo que se mira aqui.
    check(&mut w, "var a = document.getElementById('a'), m = a.attributeStyleMap; CSS.px(1); m.size");
    w.runtime().set_gc_stress(true);
    check(
        &mut w,
        "var m = document.getElementById('a').attributeStyleMap, long = 'calc(' + Array(6).fill('min(1px, 2em)').join(' + ') + ')';
         var n = CSSNumericValue.parse(long); eq(n.values.length, 6); eq(String(n).split('min').length, 7);
         var u = CSSStyleValue.parse('--x', 'first var(--one, second var(--two, third) fourth) var(--three) last');
         eq(String(u), 'first var(--one, second var(--two, third) fourth) var(--three) last'); eq(u.length, 5);
         var t = CSSStyleValue.parse('transform', 'translate(1px, 2px) rotate(3deg) matrix(1, 0, 0, 1, 4, 5)');
         eq(String(t), 'translate(1px, 2px) rotate(3deg) matrix(1, 0, 0, 1, 4, 5)');
         m.set('width', CSS.px(3)); eq(String(m.get('width')), '3px');",
    );
}

/// En un worker estan las que Chrome le da (y funcionan), sin las de transformaciones, los mapas de
/// estilo ni nada de resaltados.
#[test]
fn en_un_worker_solo_las_que_chrome_le_da() {
    let script = "const has = n => typeof self[n] !== 'undefined';
        const given = 'CSSKeywordValue CSSMathClamp CSSMathInvert CSSMathMax CSSMathMin CSSMathNegate CSSMathProduct CSSMathSum CSSMathValue CSSNumericArray CSSNumericValue CSSSkewX CSSSkewY CSSStyleValue CSSUnitValue CSSUnparsedValue';
        const not = 'CSS CSSImageValue CSSMatrixComponent CSSPerspective CSSPositionValue CSSRotate CSSScale CSSSkew CSSTransformComponent CSSTransformValue CSSTranslate CSSVariableReferenceValue StylePropertyMap StylePropertyMapReadOnly Highlight HighlightRegistry';
        let out;
        try {
          const sum = new CSSUnitValue(1, 'px').add(CSSNumericValue.parse('2em'));
          out = [given.split(' ').filter(n => !has(n)).join(), not.split(' ').filter(has).join(), String(sum), String(new CSSKeywordValue('auto')),
            String(new CSSUnparsedValue(['a'])), String(new CSSSkewX(CSSNumericValue.parse('3deg'))), sum.values.length].join('|');
        } catch (e) { out = String(e); }
        fetch('/volcado', { method: 'POST', body: out });";
    let (mut w, sh) = window_with("<!DOCTYPE html>", WindowOptions { url: "https://example.test/".into(), ..Default::default() });
    js(&mut w, "new Worker('w.js');");
    let end = Instant::now() + Duration::from_secs(60);
    let mut served = 0;
    let got = 'wait: loop {
        w.run_tasks(1000);
        let requests: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow()[served..].to_vec();
        served += requests.len();
        for (id, r) in requests {
            if r.url.ends_with("/volcado") {
                break 'wait String::from_utf8(r.body.as_deref().unwrap_or_default().to_vec()).expect("texto");
            }
            let head = ResponseHead {
                url: r.url.clone(),
                status: 200,
                status_text: "OK".into(),
                headers: vec![("Content-Type".into(), "text/javascript".into())],
                response_type: "basic".into(),
                redirected: false,
            };
            w.fetch_response(id, &head);
            w.fetch_data(id, script.as_bytes());
            w.fetch_finished(id, true);
        }
        assert!(Instant::now() < end, "el hilo no responde; consola: {:?}", sh.console.borrow());
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(got, "||calc(1px + 2em)|auto|a|skewX(3deg)|2");
}
