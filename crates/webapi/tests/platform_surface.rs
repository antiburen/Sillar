//! Lo que las normas dan a la pagina y aqui faltaba o no seguia sus pasos.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::fsaccess::*;
use sillar_webapi::*;
use std::cell::Cell;
use std::rc::Rc;

/// Espera a que la funcion asincrona `body` acabe y comprueba que no fallo.
fn check_async(w: &mut Window, body: &str) {
    js(
        w,
        &format!(
            "window.done = undefined; (async () => {{ {ASSERT}\n{body} }})().then(() => window.done = 'ok', e => window.done = String(e && e.message || e)); 1"
        ),
    );
    for _ in 0..50 {
        w.run_tasks(100);
    }
    assert_eq!(js(w, "String(window.done)"), "ok");
}

/// `screen` es un `EventTarget` y dice `change` cuando cambia alguno de sus atributos (tamano y
/// area util, tambien al cambiar la escala); no por mover la ventana ni por el zoom de la pagina.
#[test]
fn screen_change() {
    let (mut w, sh) = window();
    let r = |x, y, width, height| Rect { x, y, width, height };
    let screen = |w, h, ah, x, zoom| ScreenInfo {
        screen: r(0.0, 0.0, w, h),
        avail: r(0.0, 0.0, w, ah),
        window: r(x, 0.0, 800.0, 600.0),
        view: r(x, 0.0, 800.0, 500.0),
        zoom,
    };
    let viewport = |dpr| Viewport { width: 800.0, height: 500.0, scroll_x: 0.0, scroll_y: 0.0, device_pixel_ratio: dpr };
    sh.viewport.set(Some(viewport(1.0)));
    sh.screen.set(Some(screen(1920.0, 1080.0, 1040.0, 0.0, 1.0)));
    check(
        &mut w,
        r#"
        eq(Object.getPrototypeOf(Screen.prototype), EventTarget.prototype); eq(Object.getPrototypeOf(Screen), EventTarget);
        eq(screen.onchange, null);
        window.seen = []; window.other = 0;
        screen.onchange = function (e) { seen.push([this === screen, e.target === screen, e.type, e.isTrusted, e.bubbles, screen.width, screen.availHeight].join()) };
        screen.addEventListener('change', () => other++);
        "#,
    );
    let mut step = |info: ScreenInfo, dpr: f64| {
        sh.viewport.set(Some(viewport(dpr)));
        sh.screen.set(Some(info));
        w.media_changed();
        w.run_tasks(10);
        js(&mut w, "seen.splice(0).join(';') + '|' + other")
    };
    assert_eq!(step(screen(1920.0, 1080.0, 1040.0, 0.0, 1.0), 1.0), "|0");
    // Mover la ventana y el zoom de la pagina no cambian la pantalla.
    assert_eq!(step(screen(1920.0, 1080.0, 1040.0, 40.0, 1.0), 1.0), "|0");
    assert_eq!(step(screen(1920.0, 1080.0, 1040.0, 40.0, 2.0), 2.0), "|0");
    // Area util, tamano y escala.
    assert_eq!(step(screen(1920.0, 1080.0, 1000.0, 40.0, 1.0), 1.0), "true,true,change,true,false,1920,1000|1");
    assert_eq!(step(screen(1280.0, 720.0, 680.0, 40.0, 1.0), 1.0), "true,true,change,true,false,1280,680|2");
    assert_eq!(step(screen(1280.0, 720.0, 680.0, 40.0, 1.0), 2.0), "true,true,change,true,false,640,340|3");
    assert_eq!(step(screen(1280.0, 720.0, 680.0, 40.0, 1.0), 2.0), "|3");
}

