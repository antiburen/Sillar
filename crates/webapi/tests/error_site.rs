//! El sitio de un error (`filename`, `lineno`, `colno`) y los guiones de otro origen sin CORS,
//! de los que la pagina no puede saber nada ("muted errors").
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;
use std::rc::Rc;

/// Recoge lo que llega a `onerror` y a `unhandledrejection`.
const LOG: &str = "<script>var log = [], rejected = [];
onerror = (m, f, l, c, e) => { log.push([m, f.replace('https://', ''), l, c, e === null ? 'null' : typeof e].join(',')); };
onunhandledrejection = e => rejected.push(String(e.reason));
</script>";

/// Carga `html` y sirve cada guion externo con su tipo de respuesta.
fn load(html: &str, files: &[(&str, &str, &str)]) -> (Window, Rc<Shared>) {
    let shared = Rc::new(Shared::default());
    let mut parser = sillar_html::Parser::new(sillar_html::ParserOptions::default());
    parser.feed_str(&format!("{LOG}{html}"));
    parser.finish();
    let opts = WindowOptions { url: "https://example.test/p".into(), ..Default::default() };
    let mut w = Window::with_parser(Box::new(TestHost(shared.clone())), opts, parser).unwrap();
    let mut served = 0;
    let mut serve = |w: &mut Window| {
        let reqs: Vec<(RequestId, FetchRequest)> = shared.fetches.borrow()[served..].to_vec();
        served += reqs.len();
        for (id, r) in reqs {
            let Some(&(_, kind, src)) = files.iter().find(|f| f.0 == r.url) else {
                w.fetch_finished(id, false);
                continue;
            };
            let head = ResponseHead {
                url: r.url.clone(),
                status: 200,
                status_text: "OK".into(),
                headers: vec![("content-type".into(), "text/javascript".into())],
                response_type: kind.into(),
                redirected: false,
            };
            w.fetch_response(id, &head);
            w.fetch_data(id, src.as_bytes());
            w.fetch_finished(id, true);
        }
    };
    loop {
        let event = w.parser().unwrap().run();
        match event {
            sillar_html::ParseEvent::Script(n) => {
                if w.parser_script(n) == ScriptOutcome::Blocking {
                    serve(&mut w);
                    assert!(w.blocking_script_ready());
                    w.run_blocking_script();
                }
                w.parser().unwrap().script_finished();
            }
            sillar_html::ParseEvent::Done => break,
            _ => {}
        }
    }
    w.finish_parsing();
    for _ in 0..5 {
        serve(&mut w);
        w.run_tasks(100);
    }
    (w, shared)
}

#[test]
fn every_thrown_value_has_the_place_where_it_was_thrown() {
    let (mut w, _) = load(
        "<script>\nthrow 'x';\n</script>
<script>\n  throw {a: 1};\n</script>
<script>\n\n document.querySelector('<<');\n</script>
<script>JSON.parse('{');</script>
<script>var a = new Array(-1);</script>
<script>[].reduce(function () {});</script>
<script>function thrower() {\n throw 7;\n}\ntry { thrower(); } finally { var ran = 1; }</script>
<script>[1].forEach(function () {\n    throw null;\n});</script>
<script>try { throw 1; } catch (e) {}\nsetTimeout(function () {\n throw 1;\n});</script>
<script>new Promise((ok, no) => {\n no('r');\n});</script>",
        &[],
    );
    let got = js(&mut w, "log.map(l => l.split(',').slice(1, 4).join()).join(' ')");
    let p = "example.test/p";
    let want = [(5, 1), (8, 3), (12, 11), (14, 14), (15, 17), (16, 12), (18, 2), (22, 5), (26, 2)].map(|(l, c)| format!("{p},{l},{c}")).join(" ");
    assert_eq!(got, want, "{}", js(&mut w, "log.join(' | ')"));
    assert_eq!(js(&mut w, "rejected.join()"), "r");
}

