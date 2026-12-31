//! Workers a traves del motor: hilos propios, red por el anfitrion de la pagina.
#![forbid(unsafe_code)]

mod common;
use common::*;
use std::time::{Duration, Instant};

fn wait_title(t: &mut Test, want: &str) {
    let end = Instant::now() + Duration::from_secs(20);
    while t.host.titles.last().map(String::as_str) != Some(want) {
        assert!(Instant::now() < end, "titulos {:?}, consola {:?}", t.host.titles, t.host.console);
        t.serve();
        // Reloj manual: la pagina ve pasar 2 ms en cada vuelta (sus temporizadores avanzan).
        t.tick(2);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn worker_con_red_del_motor() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/w.js", "text/javascript", "importScripts('lib.js'); onmessage = async e => { const r = await fetch('n.txt'); postMessage(doble(e.data) + ':' + await r.text() + ':' + crypto.getRandomValues(new Uint8Array(2)).length + ':' + new Date(0).getTimezoneOffset()); };");
    t.resource("https://example.test/dir/lib.js", "text/javascript", "function doble(x) { return 2 * x; }");
    t.resource("https://example.test/dir/n.txt", "text/plain", "siete");
    t.load("<!DOCTYPE html><script>const w = new Worker('w.js'); w.onmessage = e => { document.title = e.data; }; w.postMessage(21);</script>");
    wait_title(&mut t, "42:siete:2:-60");
    assert!(t.urls().contains(&"https://example.test/dir/n.txt"), "{:?}", t.urls());
}

/// `timeOrigin + performance.now()` de un worker da la fecha: su reloj cuenta desde que lo crean,
/// tarde lo que tarde su hilo en arrancar.
#[test]
fn the_clock_of_a_worker_agrees_with_the_date() {
    let mut t = Test::scripted();
    // Los dos relojes empiezan en lecturas distintas: lo que pase entre ellas (el equipo cargado) es margen.
    let began = Instant::now();
    t.system_clock();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64;
    let slack = 3 + began.elapsed().as_millis();
    t.script.as_mut().unwrap().time_origin_ms = now;
    let script = t.script.clone();
    t.page.load_document(&mut t.host, &common::head("https://example.test/", "text/html"), script);
    // La fecha se lee entre dos lecturas del reloj: tarde lo que tarde la maquina, cae entre ellas.
    let html = "<!DOCTYPE html><script>const read = 'const c = () => performance.timeOrigin + performance.now(), a = c(), d = Date.now(), b = c();\
        postMessage(a - SLACK <= d && d <= b + SLACK ? \\'si\\' : [d - a, d - b].join())';\
        new Worker(URL.createObjectURL(new Blob([read]))).onmessage = e => { document.title = e.data; };</script>";
    t.page.document_data(&mut t.host, html.replace("SLACK", &slack.to_string()).as_bytes());
    t.page.document_end(&mut t.host, false);
    let end = Instant::now() + Duration::from_secs(20);
    while t.host.titles.is_empty() {
        assert!(Instant::now() < end, "consola {:?}", t.host.console);
        t.serve();
        t.tick(2);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(t.host.titles.last().map(String::as_str), Some("si"));
}

#[test]
fn worker_colgado_se_termina() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><script>window.w = new Worker(URL.createObjectURL(new Blob(['postMessage(1); for (;;) {}']))); w.onmessage = () => { w.terminate(); document.title = 'fin'; };</script>");
    wait_title(&mut t, "fin");
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

/// El script principal de un worker sale como tal (`worker-src`, no `script-src`), con las
/// listas de `worker-src` para sus redirecciones: el navegador lo juzga con su directiva.
#[test]
fn worker_script_goes_out_as_a_worker() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'self' 'unsafe-inline'; worker-src https://w.test 'self'".into())];
    t.resource("https://example.test/dir/w.js", "text/javascript", "postMessage('hola')");
    t.load("<!DOCTYPE html><script>const w = new Worker('w.js'); w.onmessage = e => { document.title = e.data; };</script>");
    wait_title(&mut t, "hola");
    let (id, req) = t.host.requests.iter().find(|r| r.1.url == "https://example.test/dir/w.js").cloned().expect("pedido");
    assert_eq!(req.destination, sillar_engine::host::Destination::Worker);
    assert_eq!(t.host.csp_src.get(&id), Some(&vec![vec!["https://w.test".to_string(), "'self'".to_string()]]));
}

/// Worker de modulo: el principal y sus `import` estaticos los rige `worker-src` (y salen como
/// worker, con sus listas); un `import()` dinamico, `script-src`.
#[test]
fn module_worker_graph_uses_worker_src() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'unsafe-inline' https://s.test; worker-src 'self'".into())];
    t.resource("https://example.test/dir/m.js", "text/javascript", "import { x } from './dep.js'; import('./dyn.js').then(() => 'si', () => 'no').then(a => import('https://s.test/d.js').then(m => postMessage(x + ':' + a + ':' + m.y), e => postMessage('fallo ' + e)));");
    t.resource("https://example.test/dir/dep.js", "text/javascript", "export const x = 'dep';");
    // El `import()` lo rige la CSP propia del worker (la de su respuesta).
    let own = vec![("Content-Security-Policy".to_string(), "script-src https://s.test".to_string())];
    t.host.resource_headers.insert("https://example.test/dir/m.js".into(), own);
    t.resource("https://example.test/dir/dyn.js", "text/javascript", "export const z = 1;");
    t.resource("https://s.test/d.js", "text/javascript", "export const y = 'd';");
    t.load("<!DOCTYPE html><script>const w = new Worker('m.js', { type: 'module' }); w.onmessage = e => { document.title = e.data; };</script>");
    wait_title(&mut t, "dep:no:d");
    let find = |t: &Test, u: &str| t.host.requests.iter().find(|r| r.1.url == u).cloned();
    for u in ["https://example.test/dir/m.js", "https://example.test/dir/dep.js"] {
        let (id, req) = find(&t, u).expect(u);
        assert_eq!(req.destination, sillar_engine::host::Destination::Worker, "{u}");
        assert_eq!(t.host.csp_src.get(&id), Some(&vec![vec!["'self'".to_string()]]), "{u}");
    }
    assert!(find(&t, "https://example.test/dir/dyn.js").is_none());
    let (_, d) = find(&t, "https://s.test/d.js").expect("d.js");
    assert_eq!(d.destination, sillar_engine::host::Destination::Script);
}

