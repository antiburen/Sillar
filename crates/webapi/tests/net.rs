//! Fase 6: red y datos.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;

fn respond(w: &mut Window, id: RequestId, status: u16, ct: &str, body: &[u8]) {
    let head = ResponseHead {
        url: "https://example.test/api".into(),
        status,
        status_text: "OK".into(),
        headers: vec![("Content-Type".into(), ct.into()), ("X-Uno".into(), "1".into())],
        response_type: "basic".into(),
        redirected: false,
    };
    w.fetch_response(id, &head);
    let (a, b) = body.split_at(body.len() / 2);
    w.fetch_data(id, a);
    w.fetch_data(id, b);
    w.fetch_finished(id, true);
}

#[test]
fn fetch_y_respuestas() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        fetch('api?x=1', { method: 'post', body: JSON.stringify({ a: 1 }), headers: { 'X-Mio': 'v', 'Cookie': 'robada' } })
          .then(r => { log.push(r.status + ':' + r.ok + ':' + r.headers.get('x-uno') + ':' + r.url); return r.json(); })
          .then(j => log.push('json:' + j.k));
        fetch('https://example.test/stream').then(async r => { const rd = r.body.getReader(); let n = 0; for (;;) { const x = await rd.read(); if (x.done) break; n += x.value.length; } log.push('stream:' + n); });
        const ac = new AbortController(); fetch('/lento', { signal: ac.signal }).catch(e => log.push('abort:' + e.name)); ac.abort();
        fetch('data:text/plain;base64,aG9sYQ==').then(r => r.text()).then(t => log.push('data:' + t));
        fetch('ftp://x/').catch(e => log.push('ftp:' + e.name));
        fetch('/falla').catch(e => log.push('red:' + e.message));
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    assert_eq!(reqs.len(), 4);
    let (id0, r0) = &reqs[0];
    assert_eq!(r0.url, "https://example.test/dir/api?x=1");
    assert_eq!(r0.method, "POST");
    assert!(r0.headers.iter().any(|h| h.0 == "x-mio"));
    assert!(!r0.headers.iter().any(|h| h.0 == "cookie"), "cabecera prohibida descartada");
    assert_eq!(r0.body.as_deref(), Some(&b"{\"a\":1}"[..]));
    assert_eq!(sh.aborted.borrow().as_slice(), [reqs[2].0]);
    respond(&mut w, *id0, 200, "application/json", b"{\"k\":7}");
    respond(&mut w, reqs[1].0, 200, "text/plain", &[b'z'; 1000]);
    w.fetch_finished(reqs[3].0, false);
    w.run_tasks(10);
    js(&mut w, "1");
    let log = js(&mut w, "log.sort().join('|')");
    assert_eq!(log, "200:true:1:https://example.test/api|abort:AbortError|data:hola|ftp:TypeError|json:7|red:Failed to fetch|stream:1000");
}

#[test]
fn request_response_headers() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const h = new Headers({ 'B': '2', 'a': ' 1 ' }); h.append('a', 'x'); eq(h.get('A'), '1, x'); eq([...h.keys()].join(), 'a,b');
        h.set('c', '3'); h.delete('b'); assert(!h.has('b')); throws(() => h.append('mal nombre', 'v'), 'TypeError');
        const r = new Request('/x', { method: 'put', body: 'abc', headers: h }); eq(r.method, 'PUT'); eq(r.url, 'https://example.test/x'); eq(r.headers.get('c'), '3');
        throws(() => new Request('/x', { method: 'TRACE' }), 'TypeError');
        throws(() => new Request('/x', { body: 'b' }), 'TypeError');
        const res = new Response('{"v":2}', { status: 201, headers: { 'content-type': 'application/json' } });
        eq(res.status, 201); eq(res.ok, true); eq(res.headers.get('content-type'), 'application/json');
        throws(() => new Response('', { status: 99 }), 'RangeError');
        throws(() => Response.error().headers.set('a', 'b'), 'TypeError');
        eq(Response.redirect('/a', 301).headers.get('location'), 'https://example.test/a');
        window.p = Promise.all([res.clone().json(), res.text(), Response.json({ q: 1 }).json(), new Blob(['xy'], { type: 'Text/Plain' }).text()]).then(v => window.res = v[0].v + v[1] + v[2].q + v[3]);
        "#,
    );
    js(&mut w, "1");
    assert_eq!(js(&mut w, "res"), "2{\"v\":2}1xy");
}

/// Construir sobre un `Request` con cuerpo se lo lleva (copiar no), y con algo en `init` el
/// referente y su politica vuelven a los de quien construye.
#[test]
fn request_built_on_another() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const a = new Request('/a', { method: 'post', body: 'hola', referrer: 'https://example.test/de', referrerPolicy: 'origin' });
        const igual = new Request(a.clone());
        eq(igual.referrer, 'https://example.test/de'); eq(igual.referrerPolicy, 'origin'); eq(a.bodyUsed, false);
        const otra = new Request(a.clone(), {});
        eq(otra.referrerPolicy, 'origin');
        const cambiada = new Request(a, { cache: 'no-store' });
        eq(cambiada.referrer, 'about:client'); eq(cambiada.referrerPolicy, '');
        eq(a.bodyUsed, true); throws(() => new Request(a), 'TypeError');
        const b = new Request('/b', { method: 'post', body: 'b' });
        throws(() => new Request(b, { method: 'get' }), 'TypeError'); eq(b.bodyUsed, false);
        new Request(b, { body: 'otro' }); eq(b.bodyUsed, false);
        new Request(a, { body: 'nuevo' });
        const c = new Request('/c'); new Request(c); eq(c.bodyUsed, false);
        window.p = cambiada.text().then(t => window.res = t);
        "#,
    );
    js(&mut w, "1");
    assert_eq!(js(&mut w, "res"), "hola");
}

/// `referrerPolicy` es una enumeracion: otro valor es `TypeError`, y `fetch` no pide nada.
#[test]
fn an_unknown_referrer_policy_is_a_type_error() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        const validas = ['', 'no-referrer', 'no-referrer-when-downgrade', 'origin', 'origin-when-cross-origin', 'same-origin',
            'strict-origin', 'strict-origin-when-cross-origin', 'unsafe-url'];
        for (const p of validas) eq(new Request('/a', { referrerPolicy: p }).referrerPolicy, p);
        for (const p of ['never', 'always', 'Origin']) throws(() => new Request('/a', { referrerPolicy: p }), 'TypeError');
        window.res = '';
        fetch('/a', { referrerPolicy: 'never' }).catch(e => window.res = e.name);
        "#,
    );
    js(&mut w, "1");
    assert_eq!(js(&mut w, "res"), "TypeError");
    assert!(sh.fetches.borrow().is_empty());
}

#[test]
fn xhr() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const x = new XMLHttpRequest(); window.x = x;
        x.onreadystatechange = () => log.push('rs' + x.readyState);
        x.onload = () => log.push('load:' + x.status + ':' + x.responseText + ':' + x.getResponseHeader('x-uno'));
        x.onloadend = () => log.push('end');
        x.open('GET', '/datos'); x.setRequestHeader('X-A', '1'); x.send();
        try { const s = new XMLHttpRequest(); s.open('GET', '/', false); s.send(); } catch (e) { log.push(e.name); }
        const j = new XMLHttpRequest(); j.responseType = 'json'; j.onload = () => log.push('json:' + j.response.n); j.open('GET', 'data:application/json,%7B%22n%22%3A5%7D'); j.send();
        "#,
    );
    let id = sh.fetches.borrow()[0].0;
    respond(&mut w, id, 200, "text/plain", b"hola mundo");
    w.run_tasks(10);
    let log = js(&mut w, "log.join('|')");
    assert_eq!(log, "rs1|NetworkError|rs2|rs3|rs3|rs4|load:200:hola mundo:1|end|json:5");
}