/// El documento en blanco de un marco tiene las interfaces de archivos y el sistema de archivos
/// del origen como la pagina; con `sandbox` sin `allow-same-origin`, no.
#[test]
fn files_of_the_origin_in_a_blank_frame() {
    let shared = Rc::new(Shared { seed: Cell::new(1), ..Default::default() });
    shared.private_files.set(true);
    let html = "<!DOCTYPE html><html><head></head><body><iframe id=b></iframe></body></html>";
    let (mut w, sh) = window_with_shared(html, WindowOptions { url: "https://example.test/".into(), ..Default::default() }, shared);
    const NAMES: &str =
        "['FileSystemHandle','FileSystemFileHandle','FileSystemDirectoryHandle','FileSystemWritableFileStream'].map(n => typeof self[n]).join()";
    assert_eq!(js(&mut w, NAMES), "function,function,function,function");
    assert_eq!(
        js(&mut w, &format!("(function () {{ return b.contentWindow.eval(\"{}\") }})()", NAMES.replace('\'', "\\'"))),
        "function,function,function,function"
    );
    js(
        &mut w,
        "window.out = []; const f = b.contentWindow;
         f.navigator.storage.getDirectory().then(d => {
           window.dir = d;
           out.push(d.kind, d instanceof f.FileSystemDirectoryHandle, d instanceof FileSystemDirectoryHandle);
           return d.getFileHandle('a.txt', { create: true });
         }).then(h => out.push(h.name, h instanceof f.FileSystemFileHandle), e => out.push(e.name + ' ' + e.message)); 1",
    );
    w.run_tasks(100);
    assert_eq!(sh.fs_calls.borrow().last(), Some(&FsCall::Grant { root: 0 }));
    w.fs_answer(1, FsAnswer::Found);
    w.run_tasks(100);
    assert_eq!(sh.fs_calls.borrow().len(), 2, "{}", js(&mut w, "out.join()"));
    w.fs_answer(2, FsAnswer::Found);
    w.run_tasks(100);
    assert_eq!(js(&mut w, "out.join()"), "directory,true,false,a.txt,true");
    // Lo que contesta a un marco que ya salio no hace nada.
    js(&mut w, "dir.getFileHandle('b', { create: true }).then(() => out.push('tarde')); b.remove(); 1");
    w.run_tasks(100);
    let n = sh.fs_calls.borrow().len() as u32;
    w.fs_answer(n, FsAnswer::Found);
    w.run_tasks(100);
    assert_eq!(js(&mut w, "out.join()"), "directory,true,false,a.txt,true");
    // Con `sandbox` sin `allow-same-origin` la pagina no llega a el, como en Chrome.
    let sandboxed = "const s = document.createElement('iframe'); s.setAttribute('sandbox', 'allow-scripts'); document.body.append(s);
        try { s.contentWindow.FileSystemHandle; 'llega' } catch (e) { e.name }";
    assert_eq!(js(&mut w, sandboxed), "SecurityError");
}

