//! Conductas que fijan las normas web, cada una con su regresion.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::ResponseHead;

#[test]
fn enlace_sin_url_analizable() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        for (const tag of ['a', 'area']) {
            const e = document.createElement(tag);
            eq(e.protocol, ':', tag + ' sin href'); eq(e.host, ''); eq(e.origin, ''); eq(e.href, '');
            e.href = 'http://[';
            eq(e.protocol, ':', tag + ' con href no valido'); eq(e.href, 'http://['); eq(e.pathname, '');
            e.href = 'https://example.test/a';
            eq(e.protocol, 'https:');
        }
        "#,
    );
}

#[test]
fn url_no_valida_lanza_lo_que_dice_la_norma() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        // `Location.href`: DOMException `SyntaxError`, como `assign` y `replace`.
        for (const set of [() => { location.href = 'http://['; }, () => { window.location = 'http://['; }]) {
            let e = null;
            try { set(); } catch (x) { e = x; }
            assert(e instanceof DOMException, 'location: ' + e);
            eq(e.name, 'SyntaxError');
        }
        // `sendBeacon`: un TypeError de JS, no un DOMException con ese nombre.
        let e = null;
        try { navigator.sendBeacon('http://['); } catch (x) { e = x; }
        assert(e instanceof TypeError, 'sendBeacon: ' + e);
        eq(e.constructor, TypeError);
        "#,
    );
}

#[test]
fn reflejo_de_atributos() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const el = t => document.createElement(t);
        // Enumerados limitados a los valores conocidos.
        for (const t of ['a', 'area', 'img', 'iframe', 'link', 'script']) {
            const e = el(t);
            eq(e.referrerPolicy, '', t);
            e.referrerPolicy = 'No-Referrer'; eq(e.referrerPolicy, 'no-referrer', t); eq(e.getAttribute('referrerpolicy'), 'No-Referrer');
            e.referrerPolicy = 'siempre'; eq(e.referrerPolicy, '', t);
        }
        const l = el('link'); l.as = 'SCRIPT'; eq(l.as, 'script'); l.as = 'nada'; eq(l.as, '');
        const ar = el('area'); ar.hreflang = 'es'; ar.type = 'text/html'; eq(ar.getAttribute('hreflang') + ar.getAttribute('type'), 'estext/html');
        const i = el('input'); eq(i.switch, false); i.switch = true; assert(i.hasAttribute('switch'));
        // `[LegacyNullToEmptyString]` y `DOMString?`.
        const b = el('body'); b.bgColor = null; eq(b.getAttribute('bgcolor'), '');
        const f = el('iframe'); f.marginWidth = null; eq(f.getAttribute('marginwidth'), '');
        const img = el('img'); img.crossOrigin = 'anonymous'; img.crossOrigin = undefined; eq(img.hasAttribute('crossorigin'), false);
        // Numeros: rango de `unsigned long` y serializacion de `double` como en JS.
        img.width = 3000000000; eq(img.getAttribute('width'), '0');
        const td = el('td'); td.colSpan = 0; eq(td.getAttribute('colspan'), '0'); eq(td.colSpan, 1);
        const p = el('progress'); p.max = 1e25; eq(p.getAttribute('max'), '1e+25'); p.value = 1e-10; eq(p.getAttribute('value'), '1e-10');
        p.setAttribute('max', '1.8e308'); eq(p.max, 1);
        "#,
    );
}

#[test]
fn subtle_copia_vacia_de_un_buffer_separado() {
    let (mut w, _) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const hex = b => Array.from(new Uint8Array(b).slice(0, 4), x => x.toString(16).padStart(2, '0')).join('');
        // El `getter` del algoritmo transfiere los datos entre la conversion y la copia.
        const data = new Uint8Array([1, 2, 3]);
        const alg = { get name() { data.buffer.transfer(); return 'SHA-256'; } };
        crypto.subtle.digest(alg, data).then(h => log.push('durante:' + hex(h)), e => log.push(e.name));
        const gone = new ArrayBuffer(3);
        gone.transfer();
        crypto.subtle.digest('SHA-256', gone).then(h => log.push('antes:' + hex(h)), e => log.push(e.name));
        crypto.subtle.digest('SHA-256', 'abc').catch(e => log.push(e.name));
        "#,
    );
    // SHA-256 de la cadena vacia: e3b0c442...
    for _ in 0..1000 {
        w.run_tasks(100);
        if js(&mut w, "log.length") == "3" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(js(&mut w, "log.sort().join()"), "TypeError,antes:e3b0c442,durante:e3b0c442");
}