#[test]
fn xhr_open_avisa_al_abrirse_y_un_blob_solo_se_lee_con_get() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        let n = 0; const x = new XMLHttpRequest(); x.onreadystatechange = () => n++;
        x.open('GET', '/a'); x.open('POST', '/b'); eq(n, 1);
        const u = URL.createObjectURL(new Blob(['hi']));
        const y = new XMLHttpRequest(); y.open('POST', u); y.onload = () => window.got = 'load'; y.onerror = () => window.got = 'error'; y.send();
        "#,
    );
    w.run_tasks(10);
    assert_eq!(js(&mut w, "got"), "error");
}

#[test]
fn datos() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const u = new URL('../a/b?c=1#d', 'https://h.test/x/y'); eq(u.href, 'https://h.test/a/b?c=1#d'); eq(u.searchParams.get('c'), '1');
        u.searchParams.append('e', 'f g'); eq(u.search, '?c=1&e=f+g'); u.search = '?z=9'; eq(u.searchParams.get('z'), '9');
        throws(() => new URL('nada'), 'TypeError'); eq(URL.canParse('https://ok'), true); eq(URL.parse('mal'), null);
        const sp = new URLSearchParams({ b: '2', a: '1' }); sp.sort(); eq(sp.toString(), 'a=1&b=2'); eq([...sp].length, 2); eq(sp.size, 2);
        eq(new URLSearchParams([['x', '1'], ['x', '2']]).getAll('x').join(), '1,2');
        const b = new Blob(['ab', new Uint8Array([99]), new Blob(['d'])]); eq(b.size, 4); eq(b.slice(1, -1).size, 2);
        const f = new File(['x'], 'n.txt', { type: 'text/plain', lastModified: 5 }); eq(f.name, 'n.txt'); eq(f.lastModified, 5); assert(f instanceof Blob);
        const fd = new FormData(); fd.append('a', '1'); fd.append('f', f); fd.set('a', '2'); eq(fd.get('a'), '2'); eq(fd.get('f').name, 'n.txt'); eq([...fd.keys()].join(), 'a,f');
        const te = new TextEncoder(); const bytes = te.encode('ñ€'); eq(bytes.length, 5); eq(new TextDecoder().decode(bytes), 'ñ€');
        const dst = new Uint8Array(3); const r = te.encodeInto('añb', dst); eq(r.read, 2); eq(r.written, 3);
        throws(() => new TextDecoder('utf-8', { fatal: true }).decode(new Uint8Array([0xff])), 'TypeError');
        eq(new TextDecoder('windows-1252').decode(new Uint8Array([0x80])), '€'); eq(new TextDecoder('latin1').encoding, 'windows-1252');
        eq(new TextDecoder(' \t\n\f\rutf8 ').encoding, 'utf-8');
        for (const bad of ['\vutf-8', 'utf-8\v', '\u00a0utf-8', 'utf-8\u3000', '\u0085utf-8']) throws(() => new TextDecoder(bad), 'RangeError');
        const td = new TextDecoder(); eq(td.decode(new Uint8Array([0xe2, 0x82]), { stream: true }) + td.decode(new Uint8Array([0xac])), '€');
        const ou = URL.createObjectURL(b); assert(ou.startsWith('blob:https://example.test/'));
        const fr = new FileReader(); fr.onload = () => window.fr = fr.result; fr.readAsDataURL(new Blob(['hi'], { type: 'text/plain' }));
        const rs = new ReadableStream({ start(c) { c.enqueue(1); c.enqueue(2); c.close(); } });
        window.rsOut = []; (async () => { for await (const v of rs) rsOut.push(v); })();
        "#,
    );
    w.run_tasks(10);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "fr + ' ' + rsOut.join()"), "data:text/plain;base64,aGk= 1,2");
}

#[test]
fn almacenamiento_y_cookies() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        localStorage.setItem('a', '1'); eq(localStorage.getItem('a'), '1'); eq(localStorage.a, '1'); localStorage.b = 2; eq(localStorage.length, 2);
        eq(localStorage.key(0), 'a'); delete localStorage.a; eq(localStorage.getItem('a'), null); sessionStorage.x = 'y'; eq(sessionStorage.x, 'y');
        throws(() => localStorage.setItem('big', 'x'.repeat(10000)), 'QuotaExceededError');
        eq(Object.keys(localStorage).join(), 'b');
        // Una clave con el nombre de un metodo no lo tapa (asi lo dejan algunos scripts de prensa).
        sessionStorage.getItem = 'x'; sessionStorage.setItem('key', 'k'); eq(typeof sessionStorage.getItem, 'function');
        eq(sessionStorage.getItem('getItem'), 'x'); eq(typeof sessionStorage.key, 'function'); eq(sessionStorage.getItem('key'), 'k');
        sessionStorage.clear();
        document.cookie = 'k=v; Path=/'; document.cookie = 'z=1'; eq(document.cookie, 'k=v; z=1');
        document.cookie = 'mal=\u0001';
        "#,
    );
    assert_eq!(sh.cookies.borrow().len(), 2);
    assert_eq!(sh.local.borrow().get("b").map(String::as_str), Some("2"));
}

#[test]
fn origen_opaco_sin_almacenamiento() {
    let (mut w, _) = window_with("<p>x</p>", WindowOptions { url: "data:text/html,x".into(), ..Default::default() });
    check(&mut w, "throws(() => localStorage, 'SecurityError'); throws(() => document.cookie, 'SecurityError');");
}

#[test]
fn flujos_de_escritura_y_transformacion() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        throws(() => new WritableStream({ type: 'bytes' }), 'RangeError'); throws(() => new TransformStream({ readableType: 'x' }), 'RangeError');
        eq(Object.prototype.toString.call(new TransformStream()), '[object TransformStream]'); eq(new TextDecoderStream('latin1').encoding, 'windows-1252');
        window.log = [];
        const got = []; const ws = new WritableStream({ write(c) { got.push(c); }, close() { log.push('cerrado:' + got.join('')); } });
        const wr = ws.getWriter(); assert(ws.locked); throws(() => ws.getWriter(), 'TypeError'); wr.write('a'); wr.write('b'); wr.close();
        const up = new TransformStream({ transform(c, ctl) { ctl.enqueue(c.toUpperCase()); }, flush(ctl) { ctl.enqueue('!'); } });
        const src = new ReadableStream({ start(c) { c.enqueue('x'); c.enqueue('y'); c.close(); } });
        (async () => { let s = ''; for await (const v of src.pipeThrough(up)) s += v; log.push('mayus:' + s); })();
        const bad = new WritableStream({ write() { throw new Error('no'); } });
        new ReadableStream({ start(c) { c.enqueue(1); } }).pipeTo(bad).catch(e => log.push('error:' + e.message));
        const [t1, t2] = new ReadableStream({ start(c) { c.enqueue(1); c.enqueue(2); c.close(); } }).tee();
        (async () => { let a = 0, b = 0; for await (const v of t1) a += v; for await (const v of t2) b += v; log.push('tee:' + a + ',' + b); })();
        const bytes = new ReadableStream({ start(c) { c.enqueue('añ'); c.enqueue('\ud83d'); c.enqueue('\ude00'); c.close(); } }).pipeThrough(new TextEncoderStream());
        (async () => { let n = 0; for await (const v of bytes) n += v.length; log.push('bytes:' + n); })();
        fetch('trozos').then(async r => { const rd = r.body.pipeThrough(new TextDecoderStream()).getReader(); let s = ''; for (;;) { const { done, value } = await rd.read(); if (done) break; s += value; } log.push('texto:' + s); });
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    // El euro queda partido entre los dos trozos.
    respond(&mut w, reqs[0].0, 200, "text/plain", "a€b".as_bytes());
    w.run_tasks(10);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "log.sort().join('|')"), "bytes:7|cerrado:ab|error:no|mayus:XY!|tee:3,3|texto:a€b");
}