/// `SubtleCrypto.supports` dice que si solo a lo que este navegador hace.
#[test]
fn subtle_supports() {
    let (mut w, _) = window();
    check_async(
        &mut w,
        r#"
        eq(SubtleCrypto.supports.length, 2); eq('supports' in crypto.subtle, false);
        throws(() => SubtleCrypto.supports(), 'TypeError'); throws(() => SubtleCrypto.supports('digest'), 'TypeError');
        const s = (...a) => SubtleCrypto.supports(...a) ? 't' : 'f';
        const all = list => list.map(a => s(...a)).join('');
        eq(all([['foo', 'SHA-256'], ['Digest', 'SHA-256'], ['digest', 'sha-256'], ['digest', 'MD5'], ['digest', { name: 'SHA-1' }], ['digest', {}], ['digest', 1], ['digest', null]]), 'fftftfff');
        const ops = ['encrypt', 'decrypt', 'sign', 'verify', 'digest', 'generateKey', 'deriveKey', 'deriveBits', 'importKey', 'exportKey', 'wrapKey', 'unwrapKey', 'encapsulateBits', 'getPublicKey'];
        const by = name => ops.map(o => s(o, name)).join('');
        eq(by('RSASSA-PKCS1-v1_5'), 'ffttffffftffff'); eq(by('RSA-OAEP'), 'ttffffffftttff'); eq(by('AES-GCM'), 'ffffffffttffff');
        eq(by('AES-KW'), 'ffffffffttttff'); eq(by('HMAC'), 'ffttffffftffff'); eq(by('SHA-256'), 'fffftfffffffff');
        eq(by('HKDF'), 'fffffffftfffff'); eq(by('Ed25519'), 'ffttftffttffff'); eq(by('X25519'), 'ffffftffttffff');
        const b = new Uint8Array(16);
        eq(all([['encrypt', { name: 'AES-GCM', iv: b }], ['encrypt', { name: 'AES-GCM', iv: b, tagLength: 33 }], ['encrypt', { name: 'AES-GCM', iv: new Uint8Array(0) }],
            ['encrypt', { name: 'AES-CBC', iv: new Uint8Array(3) }], ['encrypt', { name: 'AES-CTR', counter: b, length: 64 }], ['encrypt', { name: 'AES-CTR', counter: b, length: 0 }],
            ['sign', { name: 'RSA-PSS', saltLength: 32 }], ['sign', { name: 'ECDSA', hash: 'SHA-256' }], ['sign', { name: 'ECDSA', hash: 'MD5' }]]), 'tffftfttf');
        const rsa = (modulusLength, e) => ['generateKey', { name: 'RSA-PSS', modulusLength, publicExponent: new Uint8Array(e), hash: 'SHA-256' }];
        eq(all([['generateKey', { name: 'AES-GCM', length: 256 }], ['generateKey', { name: 'AES-GCM', length: 100 }], ['generateKey', { name: 'AES-KW', length: 192 }],
            ['generateKey', { name: 'HMAC', hash: 'SHA-256' }], ['generateKey', { name: 'HMAC', hash: 'SHA-256', length: 0 }], rsa(2048, [1, 0, 1]), rsa(100, [1, 0, 1]), rsa(2048, [3]),
            ['generateKey', { name: 'ECDH', namedCurve: 'P-521' }], ['generateKey', { name: 'ECDH', namedCurve: 'secp256k1' }], ['importKey', { name: 'ECDH', namedCurve: 'x' }],
            ['importKey', { name: 'HMAC', hash: 'SHA-1' }], ['importKey', 'HMAC'], ['exportKey', 'HKDF'], ['exportKey', { name: 'ECDH' }]]), 'tfttftfftfftfft');
        const pair = await crypto.subtle.generateKey({ name: 'ECDH', namedCurve: 'P-256' }, true, ['deriveBits']);
        const x = await crypto.subtle.generateKey('X25519', true, ['deriveBits']);
        const H = { name: 'HKDF', hash: 'SHA-256', salt: b, info: b };
        const P = { name: 'PBKDF2', hash: 'SHA-256', salt: b, iterations: 1000 };
        const E = { name: 'ECDH', public: pair.publicKey };
        const lengths = a => [undefined, null, 0, 7, 8, 256, 512, 65536].map(l => s('deriveBits', a, l)).join('');
        eq(lengths(H), 'fftftttf'); eq(lengths(P), 'fftftttt'); eq(lengths(E), 'ttttttff');
        eq(lengths({ name: 'X25519', public: x.publicKey }), 'ttttttff');
        eq(s('deriveBits', { ...P, iterations: 0 }, 8) + s('deriveBits', { name: 'ECDH' }, 8) + s('deriveBits', { name: 'ECDH', public: x.publicKey }, 8) + s('deriveBits', { name: 'ECDH', public: pair.privateKey }, 8), 'ffff');
        const derived = [{ name: 'AES-GCM', length: 128 }, { name: 'AES-GCM', length: 100 }, 'AES-GCM', { name: 'HMAC', hash: 'SHA-256' }, { name: 'HMAC', hash: 'SHA-512' }, 'HKDF', 'PBKDF2', 'SHA-256', { name: 'ECDSA', namedCurve: 'P-256' }];
        const keys = a => derived.map(d => s('deriveKey', a, d)).join('') + s('deriveKey', a);
        eq(keys(H), 'tffttfffff'); eq(keys(E), 'tffffttfft');
        const wrap = (op, w) => derived.map(d => s(op, w, d)).join('') + s(op, w);
        eq(wrap('wrapKey', 'AES-KW'), 'tttttffftt'); eq(wrap('unwrapKey', 'AES-KW'), 'tttttttftt');
        "#,
    );
}