#[test]
fn an_on_attribute_is_of_the_document_and_counts_its_own_lines() {
    let (mut w, _) = load(
        "<div id=d onclick=\"var a = 1;\n null.x\"></div><div id=s onclick='{'></div>
<script>var st; d.click(); s.click(); addEventListener('error', e => st = e.error.stack); d.click();</script>",
        &[],
    );
    let got = js(&mut w, "log.map(l => l.split(',').slice(-4, -2).join()).join(' ')");
    assert_eq!(got, "example.test/p,2 example.test/p,2 example.test/p,2", "{}", js(&mut w, "log.join(' | ')"));
    assert_eq!(js(&mut w, "st.includes('https://example.test/p:2:') && !st.includes('<function>')"), "true", "{}", js(&mut w, "st"));
}

const THROWS: &[(&str, &str)] = &[
    ("https://cdn.test/a.js", "throw new Error('secret');"),
    ("https://cdn.test/b.js", "throw 'secret';"),
    ("https://cdn.test/c.js", "var secret = ;"),
    ("https://cdn.test/d.js", "document.querySelector('secret<<');"),
    ("https://cdn.test/e.js", "setTimeout(function () { null.secret; }); eval('secret_name()');"),
    ("https://cdn.test/f.js", "Promise.reject('secret'); (async function () { throw 'secret'; })(); Promise.resolve().then(function () { throw 'secret'; });"),
    ("https://cdn.test/g.js", "function fromCdn() { throw new TypeError('secret'); } new Function('throw 2')();"),
    // Texto de temporizadores, codigo que el evalua y rechazos que solo se heredan.
    (
        "https://cdn.test/h.js",
        "setTimeout('throw \\'secret\\''); setTimeout('secret_fn()'); setTimeout(new Function('null.secret'));
Promise.reject('secret').then(function () {});
Promise.resolve().then(function () { return Promise.reject('secret'); });
Promise.all([Promise.reject('secret')]);
(async function () { await Promise.reject('secret'); })();
try { throw 'same'; } catch (e) {}
eval('var secret x');",
    ),
];

fn throwing_page(kind: &'static str) -> (Window, Rc<Shared>) {
    let tags: String = THROWS.iter().map(|f| format!("<script src=\"{}\"></script>", f.0)).collect();
    let files: Vec<(&str, &str, &str)> = THROWS.iter().map(|f| (f.0, kind, f.1)).collect();
    load(
        &format!("{tags}<script>setTimeout(function () {{ fromCdn(); }});</script><script>throw 'ours'; </script><script>Promise.reject('same');</script>"),
        &files,
    )
}

#[test]
fn a_cross_origin_script_without_cors_tells_the_page_nothing() {
    let (mut w, sh) = throwing_page("opaque");
    let log = js(&mut w, "log.join(' | ')");
    let muted = "Script error.,,0,0,null";
    assert_eq!(js(&mut w, "log.filter(l => l.includes('secret') || l.includes('cdn')).length"), "0", "{log}");
    assert_eq!(js(&mut w, &format!("log.filter(l => l == '{muted}').length")), "12", "{log}");
    assert_eq!(js(&mut w, "log.filter(l => l.includes('ours')).length"), "1", "{log}");
    // Lo que la pagina rechaza por su cuenta se sigue anunciando, aunque el otro lanzara lo mismo.
    assert_eq!(js(&mut w, "rejected.join()"), "same");
    // La consola es del que depura, no de la pagina: alli si se cuenta.
    assert!(sh.console.borrow().iter().any(|l| l.1.contains("secret")), "{:?}", sh.console.borrow());
}

#[test]
fn a_script_with_cors_or_of_the_same_origin_reports_everything() {
    let (mut w, _) = throwing_page("cors");
    let log = js(&mut w, "log.join(' | ')");
    assert_eq!(js(&mut w, "log.filter(l => l.startsWith('Script error')).length"), "0", "{log}");
    assert_eq!(js(&mut w, "log.filter(l => l.includes('cdn.test/a.js,1,')).length"), "1", "{log}");
    assert_eq!(js(&mut w, "log.filter(l => l.includes('cdn.test/b.js,1,1,string')).length"), "1", "{log}");
    assert_eq!(js(&mut w, "rejected.length"), "8", "{}", js(&mut w, "rejected.join()"));
}