#[test]
fn clonar_una_respuesta_que_aun_llega() {
    // Muchas bibliotecas (Apollo, medidores de rendimiento) clonan la respuesta en cuanto
    // llega la cabecera y leen las dos copias.
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        fetch('api').then(r => { const c = r.clone(); const d = c.clone();
          c.json().then(j => log.push('copia:' + j.k)); r.text().then(t => log.push('original:' + t)); d.arrayBuffer().then(b => log.push('otra:' + b.byteLength)); });
        const ac = new AbortController();
        fetch('lento', { signal: ac.signal }).then(r => { const c = r.clone(); window.ac = ac; c.text().catch(e => log.push('abortada:' + e.name)); });
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    let head = ResponseHead {
        url: "https://example.test/api".into(),
        status: 200,
        status_text: "OK".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        response_type: "basic".into(),
        redirected: false,
    };
    w.fetch_response(reqs[0].0, &head);
    w.fetch_response(reqs[1].0, &head);
    w.run_tasks(10);
    w.fetch_data(reqs[0].0, b"{\"k\":");
    js(&mut w, "ac.abort(); 1");
    w.fetch_data(reqs[0].0, b"7}");
    w.fetch_finished(reqs[0].0, true);
    w.run_tasks(10);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "log.sort().join('|')"), "abortada:AbortError|copia:7|original:{\"k\":7}|otra:7");
}

/// Mirar `body` no gasta el cuerpo: YouTube comprueba `r.body && r.body.getReader` y luego clona la
/// respuesta para leer el primer trozo y despues la lee por un lector. Antes `clone()` lanzaba
/// "body is already used" y la pagina del video salia como "Conectate a Internet".
#[test]
fn the_response_of_an_xhr_is_the_same_object_every_time() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.xs = ['arraybuffer', 'blob', 'json'].map(type => {
            const x = new XMLHttpRequest(); x.responseType = type; x.open('GET', '/' + type); x.send(); return x;
        });
        "#,
    );
    let ids: Vec<RequestId> = sh.fetches.borrow().iter().map(|f| f.0).collect();
    for id in ids {
        respond(&mut w, id, 200, "text/plain", b"[1,2,3]");
    }
    w.run_tasks(10);
    check(
        &mut w,
        r#"
        const [a, b, j] = xs;
        for (const x of xs) assert(x.response === x.response, x.responseType);
        eq(new TextDecoder().decode(a.response), '[1,2,3]'); eq(b.response.size, 7); eq(j.response.join(), '1,2,3');
        window.first = a.response;
        a.open('GET', '/again'); eq(a.response, null); a.send();
        "#,
    );
    let id = sh.fetches.borrow().last().map(|f| f.0).unwrap();
    respond(&mut w, id, 200, "text/plain", b"xy");
    w.run_tasks(10);
    check(&mut w, "const a = xs[0]; assert(a.response !== first); eq(new TextDecoder().decode(a.response), 'xy'); eq(first.byteLength, 7);");
}

#[test]
fn a_body_read_whole_while_it_arrives_is_not_kept_twice() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.out = {};
        const size = b => b.byteLength + ':' + new Uint8Array(b.buffer || b).reduce((s, v) => s + v, 0);
        for (const how of ['arrayBuffer', 'bytes']) {
            fetch('/' + how).then(r => {
                const copy = r.clone();
                r[how]().then(async b => {
                    out[how] = size(b);
                    // Los bytes pasaron a la pagina: el flujo de una respuesta usada queda bloqueado
                    // (WPT, `response-stream-disturbed-5`).
                    try { r.body.getReader(); } catch (e) { out[how + ' body'] = r.body.locked && e instanceof TypeError; }
                    out[how + ' copy'] = size(await copy.arrayBuffer());
                });
            });
        }
        "#,
    );
    let ids: Vec<RequestId> = sh.fetches.borrow().iter().map(|f| f.0).collect();
    // Mas que un bloque de los que guardan el cuerpo, y en trozos que no encajan con ellos.
    let body: Vec<u8> = (0..700_001u32).map(|i| (i % 7) as u8).collect();
    let sum: u32 = body.iter().map(|b| u32::from(*b)).sum();
    for id in ids {
        let head = ResponseHead {
            url: "https://example.test/api".into(),
            status: 200,
            status_text: "OK".into(),
            headers: Vec::new(),
            response_type: "basic".into(),
            redirected: false,
        };
        w.fetch_response(id, &head);
        w.run_tasks(10);
        for piece in body.chunks(99_991) {
            w.fetch_data(id, piece);
        }
        w.fetch_finished(id, true);
    }
    w.run_tasks(10);
    js(&mut w, "1");
    let whole = format!("{}:{sum}", body.len());
    let want = |how: &str| format!("{whole} true {whole}|{how}");
    for how in ["arrayBuffer", "bytes"] {
        let got = js(&mut w, &format!("out['{how}'] + ' ' + out['{how} body'] + ' ' + out['{how} copy'] + '|{how}'"));
        assert_eq!(got, want(how));
    }
}

#[test]
fn mirar_body_no_gasta_la_respuesta() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        fetch('api').then(async r => {
          log.push('used:' + r.bodyUsed + ':' + typeof r.body.getReader + ':' + r.bodyUsed);
          const h = r.clone().body.getReader();
          const first = await h.read();
          h.cancel();
          log.push('primero:' + first.value[0]);
          const x = r.body.getReader(); let n = 0;
          for (;;) { const c = await x.read(); if (c.done) break; n += c.value.length; }
          log.push('todo:' + n + ':' + r.bodyUsed);
          try { r.clone(); } catch (e) { log.push('clon:' + e.name); }
        });
        fetch('otra').then(r => { r.body; return r.json(); }).then(j => log.push('json:' + j[0].k));
        fetch('tercera').then(r => { r.body; const c = r.clone(); return Promise.all([c.text(), r.text()]); }).then(v => log.push('dos:' + v.join('+')));
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    let head = ResponseHead {
        url: "https://example.test/api".into(),
        status: 200,
        status_text: "OK".into(),
        headers: vec![("Content-Type".into(), "application/json".into())],
        response_type: "basic".into(),
        redirected: false,
    };
    for (id, _) in &reqs {
        w.fetch_response(*id, &head);
    }
    w.run_tasks(10);
    js(&mut w, "1");
    for (id, _) in &reqs {
        w.fetch_data(*id, b"[{\"k\":");
        w.fetch_data(*id, b"7}]");
        w.fetch_finished(*id, true);
    }
    w.run_tasks(20);
    js(&mut w, "1");
    w.run_tasks(20);
    assert_eq!(js(&mut w, "log.sort().join('|')"), "clon:TypeError|dos:[{\"k\":7}]+[{\"k\":7}]|json:7|primero:91|todo:9:true|used:false:function:false");
}

#[test]
fn mirar_body_no_consume_la_respuesta() {
    // Apollo comprueba `response.body` antes de leer con `text()`: mirar el flujo no lo gasta.
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        fetch('api').then(r => { log.push('usado:' + r.bodyUsed + ':' + (typeof r.body.getReader)); return r.text().then(t => log.push('texto:' + t + ':' + r.bodyUsed)); }).catch(e => log.push('error:' + e.message));
        fetch('otra').then(r => { const rd = r.body.getReader(); log.push('leido:' + r.bodyUsed); return r.text(); }).catch(e => log.push('bloqueado:' + e.name));
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    for (id, _) in &reqs {
        respond(&mut w, *id, 200, "text/plain", b"hola mundo");
    }
    w.run_tasks(20);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "log.sort().join('|')"), "bloqueado:TypeError|leido:false|texto:hola mundo:true|usado:false:function");
}