/// `textStream()` da el cuerpo como texto UTF-8 en un flujo.
#[test]
fn text_stream_of_a_body() {
    let (mut w, _) = window();
    check_async(
        &mut w,
        r#"
        const read = async s => { const out = []; for await (const c of s) out.push(typeof c + ':' + c); return out.join() };
        eq(Response.prototype.textStream.length, 0); eq(typeof Request.prototype.textStream, 'function'); eq(typeof Blob.prototype.textStream, 'function');
        const r = new Response('h\u00e9llo');
        const s = r.textStream();
        eq(s instanceof ReadableStream, true); eq(r.bodyUsed, true);
        eq(await read(s), 'string:h\u00e9llo');
        const again = f => { try { f() } catch (e) { return e.message } return 'nada' };
        eq(again(() => r.textStream()), "Failed to execute 'textStream' on 'Response': body stream already read");
        const n = new Response(null);
        eq(await read(n.textStream()), ''); eq(n.bodyUsed, false); eq(await read(n.textStream()), '');
        eq(await read(new Response(new Uint8Array([0xEF, 0xBB, 0xBF, 65, 0xC3])).textStream()), 'string:A,string:\ufffd');
        eq(await read(new Response(new Uint8Array([233]), { headers: { 'content-type': 'text/plain;charset=latin1' } }).textStream()), 'string:\ufffd');
        eq(await read(new Request('/x', { method: 'POST', body: 'abc' }).textStream()), 'string:abc');
        const l = new Response('x'); l.body.getReader();
        eq(again(() => l.textStream()), "Failed to execute 'textStream' on 'Response': body stream is locked");
        eq(again(() => Response.prototype.textStream.call({})), 'Illegal invocation');
        const chunks = list => new Response(new ReadableStream({ start(c) { for (const v of list) c.enqueue(v); c.close() } }));
        eq(await read(chunks([new Uint8Array([226, 130]), new Uint8Array([172])]).textStream()), 'string:\u20ac');
        let failed = 'no';
        try { await read(chunks(['s']).textStream()) } catch (e) { failed = e.name }
        eq(failed, 'TypeError');
        "#,
    );
}

/// El tercer argumento de `supports` es una longitud solo si es un numero, `null` o falta (las
/// dos firmas de WebIDL), y `Blob` tiene `textStream()` como los cuerpos.
#[test]
fn subtle_supports_overloads_and_blob_text_stream() {
    let (mut w, _) = window();
    check_async(
        &mut w,
        r#"
        const H = { name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(1), info: new Uint8Array(1) };
        // Un booleano es un algoritmo (no la longitud 1), y no hay ninguno que se llame asi.
        eq([SubtleCrypto.supports('deriveBits', H, 8), SubtleCrypto.supports('deriveBits', H, true)].join(), 'true,false');
        eq(SubtleCrypto.supports('digest', 'SHA-256', true), true);
        throws(() => SubtleCrypto.supports('deriveBits', H, -1), 'TypeError');
        throws(() => SubtleCrypto.supports('deriveBits', H, Infinity), 'TypeError');

        eq(Blob.prototype.textStream.length, 0);
        const out = [];
        for await (const c of new Blob(['h\u00e9', new Uint8Array([226, 130, 172])]).textStream()) out.push(c);
        eq(out.join(''), 'h\u00e9\u20ac');
        "#,
    );
}

/// `OffscreenCanvasRenderingContext2D` es `[Exposed=(Window,Worker)]`.
#[test]
fn offscreen_context_interface_in_the_window() {
    let shared = Rc::new(Shared { seed: Cell::new(1), ..Default::default() });
    shared.canvas.set(true);
    let html = "<!DOCTYPE html><html><head></head><body></body></html>";
    let (mut w, _) = window_with_shared(html, WindowOptions { url: "https://example.test/".into(), ..Default::default() }, shared);
    check(
        &mut w,
        r#"
        const x = new OffscreenCanvas(2, 2).getContext('2d');
        eq(typeof OffscreenCanvasRenderingContext2D, 'function');
        eq(Object.getPrototypeOf(x), OffscreenCanvasRenderingContext2D.prototype);
        eq(x instanceof CanvasRenderingContext2D, false);
        // Sin `CanvasUserInterface`, y `commit()` ya no esta en HTML.
        eq(['drawFocusIfNeeded', 'commit'].filter(n => n in x).join(), '');
        eq('drawFocusIfNeeded' in CanvasRenderingContext2D.prototype, true);
        "#,
    );
}