/// Las redirecciones del grafo de un worker de modulo se juzgan con `worker-src` (que niega
/// otro servidor que `script-src` admite): en el navegador, con las listas de la peticion, y en
/// el renderer, tambien si el navegador no lo hiciera (las listas que lleva la peticion las mira
/// `module_worker_graph_uses_worker_src`).
#[test]
fn module_worker_redirects_use_worker_src() {
    for browser in [true, false] {
        let mut t = Test::scripted();
        t.host.no_browser_csp = !browser;
        t.headers = vec![("Content-Security-Policy".into(), "script-src 'unsafe-inline' https://s.test; worker-src 'self'".into())];
        t.resource("https://s.test/r.js", "text/javascript", "export const b = 2;");
        t.host.redirects.insert("https://example.test/dir/r.js".into(), "https://s.test/r.js".into());
        t.resource("https://example.test/dir/m2.js", "text/javascript", "import './r.js'; postMessage('cargado');");
        t.load("<!DOCTYPE html><script>const w = new Worker('m2.js', { type: 'module' }); w.onmessage = e => { document.title = e.data; }; w.onerror = () => { document.title = 'error'; };</script>");
        wait_title(&mut t, "error");
        // El aviso del navegador no llega aun a la consola del worker: solo se mira el del renderer.
        if !browser {
            assert!(t.errors().iter().any(|e| e.contains("worker-src")), "{:?}", t.errors());
        }
    }
}

