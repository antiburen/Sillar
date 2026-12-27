//! Resource Timing desde los scripts: entradas de `fetch()` y `XMLHttpRequest` con los tiempos y
//! tamanos que da el navegador (anclados y acotados al reloj del documento), el bufer y los
//! observadores.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;

fn head(kind: &str) -> ResponseHead {
    ResponseHead {
        url: "https://example.test/a".into(),
        status: 200,
        status_text: "OK".into(),
        headers: vec![("Content-Type".into(), "text/plain".into())],
        response_type: kind.into(),
        redirected: false,
    }
}

fn timing(marks: [f64; 11], tao: bool) -> ResourceTiming {
    ResourceTiming {
        marks: marks.to_vec(),
        next_hop_protocol: if tao { "h2".into() } else { String::new() },
        from_cache: false,
        timing_allow_passed: tao,
        ..Default::default()
    }
}

/// Responde a `id` con sus tiempos, su cuerpo y su fin.
fn respond(w: &mut Window, id: RequestId, kind: &str, t: &ResourceTiming, end: f64) {
    w.resource_timing(id, t);
    w.fetch_response(id, &head(kind));
    w.fetch_data(id, b"hola");
    w.body_timing(id, &BodyTiming { response_end: end, transfer_size: 304, encoded_body_size: 4, decoded_body_size: 4 });
    w.fetch_finished(id, true);
}

#[test]
fn fetch_and_xhr_entries() {
    let (mut w, sh) = window();
    sh.now.set(100.0);
    js(
        &mut w,
        "fetch('https://example.test/a'); const x = new XMLHttpRequest(); x.open('GET', '/b'); x.send();
         fetch('https://otro.example/c', { mode: 'no-cors' }); fetch('/falla'); fetch('data:,hola'); 'ok'",
    );
    let reqs: Vec<RequestId> = sh.fetches.borrow().iter().map(|r| r.0).collect();
    assert_eq!(reqs.len(), 4, "data: no va a la red");
    sh.now.set(150.0);
    // Normal; el de XHR miente (tiempos enormes): se acotan a lo que ya paso.
    respond(&mut w, reqs[0], "basic", &timing([0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 5.0, 4.0, 6.0, 0.0, 10.0], true), 20.0);
    respond(&mut w, reqs[1], "basic", &timing([1e9; 11], true), 1e12);
    // Otro origen sin TAO (el navegador ya lo da opaco): opaca; y un error de red.
    respond(&mut w, reqs[2], "opaque", &timing([0.0; 11], false), 30.0);
    w.fetch_finished(reqs[3], false);
    w.run_tasks(10);
    let get = |w: &mut Window, i: usize, k: &str| js(w, &format!("String(performance.getEntriesByType('resource')[{i}].{k})"));
    assert_eq!(js(&mut w, "performance.getEntriesByType('resource').length"), "4");
    assert_eq!(js(&mut w, "PerformanceObserver.supportedEntryTypes.includes('resource')"), "true");
    // La primera: anclada en su inicio (100 ms).
    for (k, v) in [
        ("name", "https://example.test/a"),
        ("entryType", "resource"),
        ("initiatorType", "fetch"),
        ("startTime", "100"),
        ("redirectStart", "0"),
        ("fetchStart", "101"),
        ("domainLookupStart", "102"),
        ("connectEnd", "105"),
        ("secureConnectionStart", "104"),
        ("requestStart", "106"),
        ("responseStart", "110"),
        ("responseEnd", "120"),
        ("duration", "20"),
        ("nextHopProtocol", "h2"),
        ("transferSize", "304"),
        ("decodedBodySize", "4"),
        ("responseStatus", "200"),
    ] {
        assert_eq!(get(&mut w, 0, k), v, "{k}");
    }
    assert_eq!(js(&mut w, "JSON.stringify(performance.getEntriesByType('resource')[0].toJSON()).includes('\"requestStart\":106')"), "true");
    // La que mentia: nada despues de ahora (150) ni antes de su inicio.
    assert_eq!(get(&mut w, 1, "initiatorType"), "xmlhttprequest");
    for k in ["fetchStart", "responseStart", "responseEnd"] {
        assert_eq!(get(&mut w, 1, k), "150", "{k}");
    }
    // Opaca: solo inicio y fin; estado 0.
    for (k, v) in
        [("fetchStart", "100"), ("domainLookupStart", "0"), ("requestStart", "0"), ("responseStart", "0"), ("nextHopProtocol", ""), ("responseStatus", "0")]
    {
        assert_eq!(get(&mut w, 2, k), v, "{k}");
    }
    // Error de red: entrada opaca que acaba ahora.
    for (k, v) in [("fetchStart", "100"), ("responseEnd", "150"), ("transferSize", "0"), ("responseStatus", "0")] {
        assert_eq!(get(&mut w, 3, k), v, "{k}");
    }
    // Junto a las demas entradas, por su `startTime`.
    assert_eq!(
        js(&mut w, "performance.mark('m', { startTime: 125 }); performance.getEntries().map(e => e.entryType).join()"),
        "navigation,visibility-state,resource,resource,resource,resource,mark"
    );
}

