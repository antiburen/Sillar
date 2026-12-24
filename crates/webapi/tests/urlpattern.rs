//! `URLPattern`. La conformidad la mide la carpeta `urlpattern` de WPT; aqui, lo que ella no ve:
//! la forma del objeto, que la pagina no alcance sus expresiones, los topes y el recolector.
#![forbid(unsafe_code)]

mod common;
use common::*;
use rsm_webapi::{FetchRequest, RequestId, ResponseHead};
use std::time::{Duration, Instant};

fn fresh(body: &str) {
    let (mut w, _) = window();
    check(&mut w, body);
}

#[test]
fn matches_urls_and_gives_the_groups() {
    fresh(
        "const p = new URLPattern('/books/:id(\\\\d+){/:slug}?', 'https://Example.com:443/x');
        eq(p.protocol, 'https'); eq(p.hostname, 'example.com'); eq(p.port, ''); eq(p.pathname, '/books/:id(\\\\d+)/:slug?');
        eq(p.username, '*'); eq(p.search, '*'); eq(p.hasRegExpGroups, true);
        eq(p.test('https://example.com/books/12'), true);
        eq(p.test('https://example.com/books/x'), false);
        eq(p.test('http://example.com/books/12'), false);
        eq(p.test('/books/12'), false);
        eq(p.test('/books/12', 'https://example.com'), true);
        eq(p.test({ pathname: '/books/7' }), false);
        const r = p.exec('https://example.com/books/12?q=1#f');
        eq(Object.keys(r).join(), 'hash,hostname,inputs,password,pathname,port,protocol,search,username');
        eq(r.pathname.input, '/books/12');
        eq(Object.keys(r.pathname).join(), 'groups,input');
        eq(r.pathname.groups.id, '12');
        eq('slug' in r.pathname.groups && r.pathname.groups.slug === undefined, true);
        eq(r.search.groups[0], 'q=1');
        eq(r.inputs.join(), 'https://example.com/books/12?q=1#f');
        const d = p.exec({ protocol: 'https', hostname: 'EXAMPLE.com', pathname: '/books/1/a b' });
        eq(d.pathname.groups.slug, 'a%20b');
        eq(JSON.stringify(d.inputs[0]), '{\"hostname\":\"EXAMPLE.com\",\"pathname\":\"/books/1/a b\",\"protocol\":\"https\"}');
        eq(p.exec('https://example.com/no'), null);
        const i = new URLPattern({ pathname: '/A' }, { ignoreCase: true });
        eq(i.test({ pathname: '/a' }), true);
        eq(new URLPattern({ pathname: '/A' }).test({ pathname: '/a' }), false);
        eq(i.hasRegExpGroups, false);
        eq(new URLPattern().pathname, '*');",
    );
}

#[test]
fn has_the_shape_of_the_interface() {
    fresh(
        "eq(URLPattern.length, 0); eq(URLPattern.prototype.exec.length, 0); eq(URLPattern.prototype.test.length, 0);
        const p = new URLPattern();
        eq(Object.prototype.toString.call(p), '[object URLPattern]');
        eq(Object.keys(URLPattern.prototype).sort().join(), 'exec,hasRegExpGroups,hash,hostname,password,pathname,port,protocol,search,test,username');
        for (const k of Object.keys(URLPattern.prototype)) {
            const d = Object.getOwnPropertyDescriptor(URLPattern.prototype, k);
            throws(() => (d.get || d.value).call({}), 'TypeError', k);
        }
        throws(() => URLPattern(), 'TypeError');
        class Sub extends URLPattern {}
        eq(new Sub({ pathname: '/s' }) instanceof Sub, true);
        eq(new Sub({ pathname: '/s' }).test({ pathname: '/s' }), true);
        eq('compareComponent' in URLPattern, false);",
    );
}

#[test]
fn bad_input_is_an_error() {
    fresh(
        "for (const [args, what] of [
            [['/x'], 'relativo sin base'], [['/x', 'no es url'], 'base'], [[{}, 'https://a.test'], 'base y diccionario'],
            [[{ pathname: '()' }], 'grupo vacio'], [[{ pathname: '(a{2,1})' }], 'expresion'], [[{ pathname: '/:a/:a' }], 'repetido'],
            [[{ protocol: 'ht tp' }], 'protocolo'], [[{ hostname: 'a<b' }], 'host'], [[{ port: 'x' }], 'puerto'],
            [['https://a.test', 'https://a.test', 7], 'opciones'],
        ]) throws(() => new URLPattern(...args), 'TypeError', what);
        const p = new URLPattern();
        throws(() => p.test({}, 'https://a.test'), 'TypeError');
        throws(() => p.exec({}, 'https://a.test'), 'TypeError');
        eq(p.exec('no es url'), null);
        eq(p.test({ port: 'x' }), false);",
    );
}