/// Las redirecciones de las peticiones de un worker que corta el navegador (con las listas que
/// recibio: `worker-src` para el grafo de un modulo, `connect-src` para `fetch`) se avisan en la
/// consola del documento. El renderer no las ve: si las listas fueran otras, cargarian.
#[test]
fn browser_cut_worker_redirects_are_reported() {
    let mut t = Test::scripted();
    t.host.no_renderer_csp = true;
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'unsafe-inline' https://s.test; worker-src 'self'; connect-src 'self'".into())];
    t.resource("https://example.test/dir/m.js", "text/javascript", "import './r.js'; postMessage('cargado');");
    t.resource("https://s.test/r.js", "text/javascript", "export const b = 2;");
    t.host.redirects.insert("https://example.test/dir/r.js".into(), "https://s.test/r.js".into());
    t.resource("https://example.test/dir/c.js", "text/javascript", "fetch('d.txt').then(() => postMessage('leido'), () => postMessage('cortado'));");
    // El worker clasico se rige por la CSP de su respuesta.
    t.host.resource_headers.insert("https://example.test/dir/c.js".into(), vec![("Content-Security-Policy".into(), "connect-src 'self'".into())]);
    t.resource("https://c.test/d.txt", "text/plain", "x");
    t.host.redirects.insert("https://example.test/dir/d.txt".into(), "https://c.test/d.txt".into());
    t.load(
        "<!DOCTYPE html><script>const log = [];\
         const m = new Worker('m.js', { type: 'module' }); m.onmessage = e => log.push(e.data); m.onerror = () => log.push('error');\
         const c = new Worker('c.js'); c.onmessage = e => log.push(e.data);\
         const done = () => { if (log.length === 2) document.title = log.sort().join(); else setTimeout(done, 5); }; done();</script>",
    );
    wait_title(&mut t, "cortado,error");
    let errors = t.errors();
    assert!(errors.iter().any(|e| e.contains("'https://example.test/dir/r.js'") && e.contains("\"worker-src\"")), "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("'https://example.test/dir/d.txt'") && e.contains("\"connect-src\"")), "{errors:?}");
}

/// Con `'strict-dynamic'` en la lista que rige los workers (aqui `script-src`, sin `worker-src`),
/// un worker se admite: no lo inserta el parser (CSP3). Su script sale sin listas de redireccion.
#[test]
fn strict_dynamic_admits_workers() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'nonce-x' 'strict-dynamic'".into())];
    t.resource("https://example.test/dir/w.js", "text/javascript", "postMessage('hola')");
    t.resource("https://example.test/dir/m.js", "text/javascript", "import './dep.js'; postMessage('modulo')");
    t.resource("https://example.test/dir/dep.js", "text/javascript", "");
    t.load(
        "<!DOCTYPE html><script nonce=x>const log = []; for (const [u, o] of [['w.js', {}], ['m.js', { type: 'module' }]]) \
         new Worker(u, o).onmessage = e => { log.push(e.data); if (log.length === 2) document.title = log.sort().join(); };</script>",
    );
    wait_title(&mut t, "hola,modulo");
    for u in ["w.js", "m.js", "dep.js"] {
        let (id, _) = t.host.requests.iter().find(|r| r.1.url.ends_with(u)).cloned().expect(u);
        assert_eq!(t.host.csp_src.get(&id).map(|l| l.len()).unwrap_or(0), 0, "{u}");
    }
}

/// Un worker de modulo creado desde `blob:` tambien juzga sus `import` estaticos con `worker-src`.
#[test]
fn blob_module_worker_imports_use_worker_src() {
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'unsafe-inline' https://s.test; worker-src 'self' blob:".into())];
    t.resource("https://s.test/dep.js", "text/javascript", "export const x = 1;");
    t.load(
        "<!DOCTYPE html><script>const src = \"import 'https://s.test/dep.js'; postMessage('cargado');\";\
         const w = new Worker(URL.createObjectURL(new Blob([src], { type: 'text/javascript' })), { type: 'module' });\
         w.onmessage = e => { document.title = e.data; }; w.onerror = () => { document.title = 'error'; };</script>",
    );
    wait_title(&mut t, "error");
    assert!(t.errors().iter().any(|e| e.contains("https://s.test/dep.js") && e.contains("worker-src")), "{:?}", t.errors());
}