#[test]
fn buffer_full_and_observers() {
    let (mut w, sh) = window();
    sh.now.set(10.0);
    js(
        &mut w,
        "window.seen = []; window.full = 0;
         new PerformanceObserver(l => seen.push(...l.getEntries().map(e => e.name))).observe({ type: 'resource' });
         performance.onresourcetimingbufferfull = () => { full++; if (full === 2) performance.setResourceTimingBufferSize(10); };
         performance.setResourceTimingBufferSize(2);
         for (let i = 0; i < 3; i++) fetch('https://example.test/' + i); 'ok'",
    );
    let reqs: Vec<RequestId> = sh.fetches.borrow().iter().map(|r| r.0).collect();
    for id in &reqs {
        respond(&mut w, *id, "basic", &timing([0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 2.0], true), 3.0);
    }
    w.run_tasks(10);
    // Sin sitio tras el aviso: la tercera se pierde del bufer, pero el observador la recibio.
    assert_eq!(js(&mut w, "full + ' ' + performance.getEntriesByType('resource').length + ' ' + seen.length"), "1 2 3");
    // Otra vez lleno: esta vez el aviso hace sitio y entra.
    js(&mut w, "fetch('https://example.test/3'); 'ok'");
    let id = sh.fetches.borrow().last().unwrap().0;
    respond(&mut w, id, "basic", &timing([0.0; 11], false), 1.0);
    w.run_tasks(10);
    assert_eq!(js(&mut w, "full + ' ' + performance.getEntriesByType('resource').length + ' ' + seen.length"), "2 3 4");
    assert_eq!(js(&mut w, "performance.clearResourceTimings(); performance.getEntriesByType('resource').length"), "0");
}

#[test]
fn long_tasks_and_observer_options() {
    let (mut w, sh) = window();
    js(
        &mut w,
        "window.seen = []; window.calls = [];
         new PerformanceObserver((list, obs, options) => { calls.push(String(options.droppedEntriesCount)); seen.push(...list.getEntries()); }).observe({ type: 'longtask' });
         window.marks = new PerformanceObserver(() => {}); marks.observe({ entryTypes: ['mark'] }); 'ok'",
    );
    // Cada lectura del reloj avanza 30 ms: una tarea que lo lee varias veces es larga.
    sh.step.set(30.0);
    js(&mut w, "performance.now(); performance.now(); performance.now(); 'ok'");
    sh.step.set(0.0);
    w.run_tasks(10);
    check(
        &mut w,
        r#"
        eq(seen.length, 1); eq(calls.join(), '0');
        const t = seen[0];
        eq(t.entryType + ' ' + t.name, 'longtask self'); assert(t.duration > 50 && Number.isInteger(t.duration));
        const a = t.attribution;
        assert(Object.isFrozen(a)); eq(a.length, 1);
        eq(JSON.stringify([a[0].name, a[0].entryType, a[0].containerType, a[0].containerSrc, a[0].duration]), '["unknown","taskattribution","window","",0]');
        eq(JSON.parse(JSON.stringify(t)).attribution.length, 1);
        // Solo para observadores, no en la linea de tiempo.
        eq(performance.getEntriesByType('longtask').length, 0);
        eq(marks.takeRecords().length, 0);
        const m = new PerformanceMark('sola', { startTime: 5, detail: { a: 1 } });
        eq(m.name + ' ' + m.startTime + ' ' + m.detail.a, 'sola 5 1'); assert(m instanceof PerformanceMark);
        eq(performance.getEntriesByName('sola').length, 0);
        throws(() => PerformanceMark('x'), 'TypeError'); throws(() => new PerformanceMark(), 'TypeError');
        throws(() => new PerformanceMark('x', 5), 'TypeError'); throws(() => performance.mark('x', 'y'), 'TypeError');
        throws(() => performance.mark('navigationStart'), 'SyntaxError');
        throws(() => new PerformanceObserver(), 'TypeError'); throws(() => new PerformanceObserver(1), 'TypeError');
        assert(Object.isFrozen(PerformanceObserver.supportedEntryTypes));
        eq(PerformanceObserver.supportedEntryTypes, PerformanceObserver.supportedEntryTypes);
        eq(performance.eventCounts.size, 36); eq(performance.eventCounts.get('click'), 0); eq(performance.interactionCount, 0);
        eq([...performance.eventCounts].length, 36);
        "#,
    );
}