#[test]
fn tipos_mime_analizados_y_serializados() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        for (const u of ['data:TEXT/Html;CHARSET=GBK;x=(,a', 'data:;x=y,a', 'data:text/plain; base64,YQ==#frag', 'data:nada,a'])
            fetch(u).then(r => r.blob()).then(b => log.push(b.type + ':' + b.size));
        fetch('/dos').then(r => r.blob()).then(b => log.push('dos:' + b.type));
        const x = new XMLHttpRequest(); x.open('GET', '/x'); x.responseType = 'blob';
        x.onload = () => log.push('xhr:' + x.response.type);
        x.send();
        const y = new XMLHttpRequest(); y.open('GET', '/y'); y.overrideMimeType('no es un tipo'); y.responseType = 'blob';
        y.onload = () => { log.push('mal:' + y.response.type); try { y.overrideMimeType('text/plain'); } catch (e) { log.push(e.name); } };
        y.send();
        // `overrideMimeType` sin `charset` no quita el de la respuesta.
        const z = new XMLHttpRequest(); z.open('GET', '/z'); z.overrideMimeType('text/plain'); z.onload = () => log.push('z:' + z.responseText); z.send();
        "#,
    );
    let reqs = sh.fetches.borrow().clone();
    for (id, r) in reqs.iter().filter(|r| r.1.url.starts_with("https:")) {
        let types: &[&str] = match r.url.rsplit('/').next() {
            Some("dos") => &["text/plain;charset=gbk", "text/plain;a=\"b c\""],
            Some("z") => &["text/html;charset=windows-1252"],
            _ => &[],
        };
        let head = ResponseHead {
            url: r.url.clone(),
            status: 200,
            status_text: "OK".into(),
            headers: types.iter().map(|t| ("content-type".to_string(), t.to_string())).collect(),
            response_type: "basic".into(),
            redirected: false,
        };
        w.fetch_response(*id, &head);
        w.fetch_data(*id, b"\x80");
        w.fetch_finished(*id, true);
    }
    for _ in 0..10 {
        w.run_tasks(100);
    }
    let want = [
        "InvalidStateError",
        "dos:text/plain;a=\"b c\";charset=gbk",
        "mal:application/octet-stream",
        "text/html;charset=GBK;x=\"(\":1",
        "text/plain:1",
        "text/plain;charset=US-ASCII:1",
        "text/plain;x=y:1",
        "xhr:text/xml",
        "z:\u{20ac}",
    ];
    assert_eq!(js(&mut w, "log.sort().join('|')"), want.join("|"));
}

#[test]
fn cabeceras_prohibidas_por_su_valor() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        const h = { 'X-HTTP-Method-Override': 'TRACE', 'x-http-method': 'GET, track ', 'X-Method-Override': 'connect' };
        fetch('/a', { headers: h });
        fetch('/b', { headers: { 'X-HTTP-Method-Override': 'PUT', 'x-method-override': '",TRACE"' } });
        const x = new XMLHttpRequest(); x.open('GET', '/c'); for (const k in h) x.setRequestHeader(k, h[k]); x.send();
        "#,
    );
    w.run_tasks(10);
    let sent: Vec<Vec<String>> =
        sh.fetches.borrow().iter().map(|r| r.1.headers.iter().map(|h| h.0.clone()).filter(|n| n.starts_with("x-")).collect()).collect();
    assert_eq!(sent.len(), 3, "{sent:?}");
    assert!(sent[0].is_empty() && sent[2].is_empty(), "{sent:?}");
    assert_eq!(sent[1], ["x-http-method-override", "x-method-override"]);
}

#[test]
fn inner_text_y_outer_text_escritos() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const d = document.createElement('div');
        d.innerText = 'a\rb\r\nc\nd\r\r'; eq(d.innerHTML, 'a<br>b<br>c<br>d<br><br>');
        // `outerText`: los saltos son `<br>` y los textos vecinos se juntan, sin normalizar el resto.
        const put = v => {
            d.replaceChildren('1', '2', document.createElement('i'), '3', '4');
            d.querySelector('i').outerText = v;
            return Array.from(d.childNodes, n => n.nodeName === '#text' ? n.data : n.nodeName).join('|');
        };
        eq(put('x'), '1|2x3|4');
        eq(put(''), '1|23|4');
        eq(put(null), '1|23|4');
        eq(put('x\ry'), '1|2x|BR|y3|4');
        eq(put('\n'), '1|2|BR|3|4');
        throws(() => { document.createElement('p').outerText = 'x'; }, 'NoModificationAllowedError');
        "#,
    );
}