/// Regresion: `new Response(readableStream)` (lo que hace el cargador de archivos de three.js
/// para medir el progreso) lee el flujo; antes el cuerpo era el texto "[object ReadableStream]".
#[test]
fn response_from_readable_stream() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.out = [];
        fetch('modelo.glb').then(r => {
          const reader = r.body.getReader();
          const s = new ReadableStream({ start(c) { (function pump() { reader.read().then(({ done, value }) => { if (done) { c.close(); return; } c.enqueue(value); pump(); }); })(); } });
          return new Response(s);
        }).then(r => r.arrayBuffer()).then(b => { const u = new Uint8Array(b); out.push(u.length + ':' + u[0] + ',' + u[255]); });
        const u = new Uint8Array([1, 2, 3]);
        new Response(new ReadableStream({ start(c) { c.enqueue(u); c.close(); } })).text().then(t => out.push('texto:' + t.length));
        "#,
    );
    let id = sh.fetches.borrow()[0].0;
    let bytes: Vec<u8> = (0..=255u8).collect();
    respond(&mut w, id, 200, "model/gltf-binary", &bytes);
    w.run_tasks(20);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "out.sort().join('|')"), "256:0,255|texto:3");
}

/// Codificacion del documento: URL, formularios, `characterSet` y `TextDecoder` con las heredadas.
#[test]
fn codificaciones() {
    let html = r#"<!DOCTYPE html><form action="/enviar" method=get><input name=q value="日本"><input type=hidden name=_charset_><input name=e value="&#x1F600;"></form>
        <form id=u action="/enviar" accept-charset="bogus utf-8"><input name=q value="日"></form>
        <form id=m action="/enviar" method=post enctype="multipart/form-data"><input name=q value="日"></form>"#;
    let (mut w, sh) = window_with(html, WindowOptions { url: "https://example.test/dir/page.html".into(), charset: "Shift_JIS".into(), ..Default::default() });
    check(
        &mut w,
        r#"
        eq(document.characterSet, 'Shift_JIS'); eq(document.charset, 'Shift_JIS'); eq(document.inputEncoding, 'Shift_JIS');
        const a = document.createElement('a'); a.href = 'https://example.com/?日\u{1F600}#日';
        eq(a.search, '?%93%FA%26%23128512%3B'); eq(a.hash, '#%E6%97%A5');
        // TextDecoder: heredadas, fatal y BOM.
        eq(new TextDecoder('shift_jis').decode(new Uint8Array([0x93, 0xfa, 0x96, 0x7b])), '日本');
        eq(new TextDecoder('euc-kr').encoding, 'euc-kr'); eq(new TextDecoder('gb2312').encoding, 'gbk');
        throws(() => new TextDecoder('big5', { fatal: true }).decode(new Uint8Array([0x81, 0x20])), 'TypeError');
        const sj = new TextDecoder('shift_jis'); eq(sj.decode(new Uint8Array([0x93]), { stream: true }) + sj.decode(new Uint8Array([0xfa])), '日');
        eq(new TextDecoder().decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x41])), 'A');
        eq(new TextDecoder('utf-8', { ignoreBOM: true }).decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x41])), '\ufeffA');
        eq(new TextDecoder('utf-16be').decode(new Uint8Array([0xfe, 0xff, 0, 0x41])), 'A');
        const td = new TextDecoder('utf-8', { fatal: true });
        throws(() => td.decode(new Uint8Array([0xff, 0x41]), { stream: true }), 'TypeError'); eq(td.decode(new Uint8Array([0x41])), 'A');
        "#,
    );
    check(&mut w, "document.forms[0].submit();");
    check(&mut w, "document.getElementById('u').submit();");
    check(&mut w, "document.getElementById('m').submit();");
    let nav = sh.navigations.borrow();
    assert_eq!(nav[0].url, "https://example.test/enviar?q=%93%FA%96%7B&_charset_=Shift_JIS&e=%26%23128512%3B");
    assert_eq!(nav[1].url, "https://example.test/enviar?q=%E6%97%A5");
    let body = nav[2].body.as_deref().unwrap_or_default();
    assert!(body.windows(10).any(|w| w == b"q\"\r\n\r\n\x93\xFA\r\n"), "{}", String::from_utf8_lossy(body));
}

/// XHR decodifica el texto con el `charset` de la respuesta o de `overrideMimeType`; `fetch`, siempre UTF-8.
#[test]
fn texto_de_respuestas_con_charset() {
    let (mut w, sh) = window();
    check(
        &mut w,
        r#"
        window.out = [];
        const x = new XMLHttpRequest(); x.open('GET', '/a'); x.onload = () => out.push(x.responseText); x.send();
        const y = new XMLHttpRequest(); y.open('GET', '/b'); y.overrideMimeType('text/plain; charset=euc-kr'); y.onload = () => out.push(y.response); y.send();
        fetch('/c').then(r => r.text()).then(t => out.push(t));
        "#,
    );
    let ids: Vec<RequestId> = sh.fetches.borrow().iter().map(|f| f.0).collect();
    respond(&mut w, ids[0], 200, "text/plain; charset=Shift_JIS", b"\x93\xFA");
    respond(&mut w, ids[1], 200, "text/plain; charset=shift_jis", b"\xC7\xD1");
    respond(&mut w, ids[2], 200, "text/plain; charset=shift_jis", "日".as_bytes());
    w.run_tasks(10);
    assert_eq!(js(&mut w, "out.join(',')"), "日,한,日");
}

/// En cualquier codificacion del documento, lo que no se puede codificar en la consulta de una URL
/// sale como `%26%23NNNN%3B`: nunca como `&`, `#` o `=` sueltos que cambien la estructura de la URL.
#[test]
fn consulta_no_representable_no_cambia_la_url() {
    for charset in ["Shift_JIS", "EUC-JP", "ISO-2022-JP", "GBK", "gb18030", "Big5", "EUC-KR", "windows-1252", "KOI8-R", "x-user-defined"] {
        let (mut w, _) = window_with("<!DOCTYPE html>", WindowOptions { url: "https://example.test/".into(), charset: charset.into(), ..Default::default() });
        let r = js(
            &mut w,
            "const a = document.createElement('a'); a.href = 'https://h.test/p?a=\\u{1F600}\\u{10FFFF}&b=\\u{E5E5}#f'; [a.pathname, a.search, a.hash, new URLSearchParams(a.search).get('b') === null ? 'sin b' : 'con b'].join(' ')",
        );
        let (path, rest) = r.split_once(' ').unwrap();
        let (search, rest) = rest.split_once(' ').unwrap();
        assert_eq!(path, "/p", "{charset}");
        // gb18030 lo codifica todo salvo U+E5E5.
        if charset == "gb18030" {
            assert!(search.ends_with("&b=%26%2358853%3B"), "{charset}: {search}");
        } else {
            assert!(search.starts_with("?a=%26%23128512%3B%26%231114111%3B&b="), "{charset}: {search}");
        }
        assert_eq!(search.matches('&').count(), 1, "{charset}: {search}");
        assert!(!search.contains('#') && !search[1..].contains('?'), "{charset}: {search}");
        assert_eq!(rest, "#f con b", "{charset}");
    }
}

/// En un documento ISO-2022-JP, los caracteres que si caben (cuyos bytes JIS incluyen `&` y `=`)
/// salen escapados enteros en la consulta: la URL no gana parametros.
#[test]
fn consulta_iso_2022_jp_no_gana_parametros() {
    let (mut w, _) = window_with("<!DOCTYPE html>", WindowOptions { url: "https://example.test/".into(), charset: "ISO-2022-JP".into(), ..Default::default() });
    let r = js(
        &mut w,
        "const a = document.createElement('a'); a.href = '/p?q=x\u{3b1}\u{8972}&r=1'; a.search + ' ' + [...new URLSearchParams(a.search).keys()].join(',')",
    );
    assert_eq!(r, "?q=x%1B%24%42%26%41%3D%31%1B%28%42&r=1 q,r");
    // Tras `¥` o `‾` (estado Roman de ISO-2022-JP) los parametros del autor se conservan.
    for c in ["\u{a5}", "\u{203e}"] {
        let r = js(
            &mut w,
            &format!(
                "(() => {{ const b = document.createElement('a'); b.href = '/b?a={c}&b=1'; return [...new URLSearchParams(b.search).keys()].join(',') + ' ' + new URLSearchParams(b.search).get('b') }})()"
            ),
        );
        assert!(r.starts_with("a,b "), "{c}: {r}");
    }
}