/// Lo que dice `performance` de como llego el documento.
#[test]
fn navigation_kind_redirects_and_protocol() {
    for (kind, name) in [(0, "navigate"), (1, "reload"), (2, "back_forward")] {
        let mut navigation = NavigationTiming { kind, redirects: 2, ..Default::default() };
        navigation.response.next_hop_protocol = "h2".into();
        navigation.response.timing_allow_passed = true;
        navigation.response.marks = vec![0.0; 11];
        let (mut w, _) = window_with("<!DOCTYPE html>", WindowOptions { url: "https://example.test/".into(), navigation, ..Default::default() });
        let got = js(
            &mut w,
            "const n = performance.getEntriesByType('navigation')[0];
             [n.type, n.redirectCount, n.nextHopProtocol, performance.navigation.type, performance.navigation.redirectCount].join()",
        );
        assert_eq!(got, format!("{name},2,h2,{kind},2"));
    }
}

#[test]
fn server_timing_and_body_info() {
    let (mut w, sh) = window();
    js(&mut w, "fetch('https://example.test/a'); fetch('https://otro.example/c', { mode: 'no-cors' }); 'ok'");
    let reqs: Vec<RequestId> = sh.fetches.borrow().iter().map(|r| r.0).collect();
    let told = ResourceTiming {
        content_type: "application/json".into(),
        content_encoding: "br".into(),
        server_timing: "db;dur=53.5;desc=\"Base, de datos\", cache;desc=HIT".into(),
        ..timing([0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 0.0, 2.0], true)
    };
    respond(&mut w, reqs[0], "basic", &told, 3.0);
    respond(&mut w, reqs[1], "opaque", &timing([0.0; 11], false), 3.0);
    w.run_tasks(10);
    check(
        &mut w,
        r#"
        const [e, opaque] = performance.getEntriesByType('resource');
        eq(e.contentType, 'application/json'); eq(e.contentEncoding, 'br');
        const t = e.serverTiming;
        assert(t === e.serverTiming && Object.isFrozen(t)); eq(t.length, 2);
        assert(t[0] instanceof PerformanceServerTiming);
        eq(JSON.stringify(t), '[{"name":"db","duration":53.5,"description":"Base, de datos"},{"name":"cache","duration":0,"description":"HIT"}]');
        eq(JSON.parse(JSON.stringify(e)).serverTiming.length, 2);
        eq(Object.keys(e.toJSON()).slice(8, 11).join(), 'renderBlockingStatus,contentType,contentEncoding');
        eq(opaque.contentType, ''); eq(opaque.contentEncoding, ''); eq(opaque.serverTiming.length, 0);
        throws(() => new PerformanceServerTiming(), 'TypeError');
        "#,
    );
}

#[test]
fn legacy_timing_and_navigation_are_interfaces() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const t = performance.timing, n = performance.navigation;
        assert(t instanceof PerformanceTiming && t === performance.timing);
        assert(n instanceof PerformanceNavigation && n === performance.navigation);
        eq(String(t), '[object PerformanceTiming]');
        assert(t.fetchStart >= t.navigationStart && t.loadEventEnd >= t.navigationStart);
        eq(Object.keys(PerformanceTiming.prototype).length, 22); eq(Object.getOwnPropertyNames(t).length, 0);
        eq(t.toJSON().navigationStart, t.navigationStart); eq(Object.keys(t.toJSON()).length, 21);
        eq(JSON.stringify(n), '{"type":0,"redirectCount":0}');
        const all = performance.toJSON();
        eq(Object.keys(all).join(), 'timeOrigin,timing,navigation');
        assert(all.timing === t && all.navigation === n);
        throws(() => new PerformanceTiming(), 'TypeError');
        "#,
    );
}

#[test]
fn cada_instante_de_la_carga_se_anota_cuando_pasa() {
    // Como Chrome, Firefox y Ladybird: 0 hasta que pasa; `loadEventEnd` y `duration`, tambien
    // dentro del propio `load`.
    let shared = std::rc::Rc::new(Shared::default());
    shared.now.set(10.0);
    let html = "<!DOCTYPE html><script>
        window.r = [];
        const t = () => { const e = performance.getEntriesByType('navigation')[0];
            return [e.domInteractive, e.domContentLoadedEventStart, e.domContentLoadedEventEnd, e.domComplete, e.loadEventStart, e.loadEventEnd, e.duration].map(x => x > 0 ? 1 : 0).join(''); };
        document.addEventListener('readystatechange', () => r.push(document.readyState + ':' + t()));
        document.addEventListener('DOMContentLoaded', () => r.push('dcl:' + t()));
        addEventListener('load', () => r.push('load:' + t()));
        addEventListener('pageshow', () => r.push('show:' + t()));
        </script>";
    let (mut w, sh) = window_with_shared(html, WindowOptions { url: "https://example.test/".into(), ..Default::default() }, shared);
    sh.now.set(30.0);
    w.fire_load();
    assert_eq!(js(&mut w, "r.join(' ')"), "interactive:1000000 dcl:1100000 complete:1111000 load:1111100 show:1111111");
    assert_eq!(
        js(&mut w, "const p = performance.timing; [p.domInteractive < p.domComplete, p.domContentLoadedEventEnd < p.loadEventStart, p.domLoading > 0].join()"),
        "true,true,true"
    );
}