/// Un worker de red se rige por la CSP de la respuesta de su script principal, no por la del
/// documento: la suya puede negar lo que el documento permite, y al reves; clasico y de modulo.
/// Uno de `blob:` hereda la del documento.
#[test]
fn network_workers_have_their_own_csp() {
    let own = |doc: &str, worker: Option<&str>, kind: &str| {
        let mut t = Test::scripted();
        t.headers = vec![("Content-Security-Policy".into(), doc.into())];
        t.resource("https://example.test/dir/w.js", "text/javascript", "fetch('n.txt').then(r => r.text(), () => 'negado').then(t => postMessage(t));");
        if let Some(w) = worker {
            t.host.resource_headers.insert("https://example.test/dir/w.js".into(), vec![("Content-Security-Policy".into(), w.into())]);
        }
        t.resource("https://example.test/dir/n.txt", "text/plain", "leido");
        t.load(&format!("<!DOCTYPE html><script>new Worker('w.js', {{ type: '{kind}' }}).onmessage = e => {{ document.title = e.data; }};</script>"));
        let end = std::time::Instant::now() + Duration::from_secs(20);
        while !t.host.titles.last().is_some_and(|s| s == "leido" || s == "negado") && std::time::Instant::now() < end {
            t.serve();
            t.tick(0);
            std::thread::sleep(Duration::from_millis(2));
        }
        t.host.titles.last().cloned().unwrap_or_default()
    };
    for kind in ["classic", "module"] {
        assert_eq!(own("script-src 'self' 'unsafe-inline'", Some("connect-src 'none'"), kind), "negado", "{kind}: la suya niega");
        assert_eq!(own("script-src 'self' 'unsafe-inline'; connect-src 'none'", None, kind), "leido", "{kind}: la suya permite");
    }
    // `blob:` hereda la del documento.
    let mut t = Test::scripted();
    t.headers = vec![("Content-Security-Policy".into(), "script-src 'self' 'unsafe-inline'; worker-src blob:; connect-src 'none'".into())];
    t.resource("https://example.test/dir/n.txt", "text/plain", "leido");
    t.load(
        "<!DOCTYPE html><script>const src = \"fetch('https://example.test/dir/n.txt').then(r => r.text(), () => 'negado').then(t => postMessage(t));\";\
         new Worker(URL.createObjectURL(new Blob([src]))).onmessage = e => { document.title = e.data; };</script>",
    );
    wait_title(&mut t, "negado");
}

/// En un worker, `eval` y `Function` miran su politica: la de la respuesta de su script o, si es de
/// `blob:`, la del documento.
#[test]
fn eval_en_un_worker_sigue_su_csp() {
    const SRC: &str = "const out = []; for (const f of [() => eval('1'), () => Function('return 1')(), () => new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]))]) { try { f(); out.push('ran'); } catch (e) { out.push(e.name); } } postMessage(out.join());";
    for (document, own, blob, out) in [
        ("script-src 'unsafe-inline'; worker-src blob:", None, true, "EvalError,EvalError,CompileError"),
        ("script-src 'unsafe-inline' 'unsafe-eval'; worker-src blob:", None, true, "ran,ran,ran"),
        ("script-src 'self' 'unsafe-inline'", Some("script-src 'none'"), false, "EvalError,EvalError,CompileError"),
        ("script-src 'self' 'unsafe-inline'", None, false, "ran,ran,ran"),
    ] {
        let mut t = Test::scripted();
        t.headers = vec![("Content-Security-Policy".into(), document.into())];
        t.resource("https://example.test/dir/w.js", "text/javascript", SRC);
        if let Some(policy) = own {
            t.host.resource_headers.insert("https://example.test/dir/w.js".into(), vec![("Content-Security-Policy".into(), policy.into())]);
        }
        let url = if blob { "URL.createObjectURL(new Blob([source.textContent]))" } else { "'w.js'" };
        t.load(&format!(
            "<!DOCTYPE html><script type=text/plain id=source>{SRC}</script><script>new Worker({url}).onmessage = e => {{ document.title = e.data; }};</script>"
        ));
        wait_title(&mut t, out);
    }
}