/// La codificacion del documento solo vale donde el estandar la pide: `WebSocket`, `sendBeacon`,
/// `fetch`, `Request` y `URL` codifican la consulta en UTF-8; `EventSource` y los enlaces, en la
/// del documento.
#[test]
fn consultas_en_utf8_o_en_la_codificacion_del_documento() {
    let (mut w, sh) =
        window_with("<!DOCTYPE html>", WindowOptions { url: "https://example.test/".into(), charset: "windows-1252".into(), ..Default::default() });
    check(
        &mut w,
        r#"
        eq(new WebSocket('wss://example.test/s?€').url, 'wss://example.test/s?%E2%82%AC');
        eq(new Request('/r?€').url, 'https://example.test/r?%E2%82%AC');
        eq(new URL('/u?€', location.href).href, 'https://example.test/u?%E2%82%AC');
        eq(new EventSource('/e?€').url, 'https://example.test/e?%80');
        const a = document.createElement('a'); a.href = '/a?€'; eq(a.href, 'https://example.test/a?%80');
        navigator.sendBeacon('/b?€', 'x'); fetch('/f?€');
        "#,
    );
    w.run_tasks(5);
    let urls: Vec<String> = sh.fetches.borrow().iter().map(|f| f.1.url.clone()).collect();
    assert!(urls.iter().any(|u| u == "https://example.test/b?%E2%82%AC"), "{urls:?}");
    assert!(urls.iter().any(|u| u == "https://example.test/f?%E2%82%AC"), "{urls:?}");
    assert!(sh.ws.borrow().iter().any(|u| u.contains("s?%E2%82%AC")), "{:?}", sh.ws.borrow());
}

/// Un `ReadableStream` como cuerpo, tambien el de un `Request` pasado como init
/// (`fetch(url, new Request(...))`): como Chrome, sin `duplex: 'half'` es un TypeError y con el no
/// se sube (Chrome solo sube flujos por HTTP/2). Antes se mandaba el texto «[object ReadableStream]».
#[test]
fn stream_bodies_like_chrome() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const st = () => new ReadableStream({ start(c) { c.enqueue(new Uint8Array([9])); c.close(); } });
        const t = (n, f) => { try { log.push(n + ' ' + f()); } catch (e) { log.push(n + ' ' + e.name + ': ' + e.message); } };
        t('sin-duplex', () => new Request('/x', { method: 'POST', body: st() }) && 'creado');
        t('full', () => new Request('/x', { method: 'POST', body: st(), duplex: 'full' }) && 'creado');
        t('half', () => new Request('/x', { method: 'POST', body: st(), duplex: 'half' }).duplex);
        t('propiedad', () => new Request('/x').duplex);
        fetch('/init', new Request('/init', { method: 'POST', body: 'abc' })).then(() => log.push('init enviado'), e => log.push('init ' + e.name + ': ' + e.message));
        fetch('/flujo', { method: 'POST', body: st() }).then(() => log.push('flujo enviado'), e => log.push('flujo ' + e.name));
        fetch(new Request(new Request('/copia', { method: 'POST', body: 'abc' })));
        "#,
    );
    w.run_tasks(10);
    let log = js(&mut w, "log.join('|')");
    assert_eq!(
        log,
        "sin-duplex TypeError: Failed to construct 'Request': The `duplex` member must be specified for a request with a streaming body|\
         full TypeError: Failed to construct 'Request': Failed to read the 'duplex' property from 'RequestInit': The provided value 'full' is not a valid enum value of type RequestDuplex.|\
         half half|propiedad half|init TypeError: Failed to fetch|flujo TypeError"
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    assert_eq!(reqs.len(), 1, "solo sale la copia: {:?}", reqs.iter().map(|r| &r.1.url).collect::<Vec<_>>());
    assert_eq!(reqs[0].1.url, "https://example.test/copia");
    assert_eq!(reqs[0].1.body.as_deref(), Some(&b"abc"[..]));
}

/// La prueba de cuerpos en flujo que hace axios al cargarse: `request.body` es el flujo dado, que
/// se puede cancelar sin errores ni rechazos sueltos.
#[test]
fn stream_request_body_is_the_given_stream() {
    let (mut w, _) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        addEventListener('unhandledrejection', e => log.push('rechazo ' + e.reason));
        const s = new ReadableStream();
        let asked = false;
        const r = new Request('/x', { body: s, method: 'POST', get duplex() { asked = true; return 'half'; } });
        log.push(asked + ' ' + (r.body === s) + ' ' + r.headers.has('content-type'));
        r.body.cancel().then(() => log.push('cancelado'), e => log.push('error ' + e));
        "#,
    );
    w.run_tasks(10);
    assert_eq!(js(&mut w, "log.join('|')"), "true true false|cancelado");
}

/// Los miembros de `Window` son propios del global (WebIDL, [Global]), como en Chrome: las paginas
/// leen sus descriptores de `window`.
#[test]
fn window_members_are_own_properties() {
    let (mut w, _) = window();
    js(
        &mut w,
        r#"
        const d = n => Object.getOwnPropertyDescriptor(window, n);
        window.log = [];
        log.push(['closed', 'document', 'name', 'onclick', 'innerWidth', 'location'].every(n => typeof d(n).get === 'function'));
        log.push(typeof d('alert').value + ' ' + Object.getOwnPropertyNames(Window.prototype).join());
        log.push(d('closed').get.call(window) + ' ' + window.hasOwnProperty('indexedDB'));
        log.push(['window', 'document', 'location', 'top'].every(n => !d(n).configurable) && d('closed').configurable && d('setTimeout').enumerable);
        window.closed = true;
        log.push(window.closed);
        (function () { 'use strict'; try { window.closed = true; } catch (e) { log.push(e.name); } })();
        "#,
    );
    js(&mut w, "var closed = 7; var innerWidth = 5; var name = 3; function focus() { return 'propia'; } function close() { return 'mia'; }");
    // `let` de un nombre que el global no deja sustituir es un error al evaluar el script.
    assert!(w.eval("let top = 1;", "prueba.js").is_err_and(|e| e.contains("SyntaxError")));
    assert_eq!(
        js(&mut w, "log.join('|') + '|' + closed + ' ' + innerWidth + ' ' + typeof name + ' ' + focus() + ' ' + close()"),
        "true|function constructor|false true|true|false|TypeError|false 5 string propia mia"
    );
}

#[test]
fn write_in_secondary_documents() {
    let (mut w, _) = window();
    let r = js(
        &mut w,
        "const d = document.implementation.createHTMLDocument('');
         d.open(); d.write('<head><title>t</title></head><body><p id=x>a'); d.write('b</p><script>var ran = 1<\\/script>'); d.close();
         const e = document.implementation.createHTMLDocument('old'); e.writeln('<b>z</b>');
         const p = new DOMParser().parseFromString('<i>q</i>', 'text/html'); p.open(); p.write('<u>w</u>'); p.close();
         const x = new DOMParser().parseFromString('<a/>', 'text/xml');
         const err = f => { try { f(); return 'ok' } catch (e) { return e.name } };
         [d.title, d.getElementById('x').textContent, d.body.firstChild.outerHTML, typeof ran, e.body.innerHTML, e.title === '', p.body.innerHTML,
          err(() => x.write('a')), err(() => x.open()), err(() => x.close()), document.body.innerHTML === ''].join('|')",
    );
    assert_eq!(r, "t|ab|<p id=\"x\">ab</p>|undefined|<b>z</b>\n|true|<u>w</u>|InvalidStateError|InvalidStateError|InvalidStateError|true");
}