/// Las expresiones son del motor, pero nada de la pagina las alcanza ni ellas la tocan.
#[test]
fn the_page_neither_sees_nor_changes_the_expressions() {
    fresh(
        "const R = RegExp, exec = RegExp.prototype.exec;
        /(z+)/.exec('zz');
        const p = new URLPattern({ pathname: '/:a' });
        eq(p.exec({ pathname: '/q' }).pathname.groups.a, 'q');
        eq(RegExp.$1 + RegExp.lastMatch, 'zzzz', 'RegExp.$1');
        let seen = 0;
        const spy = () => { seen++; return null; };
        RegExp.prototype.exec = spy; RegExp.prototype.test = spy; globalThis.RegExp = spy; String.prototype.replace = spy;
        Object.defineProperty(Object.prototype, 'a', { set: spy, configurable: true });
        Object.defineProperty(Object.prototype, 'pathname', { set: spy, configurable: true });
        Array.prototype.push = spy;
        const q = new URLPattern('https://*.a.test/:a');
        const r = q.exec('https://b.a.test/c');
        eq(r.pathname.groups.a, 'c');
        eq(r.hostname.groups[0], 'b');
        eq(seen, 0);
        delete Object.prototype.a; delete Object.prototype.pathname;
        R.prototype.exec = exec; globalThis.RegExp = R;",
    );
}

/// El coste lo acotan los topes de `RegExp`, el del tamano del patron y el de sus partes.
#[test]
fn hostile_patterns_are_bounded() {
    fresh(
        "const slow = new URLPattern({ pathname: '/((?:a+)+b)' });
        throws(() => slow.test({ pathname: '/' + 'a'.repeat(40) }), 'Error');
        eq(slow.test({ pathname: '/aab' }), true);
        throws(() => new URLPattern({ pathname: 'a'.repeat(65537) }), 'TypeError');
        throws(() => new URLPattern('https://a.test/' + 'a'.repeat(65536)), 'TypeError');
        throws(() => new URLPattern({ pathname: Array.from({ length: 1100 }, (_, i) => '/:n' + i).join('') }), 'TypeError');
        eq(new URLPattern({ pathname: 'a'.repeat(65536) }).pathname.length, 65536);",
    );
}

/// El constructor y sus objetos siguen valiendo cuando el marco del que salen ya no esta.
#[test]
fn works_after_its_frame_is_gone() {
    fresh(
        "const f = document.createElement('iframe'); document.body.append(f);
        const P = f.contentWindow.URLPattern;
        eq(P === URLPattern, false);
        const before = new P({ pathname: '/:id(\\\\d+)' });
        f.remove();
        for (const p of [before, new P({ pathname: '/:id(\\\\d+)' })]) {
            eq(p.exec('https://a.test/12').pathname.groups.id, '12');
            eq(p.test('https://a.test/x'), false);
        }",
    );
}

/// Lo mismo en un worker, que tiene su propia lista de globales.
#[test]
fn a_worker_has_it_too() {
    let (mut w, sh) = window();
    js(&mut w, "self.got = ''; new Worker('w.js').onmessage = e => got = e.data;");
    let script = "postMessage(new URLPattern({ pathname: '/:a' }).exec('https://a.test/q').pathname.groups.a)";
    // El limite solo corta un cuelgue: el worker es otro hilo.
    let end = Instant::now() + Duration::from_secs(60);
    let mut served = 0;
    while js(&mut w, "got") != "q" {
        w.run_tasks(1000);
        let requests: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow()[served..].to_vec();
        served += requests.len();
        for (id, r) in requests {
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
        assert!(Instant::now() < end, "el worker no contesta: {:?}", sh.console.borrow());
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn it_all_survives_gc_stress() {
    let (mut w, _) = window();
    w.runtime().set_gc_stress(true);
    check(
        &mut w,
        "const p = new URLPattern('https://:sub.a.test/:x/(\\\\d+)', { ignoreCase: true });
        for (let i = 0; i < 3; i++) {
            const r = p.exec({ protocol: 'https', hostname: 'w.a.test', pathname: '/' + 'seg' + i + '/' + i });
            eq(r.pathname.groups.x, 'seg' + i);
            eq(r.pathname.groups[0], String(i));
            eq(r.hostname.groups.sub, 'w');
            eq(r.inputs[0].pathname, '/seg' + i + '/' + i);
            eq(p.exec('https://w.a.test/k/' + i, 'https://base.test').inputs[1], 'https://base.test');
        }",
    );
}