/// Un worker aplica la `require-trusted-types-for` de la respuesta de su script.
#[test]
fn trusted_types_en_un_worker() {
    const SRC: &str = "const p = trustedTypes.createPolicy('p', { createScript: s => s, createScriptURL: s => s }); const out = []; for (const f of [() => importScripts('x.js'), () => setTimeout('1', 0), () => eval('1'), () => importScripts(p.createScriptURL('x.js')), () => setTimeout(p.createScript('1'), 0), () => eval(p.createScript('1')), () => Function('return 1'), () => new Function('a', 'return a'), () => Function(p.createScript('return 1'))(), () => setInterval('1', 0), () => clearInterval(setInterval(p.createScript('1'), 1000))]) { try { f(); out.push('ran'); } catch (e) { out.push(e.name); } } postMessage(out.join());";
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/w.js", "text/javascript", SRC);
    t.resource("https://example.test/dir/x.js", "text/javascript", "");
    t.host
        .resource_headers
        .insert("https://example.test/dir/w.js".into(), vec![("Content-Security-Policy".into(), "require-trusted-types-for 'script'".into())]);
    t.load("<!DOCTYPE html><script>new Worker('w.js').onmessage = e => { document.title = e.data; };</script>");
    wait_title(&mut t, "TypeError,TypeError,EvalError,ran,ran,ran,EvalError,EvalError,ran,TypeError,ran");
}

/// El ambito de un worker tiene la forma del de Chrome: los miembros de su interfaz y las
/// interfaces en el propio global, los que comparte con la ventana en `WorkerGlobalScope.prototype`,
/// y `WorkerNavigator` sin lo que solo tiene `Navigator`.
#[test]
fn a_worker_scope_has_its_members_where_chrome_has_them() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><script>const code = `\
         const W = WorkerGlobalScope.prototype, own = k => Object.prototype.hasOwnProperty.call(self, k);\
         const out = [['name','onmessage','close','postMessage','IDBFactory','BroadcastChannel','CacheStorage','Permissions'].every(own),\
           ['setTimeout','clearInterval','fetch','structuredClone','indexedDB','caches','scheduler'].every(k => !own(k) && Object.getOwnPropertyDescriptor(W, k).enumerable),\
           Object.getOwnPropertyNames(DedicatedWorkerGlobalScope.prototype).join(),\
           ['vendor','vendorSub','productSub'].filter(k => k in navigator).join(),\
           typeof indexedDB.open, typeof caches.open, own('indexedDB') || own('caches'), typeof IDBKeyRange.only];\
         navigator.permissions.query({ name: 'geolocation' }).then(s => postMessage(out.concat(s.state).join('|')));`;\
         new Worker(URL.createObjectURL(new Blob([code]))).onmessage = e => { document.title = e.data; };</script>",
    );
    wait_title(&mut t, "true|true|constructor||function|function|false|function|prompt");
}

/// Lo que un worker manda despues de `close()` en la misma tarea, y en sus microtareas, llega; sus
/// temporizadores ya no corren.
#[test]
fn a_closing_worker_still_delivers_what_its_task_posts() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><script>const code = 'postMessage(1); close(); postMessage(2); setTimeout(() => postMessage(3));\
         Promise.resolve().then(() => postMessage(4));'; const got = [];\
         new Worker(URL.createObjectURL(new Blob([code]))).onmessage = e => { got.push(e.data); if (e.data === 4) document.title = got.join(); };</script>",
    );
    wait_title(&mut t, "1,2,4");
}