#[test]
fn errores_de_cabeceras_y_peticiones_como_en_chrome() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const t = f => { try { f(); log.push('nada'); } catch (e) { log.push(e.message.replace(/^Failed to (construct|execute) '\w+'( on '\w+')?: /, '')); } };
        t(() => new Headers({ 'a b': '1' }));
        t(() => new Headers().set('a', 'x\ny'));
        t(() => new Headers().get());
        t(() => new Headers().has());
        t(() => new Headers().delete());
        t(() => new Request('/x', { mode: 'zz' }));
        t(() => new Request('/x', { credentials: 'zz' }));
        t(() => new Request('/x', { cache: 'only-if-cached' }));
        t(() => new Request('/x', { mode: 'no-cors', method: 'PUT' }));
        t(() => Response.json());
        t(() => Response.json(1n));
        t(() => Response.json({ toJSON() { throw new TypeError('mio'); } }));
        // El nombre de sus errores no se saca ejecutando nada de la pagina.
        let leidas = 0;
        try { Response.json({ toJSON() { throw { get message() { leidas++; return 'Converting circular structure'; } }; } }); } catch {}
        log.push('leidas ' + leidas);
        t(() => { const r = new Response('x'); r.body.getReader().read(); new Response(r.body); });
        fetch().then(() => log.push('nada'), e => log.push(e.message));
        const r = new Response('x');
        r.text().then(() => r.blob()).catch(e => log.push(e.message));
        "#,
    );
    w.run_tasks(10);
    let log = js(&mut w, "log.join('\\n')");
    assert_eq!(
        log,
        "Invalid name\n\
         Invalid value\n\
         1 argument required, but only 0 present.\n\
         1 argument required, but only 0 present.\n\
         1 argument required, but only 0 present.\n\
         Failed to read the 'mode' property from 'RequestInit': The provided value 'zz' is not a valid enum value of type RequestMode.\n\
         Failed to read the 'credentials' property from 'RequestInit': The provided value 'zz' is not a valid enum value of type RequestCredentials.\n\
         'only-if-cached' can be set only with 'same-origin' mode\n\
         'PUT' is unsupported in no-cors mode.\n\
         1 argument required, but only 0 present.\n\
         Do not know how to serialize a BigInt\n\
         mio\n\
         leidas 0\n\
         Response body object should not be disturbed or locked\n\
         Failed to execute 'fetch' on 'Window': 1 argument required, but only 0 present.\n\
         Failed to execute 'blob' on 'Response': body stream already read"
    );
    assert!(sh.fetches.borrow().is_empty());
}

fn head_of(w: &mut Window, id: RequestId, status: u16) {
    let head = ResponseHead {
        url: "https://example.test/api".into(),
        status,
        status_text: String::new(),
        headers: Vec::new(),
        response_type: "basic".into(),
        redirected: false,
    };
    w.fetch_response(id, &head);
}

/// Fetch, "main fetch": tras `HEAD` y con un estado sin cuerpo `body` es `null` (antes, un flujo);
/// sin cuerpo no hay `integrity` que valga y la respuesta no admite cuerpo al construirla.
#[test]
fn respuestas_sin_cuerpo() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const nada = (n, p) => p.then(async r => log.push(n + ':' + r.body + ':' + (await r.text()).length + ':' + r.bodyUsed), e => log.push(n + ':' + e.name));
        nada('head', fetch('a', { method: 'HEAD' }));
        nada('204', fetch('b'));
        nada('205', fetch('c', { method: 'POST' }));
        nada('304', fetch('d'));
        nada('integridad', fetch('e', { integrity: 'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWG3hSuFU=' }));
        nada('data-head', fetch('data:,abc', { method: 'HEAD' }));
        fetch('data:,abc', { method: 'POST' }).then(r => r.text()).then(t => log.push('data-post:' + t));
        for (const [n, f] of [['json', () => Response.json(1, { status: 204 })], ['flujo', () => new Response(new ReadableStream(), { status: 205 })]]) {
          try { f(); log.push(n + ':nada'); } catch (e) { log.push(n + ':' + e.name); }
        }
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    assert_eq!(reqs.len(), 5);
    for ((id, _), status) in reqs.iter().zip([200, 204, 205, 304, 204]) {
        head_of(&mut w, *id, status);
        w.fetch_finished(*id, true);
    }
    w.run_tasks(20);
    js(&mut w, "1");
    assert_eq!(
        js(&mut w, "log.sort().join('|')"),
        "204:null:0:false|205:null:0:false|304:null:0:false|data-head:null:0:false|data-post:abc|flujo:TypeError|head:null:0:false|integridad:TypeError|json:TypeError"
    );
}

/// Leido (o pidiendose) el cuerpo entero, `body` sale bloqueado y gastado, y lo que aun llega sigue
/// siendo de quien lo pidio. Antes mirar `body` dejaba vacio un `arrayBuffer()` pendiente.
#[test]
fn body_tras_pedir_el_cuerpo_entero() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const mirar = (n, r) => { const b = r.body; let lector = 'si'; try { b.getReader(); } catch (e) { lector = e.name; }
          log.push(n + ':' + b.locked + ':' + lector + ':' + r.bodyUsed + ':' + (b === r.body)); };
        fetch('api').then(r => { const p = r.arrayBuffer(); mirar('pendiente', r); p.then(a => log.push('bytes:' + a.byteLength)); });
        const s = new Response('hola'); const t = s.text(); mirar('texto', s); t.then(v => log.push('leido:' + v));
        "#,
    );
    let id = sh.fetches.borrow()[0].0;
    head_of(&mut w, id, 200);
    w.fetch_data(id, b"abc");
    w.run_tasks(10);
    js(&mut w, "1");
    w.fetch_data(id, b"de");
    w.fetch_finished(id, true);
    w.run_tasks(20);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "log.sort().join('|')"), "bytes:5|leido:hola|pendiente:true:TypeError:true:true|texto:true:TypeError:true:true");
}

/// Fetch, "clone a body": la copia recibe una copia estructurada de cada trozo de un flujo propio.
#[test]
fn clonar_copia_los_trozos() {
    let (mut w, _) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const trozo = new DataView(new ArrayBuffer(16), 2, 8); trozo.setUint8(0, 7);
        const r = new Response(new ReadableStream({ start(c) { c.enqueue(trozo); c.close(); } }));
        const c = r.clone();
        Promise.all([r.body.getReader().read(), c.body.getReader().read()]).then(([a, b]) => {
          log.push(a.value === trozo, b.value !== trozo, b.value.constructor === DataView, b.value.byteOffset, b.value.getUint8(0), b.value.buffer !== trozo.buffer);
        });
        "#,
    );
    w.run_tasks(10);
    assert_eq!(js(&mut w, "log.join()"), "true,true,true,2,7,true");
}

/// XHR, getter `response`: un error de red da `null` (antes, un bufer vacio) y lo que llega bien es
/// el mismo objeto cada vez.
#[test]
fn xhr_response_tras_un_error_y_repetido() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        window.xs = ['arraybuffer', 'blob', 'arraybuffer'].map((tipo, i) => { const x = new XMLHttpRequest(); x.open('GET', 'r' + i); x.responseType = tipo;
          x.onloadend = () => log.push(i + ':' + x.status + ':' + (x.response === null ? 'null' : x.response === x.response));
          x.send(); return x; });
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    w.fetch_finished(reqs[0].0, false);
    head_of(&mut w, reqs[1].0, 200);
    w.fetch_finished(reqs[1].0, false);
    head_of(&mut w, reqs[2].0, 200);
    w.fetch_data(reqs[2].0, b"abc");
    w.fetch_finished(reqs[2].0, true);
    w.run_tasks(10);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "log.sort().join('|')"), "0:0:null|1:0:null|2:200:true");
}