#[test]
fn el_documento_en_blanco_de_un_marco_ya_esta_cargado() {
    let (mut w, sh) = window_with("<!DOCTYPE html><body>", WindowOptions { url: "https://example.test/".into(), ..Default::default() });
    sh.now.set(20.0);
    let got = js(
        &mut w,
        "const f = document.body.appendChild(document.createElement('iframe'));
         const p = f.contentWindow.performance, t = p.timing, e = p.getEntriesByType('navigation')[0];
         [t.domInteractive, t.domContentLoadedEventEnd, t.domComplete, t.loadEventEnd, e.domComplete, e.loadEventEnd].map(x => x > 0).join()",
    );
    assert_eq!(got, "true,true,true,true,true,true");
}

#[test]
fn last_modified_es_la_de_la_cabecera_o_la_de_ahora() {
    let (mut w, _) = window();
    assert_eq!(js(&mut w, r"String(/^\d\d\/\d\d\/\d{4} \d\d:\d\d:\d\d$/.test(document.lastModified))"), "true");
    w.set_last_modified("Sun, 06 Nov 1994 08:49:37 GMT");
    assert_eq!(js(&mut w, "document.lastModified"), "11/06/1994 08:49:37");
    // En la hora local del usuario.
    w.set_timezone(&[(0, 3_600)], "");
    assert_eq!(js(&mut w, "document.lastModified"), "11/06/1994 09:49:37");
}

#[test]
fn el_documento_en_blanco_de_un_marco_tambien_da_last_modified() {
    let (mut w, _) = window_with("<!DOCTYPE html><body>", WindowOptions { url: "https://example.test/".into(), ..Default::default() });
    let got = js(
        &mut w,
        r"const f = document.body.appendChild(document.createElement('iframe'));
          String(/^\d\d\/\d\d\/\d{4} \d\d:\d\d:\d\d$/.test(f.contentDocument.lastModified))",
    );
    assert_eq!(got, "true");
}

#[test]
fn los_modulos_tambien_tienen_su_entrada_de_recurso() {
    // Como Chrome, Firefox y Ladybird: el `<script type=module>` y lo que importa.
    let html = "<!DOCTYPE html><script type=module src='https://example.test/m.js'></script>";
    let (mut w, sh) = window_with(html, WindowOptions { url: "https://example.test/".into(), ..Default::default() });
    let mut served = 0;
    for _ in 0..3 {
        let reqs: Vec<(RequestId, String)> = sh.fetches.borrow()[served..].iter().map(|r| (r.0, r.1.url.clone())).collect();
        served += reqs.len();
        for (id, url) in reqs {
            let mut h = head("basic");
            h.headers = vec![("Content-Type".into(), "text/javascript".into())];
            h.url = url.clone();
            w.fetch_response(id, &h);
            w.fetch_data(id, if url.ends_with("m.js") { b"import './dep.js';" } else { b"export {};" });
            w.fetch_finished(id, true);
            w.run_tasks(10);
        }
    }
    assert_eq!(served, 2);
    assert_eq!(js(&mut w, "performance.getEntriesByType('resource').map(e => e.name.slice(21) + ':' + e.initiatorType).join()"), "m.js:script,dep.js:script");
}

#[test]
fn el_documento_en_blanco_de_un_marco_tiene_su_propio_origen_de_tiempos() {
    // Como Chrome, Firefox y Ladybird: empieza al crearse el marco.
    let (mut w, sh) = window_with("<!DOCTYPE html><body>", WindowOptions { url: "https://example.test/".into(), ..Default::default() });
    sh.now.set(500.0);
    let got = js(
        &mut w,
        "const f = document.body.appendChild(document.createElement('iframe')), v = f.contentWindow;
         const d = v.performance.timeOrigin - performance.timeOrigin;
         [Math.round(d), Math.round(v.performance.now()), Math.round(new v.Event('x').timeStamp),
          v.performance.timing.navigationStart - performance.timing.navigationStart].join()",
    );
    assert_eq!(got, "500,0,0,500");
    sh.now.set(530.0);
    assert_eq!(js(&mut w, "Math.round(v.performance.now()) + ' ' + Math.round(performance.now())"), "30 530");
}