/// Un worker tiene sus propias fuentes (`self.fonts`, `FontFace`): sus lienzos miden con ellas, sin
/// verlas el documento, y las pide como fuentes, con CORS y la direccion de su script de referente.
#[test]
fn a_worker_loads_its_own_fonts() {
    const SRC: &str = "const cv = f => { const c = new OffscreenCanvas(10, 10).getContext('2d'); c.font = f; return c.measureText('iiiiiiiiii').width.toFixed(1); };\
        (async () => {\
        const out = [cv('20px W') === '110.0', self.fonts.status, self.fonts.size];\
        const done = []; self.fonts.onloadingdone = e => done.push(e.fontfaces.length);\
        const f = new FontFace('W', 'url(m.ttf)'); self.fonts.add(f); out.push(f.status, self.fonts.size, self.fonts.check('20px W'));\
        await f.load(); await self.fonts.ready; out.push(f.status, self.fonts.check('20px W'), cv('20px W'));\
        self.fonts.delete(f); out.push(cv('20px W') === '110.0'); self.fonts.add(f); out.push(cv('20px W'));\
        const b = new FontFace('B', await (await fetch('m.ttf')).arrayBuffer()); self.fonts.add(b); await b.loaded; out.push(b.status, cv('20px B'));\
        const l = new FontFace('L', 'url(m.ttf?l)'); self.fonts.add(l); out.push((await self.fonts.load('20px L')).length, l.status);\
        self.fonts.add(new FontFace('H', 'url(m.ttf?h)')); out.push(cv('20px H') === '110.0');\
        while (cv('20px H') !== '110.0') await new Promise(r => setTimeout(r, 5));\
        out.push(await new FontFace('N', 'url(no.ttf), url(m.ttf?n)').load().then(x => x.status, e => e.name));\
        out.push(await new FontFace('X', 'url(no.ttf)').load().then(() => 'ok', e => e.name));\
        out.push(done.length > 0, self.fonts.status); postMessage(out.join()); })().catch(e => postMessage(String(e)));";
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let Ok(mono) = std::fs::read(dir.join("consola.ttf")) else {
        eprintln!("omitida: sin Consolas en el sistema");
        return;
    };
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/w.js", "text/javascript", SRC);
    for name in ["m.ttf", "m.ttf?l", "m.ttf?h", "m.ttf?n"] {
        t.resource(&format!("https://example.test/dir/{name}"), "font/ttf", &mono);
    }
    t.load("<!DOCTYPE html><script>new Worker('w.js').onmessage = e => { document.title = e.data; };</script>");
    wait_title(&mut t, "false,loaded,0,unloaded,1,false,loaded,true,110.0,false,110.0,loaded,110.0,1,loaded,false,loaded,NetworkError,true,loaded");
    assert_eq!(t.js("[document.fonts.size, document.fonts.check('20px W')].join()"), "0,true");
    let req = &t.host.requests.iter().find(|r| r.1.url.ends_with("/dir/m.ttf")).expect("pedida").1;
    assert_eq!(req.destination, sillar_engine::host::Destination::Font);
    assert_eq!(req.mode, sillar_engine::host::RequestMode::Cors);
    assert_eq!(req.credentials, sillar_engine::host::Credentials::SameOrigin);
    assert_eq!(req.referrer.as_deref(), Some("https://example.test/dir/w.js"));
}