/// Fetch, "scheme fetch": una respuesta `blob:` lleva su longitud y admite un tramo con `Range`.
#[test]
fn blob_con_longitud_y_tramos() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const u = URL.createObjectURL(new Blob(['0123456789'], { type: 'text/plain' }));
        const pide = (range) => fetch(u, range === undefined ? {} : { headers: { Range: range } }).then(async r =>
          log.push([range, r.status, r.headers.get('content-length'), r.headers.get('content-range'), r.headers.get('content-type'), await r.text()].join()), e => log.push(range + ',' + e.name));
        for (const range of [undefined, 'bytes=2-4', 'bytes= \t7-', 'bytes=-3', 'bytes=-99', 'bytes=8-999999999999999999999', 'bytes=10-', 'bytes=4-2', 'bytes=0-1,3-4', 'BYTES=0-1', 'bytes=+1-']) pide(range);
        const x = new XMLHttpRequest(); x.open('GET', u, true); x.setRequestHeader('Range', 'bytes=1-2');
        x.onload = () => log.push('xhr,' + x.status + ',' + x.responseText); x.send();
        "#,
    );
    w.run_tasks(40);
    js(&mut w, "1");
    let mut want = vec![
        ",200,10,,text/plain,0123456789",
        "bytes=2-4,206,3,bytes 2-4/10,text/plain,234",
        "bytes= \t7-,206,3,bytes 7-9/10,text/plain,789",
        "bytes=-3,206,3,bytes 7-9/10,text/plain,789",
        "bytes=-99,206,10,bytes 0-9/10,text/plain,0123456789",
        "bytes=8-999999999999999999999,206,2,bytes 8-9/10,text/plain,89",
        "bytes=10-,TypeError",
        "bytes=4-2,TypeError",
        "bytes=0-1,3-4,TypeError",
        "BYTES=0-1,TypeError",
        "bytes=+1-,TypeError",
        "xhr,206,12",
    ];
    want.sort_unstable();
    assert_eq!(js(&mut w, "log.sort().join('|')"), want.join("|"));
    assert!(sh.fetches.borrow().is_empty());
}

/// Fetch, "abort a fetch": leer despues el cuerpo de una respuesta abortada da el motivo del aborto,
/// no un fallo de red.
#[test]
fn leer_una_respuesta_abortada_da_el_motivo() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        const ac = new AbortController();
        fetch('api', { signal: ac.signal }).then(r => { const c = r.clone(); ac.abort(); r.text().catch(e => log.push('texto:' + e.name)); c.body.getReader().read().catch(e => log.push('flujo:' + e.name)); });
        "#,
    );
    let id = sh.fetches.borrow()[0].0;
    head_of(&mut w, id, 200);
    w.run_tasks(20);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "log.sort().join('|')"), "flujo:AbortError|texto:AbortError");
}

/// XHR: tras `abort()` o un error de red no queda texto de estado ni URL; y el `charset` que la
/// pagina diga de un cuerpo de texto se corrige a UTF-8, que es como se envia.
#[test]
fn xhr_abandonado_y_charset_de_un_texto() {
    let (mut w, sh) = window();
    js(
        &mut w,
        r#"
        window.log = [];
        window.a = new XMLHttpRequest(); a.open('GET', 'a'); a.send();
        window.b = new XMLHttpRequest(); b.open('GET', 'b'); b.send();
        for (const [t, body] of [['Text/x-Raro; charset=shift-jis; X=y; charset=otro', 'hola'], ['text/plain;charset=utf-8', 'hola'], ['a/b; charset=x', new Blob(['x'])]]) {
          const x = new XMLHttpRequest(); x.open('POST', 'c'); x.setRequestHeader('Content-Type', t); x.send(body);
        }
        "#,
    );
    let reqs: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow().clone();
    for (id, _) in &reqs[..2] {
        head_of(&mut w, *id, 200);
    }
    js(&mut w, "a.abort(); 1");
    w.fetch_finished(reqs[1].0, false);
    w.run_tasks(10);
    assert_eq!(js(&mut w, "[a.status, a.statusText, a.responseURL, b.statusText, b.responseURL].join()"), "0,,,,");
    let sent: Vec<&str> = reqs[2..].iter().map(|(_, r)| r.headers.iter().find(|h| h.0 == "content-type").map_or("", |h| h.1.as_str())).collect();
    assert_eq!(sent, ["text/x-raro;charset=UTF-8;x=y", "text/plain;charset=utf-8", "a/b; charset=x"]);
}

/// Fetch, "Headers class": con `no-cors` cuenta el valor combinado y sus bytes y `Range` no
/// sobrevive; un registro se lee clave a clave (Web IDL) y los valores son `ByteString`.
#[test]
fn cabeceras_no_cors_y_registro() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const h = new Request('/a', { mode: 'no-cors' }).headers;
        const largo = 'a'.repeat(100);
        h.append('accept', largo); h.append('accept', largo); eq(h.get('accept'), largo);
        h.set('accept-language', 'es;q(1)'); eq(h.get('accept-language'), null);
        h.set('content-type', 'text/plain;a="'); eq(h.get('content-type'), null);
        h.set('x-otra', '1'); h.delete('x-otra'); eq(h.get('x-otra'), null);
        const r = new Request('/a', { headers: { range: 'bytes=0-1', accept: 'b/c', 'x-mia': '1' } });
        eq(new Request(r, { mode: 'no-cors' }).headers.get('x-mia'), null); eq([...new Request(r, { mode: 'no-cors' }).headers.keys()].join(), 'accept');
        const pasos = [];
        const p = new Proxy({ a: '1', b: '2' }, {
          ownKeys(t) { pasos.push('claves'); return Reflect.ownKeys(t); },
          getOwnPropertyDescriptor(t, k) { pasos.push('desc ' + k); return Reflect.getOwnPropertyDescriptor(t, k); },
          get(t, k) { if (typeof k === 'string') pasos.push('leer ' + k); return Reflect.get(t, k); } });
        new Headers(p);
        eq(pasos.join(), 'claves,desc a,leer a,desc b,leer b');
        throws(() => new Headers({ a: 'ā' }), 'TypeError');
        throws(() => new Headers([['a', 'ā']]), 'TypeError');
        throws(() => new Headers({ [Symbol('s')]: '1' }), 'TypeError');
        eq(new Headers({ a: 'ÿ' }).get('a'), 'ÿ');
        "#,
    );
}

/// Fetch, `formData()` de un cuerpo `multipart/form-data` (RFC 7578): lo que escribe `fetch` se
/// vuelve a leer, y lo mal formado es un `TypeError`.
#[test]
fn form_data_de_un_cuerpo_multipart() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        const de = new FormData(); de.append('a"\r\n', 'uno\r\ndos'); de.append('f', new File(['bytes'], 'x "y".bin', { type: 'A/B' })); de.append('a"\r\n', '');
        window.log = [];
        new Response(de).formData().then(async d => {
          const e = [...d.entries()];
          log.push(e.length, JSON.stringify(e[0]), e[1][1].name, e[1][1].type, await e[1][1].text(), JSON.stringify(e[2]));
        });
        const malo = (cuerpo, tipo = 'multipart/form-data; boundary=b') => new Response(cuerpo, { headers: { 'content-type': tipo } }).formData()
          .then(d => log.push('bien:' + [...d].length), e => log.push(e.name));
        malo('previo\r\n--b\r\nContent-Disposition: form-data; name=n\r\n\r\nv\r\n--b--');
        for (const c of ['', '--b', '--b--b--\r\n', '--b\r\n\r\nsin nombre\r\n--b--', '--b\r\nContent-Disposition: form-data; name="n"\r\n\r\nsin fin', '--b\r\nContent-Disposition: attachment; name="n"\r\n\r\nv\r\n--b--']) malo(c);
        malo('x', 'multipart/form-data'); malo('x', 'text/plain');
        "#,
    );
    w.run_tasks(40);
    let got = js(&mut w, "log.map(String).sort().join('|')");
    let mut want = vec!["3", "[\"a\\\"\\r\\n\",\"uno\\r\\ndos\"]", "x \"y\".bin", "a/b", "bytes", "[\"a\\\"\\r\\n\",\"\"]", "bien:1"];
    want.extend(["TypeError"; 8]);
    want.sort_unstable();
    assert_eq!(got, want.join("|"));
}