/// Las fuentes de un worker las rige el `font-src` de la respuesta de su script, tambien en cada
/// redireccion.
#[test]
fn worker_fonts_follow_its_font_src() {
    const SRC: &str = "(async () => { const out = [];\
        addEventListener('securitypolicyviolation', e => out.push(e.effectiveDirective));\
        for (const u of ['m.ttf', 'https://fonts.test/a.ttf', 'https://fonts.test/r.ttf']) \
            out.push(await new FontFace('F', `url(${u})`).load().then(x => x.status, e => e.name));\
        postMessage(out.join()); })();";
    let dir = std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts");
    let Ok(mono) = std::fs::read(dir.join("consola.ttf")) else {
        eprintln!("omitida: sin Consolas en el sistema");
        return;
    };
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/w.js", "text/javascript", SRC);
    let policy = vec![("Content-Security-Policy".to_string(), "font-src https://fonts.test".to_string())];
    t.host.resource_headers.insert("https://example.test/dir/w.js".into(), policy);
    for url in ["https://example.test/dir/m.ttf", "https://fonts.test/a.ttf", "https://other.test/o.ttf"] {
        t.resource(url, "font/ttf", &mono);
    }
    t.host.redirects.insert("https://fonts.test/r.ttf".into(), "https://other.test/o.ttf".into());
    t.load("<!DOCTYPE html><script>new Worker('w.js').onmessage = e => { document.title = e.data; };</script>");
    // El aviso de la redireccion lo recibe el documento dueno, como el de un `fetch` del worker.
    wait_title(&mut t, "font-src,NetworkError,loaded,NetworkError");
    let asked: Vec<&str> = t.urls().into_iter().filter(|u| u.ends_with(".ttf")).collect();
    assert_eq!(asked, ["https://fonts.test/a.ttf", "https://fonts.test/r.ttf"]);
}

/// En un worker estan, y sirven, las interfaces de lo que ya hace: `bitmaprenderer`, el evento
/// de CSP y los tipos de Trusted Types.
#[test]
fn worker_interfaces_of_what_it_does() {
    const SRC: &str = "const out = [];\
        const o = new OffscreenCanvas(4, 4), r = o.getContext('bitmaprenderer'), s = new OffscreenCanvas(2, 3); s.getContext('2d');\
        r.transferFromImageBitmap(s.transferToImageBitmap()); const b = o.transferToImageBitmap();\
        out.push(r instanceof ImageBitmapRenderingContext, b.width + 'x' + b.height);\
        const p = trustedTypes.createPolicy('p', { createHTML: x => x, createScript: x => x, createScriptURL: x => x });\
        out.push(p instanceof TrustedTypePolicy, p.createHTML('') instanceof TrustedHTML, p.createScript('') instanceof TrustedScript, p.createScriptURL('') instanceof TrustedScriptURL, trustedTypes instanceof TrustedTypePolicyFactory);\
        addEventListener('securitypolicyviolation', e => { out.push(e instanceof SecurityPolicyViolationEvent, e.effectiveDirective, new SecurityPolicyViolationEvent('x', { violatedDirective: 'y', effectiveDirective: 'y', documentURI: '', blockedURI: '', originalPolicy: '', disposition: 'enforce', statusCode: 0 }).violatedDirective); postMessage(out.join()); });\
        try { eval('1'); } catch (e) { out.push(e.name); }";
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/w.js", "text/javascript", SRC);
    t.host.resource_headers.insert("https://example.test/dir/w.js".into(), vec![("Content-Security-Policy".into(), "script-src 'self'".into())]);
    t.load("<!DOCTYPE html><script>new Worker('w.js').onmessage = e => { document.title = e.data; };</script>");
    wait_title(&mut t, "true,2x3,true,true,true,true,true,EvalError,true,script-src,y");
}

/// Sin otro hilo que la corte, `generateKey` no genera RSA de mas de 4096 bits, y
/// `SubtleCrypto.supports` contesta lo mismo.
#[test]
fn supports_answers_what_generate_key_does_in_a_worker() {
    let mut t = Test::scripted();
    t.resource(
        "https://example.test/dir/k.js",
        "text/javascript",
        "const rsa = modulusLength => ({ name: 'RSA-PSS', modulusLength, publicExponent: new Uint8Array([1, 0, 1]), hash: 'SHA-256' });
         const said = [4096, 4160, 8192].map(b => SubtleCrypto.supports('generateKey', rsa(b)));
         crypto.subtle.generateKey(rsa(4160), false, ['sign']).then(() => 'par', e => e.name).then(r => postMessage(said.join() + ' ' + r));",
    );
    t.load("<!DOCTYPE html><script>new Worker('k.js').onmessage = e => { document.title = e.data; };</script>");
    wait_title(&mut t, "true,false,false OperationError");
}