/// Fetch, "opaque-redirect filtered response": estado 0, sin cuerpo ni cabeceras, y la URL que se
/// pidio (sin fragmento), nunca la del destino.
#[test]
fn la_redireccion_opaca_conserva_la_url_pedida() {
    let (mut w, sh) = window();
    js(
        &mut w,
        "window.res = ''; fetch('salto?a=1#f', { redirect: 'manual' }).then(r => res = [r.type, r.status, r.url, r.body, [...r.headers].length].map(String).join());",
    );
    let id = sh.fetches.borrow()[0].0;
    let head = ResponseHead {
        url: String::new(),
        status: 302,
        status_text: "Found".into(),
        headers: vec![("location".into(), "https://otra.invalid/".into())],
        response_type: "opaqueredirect".into(),
        redirected: false,
    };
    w.fetch_response(id, &head);
    w.fetch_finished(id, true);
    w.run_tasks(10);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "res"), "opaqueredirect,0,https://example.test/dir/salto?a=1,null,0");
}

/// Un trozo que no cabe en el monton no se salta: el cuerpo falla y la peticion se corta. Antes, el
/// flujo seguia sin el y daba por buena una respuesta mas corta.
#[test]
fn un_trozo_que_no_cabe_falla_el_cuerpo() {
    // Con `body` ya tomado al llegar el trozo, y tomado despues (lo llegado esperaba fuera del monton).
    for late in [false, true] {
        let mut o = WindowOptions { url: "https://example.test/dir/page.html".into(), ..Default::default() };
        o.limits.heap_bytes = 32 << 20;
        let (mut w, sh) = window_with("<!DOCTYPE html><body></body>", o);
        js(
            &mut w,
            "var out = '', res, keep = [];
             var all = async () => { let n = 0; try { for await (const c of res.body) n += c.length; out = 'entero ' + n } catch (e) { out = e.name } };
             fetch('/a').then(r => { res = r })",
        );
        let id = sh.fetches.borrow()[0].0;
        head_of(&mut w, id, 200);
        w.run_tasks(10);
        if !late {
            js(&mut w, "all()");
        }
        js(&mut w, "try { for (;;) keep.push(new ArrayBuffer(65536)) } catch (e) {} 1");
        w.fetch_data(id, &vec![1; 12 << 20]);
        if late {
            js(&mut w, "all()");
        }
        w.fetch_data(id, b"despues");
        w.fetch_finished(id, true);
        w.run_tasks(10);
        js(&mut w, "1");
        assert_eq!(js(&mut w, "out"), "RangeError", "late={late}");
        assert_eq!(sh.aborted.borrow().as_slice(), [id], "late={late}");
    }
}

/// Lo mismo con un cuerpo que ya esta entero (un `Blob`): si no cabe, el flujo falla en vez de
/// quedarse sin cerrar.
#[test]
fn un_cuerpo_entero_que_no_cabe_falla() {
    let mut o = WindowOptions { url: "https://example.test/dir/page.html".into(), ..Default::default() };
    o.limits.heap_bytes = 32 << 20;
    let (mut w, _) = window_with("<!DOCTYPE html><body></body>", o);
    js(
        &mut w,
        "var out = '', keep = [], res = new Response(new Blob([new Uint8Array(12 << 20)]));
         res.body.getReader().read().then(x => { out = 'leido ' + x.done }, e => { out = e.name });
         try { for (;;) keep.push(new ArrayBuffer(65536)) } catch (e) {} 1",
    );
    w.run_tasks(10);
    js(&mut w, "1");
    assert_eq!(js(&mut w, "out"), "RangeError");
}

/// Las formas de leer un cuerpo que llega a trozos dan todos los bytes y en su orden, con el monton
/// holgado y casi lleno.
#[test]
fn cuerpo_a_trozos_entero_se_lea_como_se_lea() {
    const HOW: &str = "
        var keep = [], out = {};
        const sum = (h, v) => { for (let i = 0; i < v.length; i += 1) h = (h * 31 + v[i]) | 0; return h };
        const tally = () => { const t = { n: 0, h: 0, add(v) { t.n += v.length; t.h = sum(t.h, v) }, end: () => t.n + ':' + t.h }; return t };
        const drain = async (stream, t = tally()) => { const g = stream.getReader(); for (;;) { const x = await g.read(); if (x.done) return t.end(); t.add(x.value) } };
        const ways = {
          lector: r => drain(r.body),
          suelta: async r => { const t = tally(); for (;;) { const g = r.body.getReader(); const x = await g.read(); g.releaseLock(); if (x.done) return t.end(); t.add(x.value) } },
          dos: async r => { const g = r.body.getReader(), t = tally(); for (;;) { const [a, b] = await Promise.all([g.read(), g.read()]); if (a.done) return t.end(); t.add(a.value); if (b.done) return t.end(); t.add(b.value) } },
          byob: async r => { const g = r.body.getReader({ mode: 'byob' }), t = tally(); let buf = new ArrayBuffer(50000); for (;;) { const x = await g.read(new Uint8Array(buf)); if (x.done) return t.end(); t.add(x.value); buf = x.value.buffer } },
          iterador: async r => { const t = tally(); for await (const c of r.body) t.add(c); return t.end() },
          copia: async r => { const c = r.clone(); const [a, b] = await Promise.all([drain(r.body), drain(c.body)]); return a === b ? a : a + '!=' + b },
          ramas: async r => { const [x, y] = r.body.tee(); const [a, b] = await Promise.all([drain(x), drain(y)]); return a === b ? a : a + '!=' + b },
          tubo: r => drain(r.body.pipeThrough(new TransformStream())),
          tarde: async r => { await new Promise(go => { window.go = go }); return drain(r.body) },
          buffer: async r => { const t = tally(); t.add(new Uint8Array(await r.arrayBuffer())); return t.end() },
          blob: async r => { const t = tally(); t.add(new Uint8Array(await (await r.blob()).arrayBuffer())); return t.end() },
        };";
    let body: Vec<u8> = (0..1_200_000u32).map(|k| (k * 7 + k / 251) as u8).collect();
    let want = format!("{}:{}", body.len(), body.iter().fold(0i32, |h, b| h.wrapping_mul(31).wrapping_add(i32::from(*b))));
    let ways = ["lector", "suelta", "dos", "byob", "iterador", "copia", "ramas", "tubo", "tarde", "buffer", "blob", "xhr"];
    for full in [false, true] {
        for how in ways {
            for sizes in [&[262_144, 8192][..], &[8192, 253_952, 1, 16_384]] {
                let mut o = WindowOptions { url: "https://example.test/dir/page.html".into(), ..Default::default() };
                o.limits.heap_bytes = 32 << 20;
                let (mut w, sh) = window_with("<!DOCTYPE html><body></body>", o);
                js(&mut w, HOW);
                js(
                    &mut w,
                    &if how == "xhr" {
                        "const x = new XMLHttpRequest(); x.open('GET', '/a'); x.responseType = 'arraybuffer'; x.onload = () => { const t = tally(); t.add(new Uint8Array(x.response)); out.r = t.end() }; x.send()".to_string()
                    } else {
                        format!("fetch('/a').then(ways['{how}']).then(v => {{ out.r = v }}, e => {{ out.r = String(e) }})")
                    },
                );
                let id = sh.fetches.borrow()[0].0;
                head_of(&mut w, id, 200);
                w.run_tasks(10);
                if full {
                    // Lleno salvo un octavo, que queda en basura y en el margen.
                    js(&mut w, "for (let i = 0; i < 448; i++) keep.push(new ArrayBuffer(65536)); 1");
                }
                let (mut at, mut i) = (0, 0);
                while at < body.len() {
                    let n = sizes[i % sizes.len()].min(body.len() - at);
                    w.fetch_data(id, &body[at..at + n]);
                    (at, i) = (at + n, i + 1);
                    // Unas veces se lee entre trozo y trozo y otras se acumulan.
                    if i % 3 == 0 {
                        w.run_tasks(10);
                    }
                }
                w.fetch_finished(id, true);
                js(&mut w, "window.go && go(); 1");
                w.run_tasks(100);
                js(&mut w, "1");
                assert_eq!(js(&mut w, "out.r"), want, "{how} full={full} {sizes:?}");
            }
        }
    }
}
