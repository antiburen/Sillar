//! `cookieStore`: la forma de la API, lo que escribe y el aviso `change`, con un frasco de mentira.
//! Las reglas del navegador (`HttpOnly`, otros sitios, la red) se prueban de extremo a extremo en
//! `crates/browser/tests/cookiestore.rs`, y la conformidad, con la carpeta `cookiestore` de WPT.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::{Window, WindowOptions};
use std::rc::Rc;

/// Ejecuta `body` como funcion asincrona, avisando de cada escritura como el navegador, y falla si
/// rechaza o no acaba.
fn run(w: &mut Window, sh: &Rc<Shared>, body: &str) {
    let code = format!(
        "{ASSERT}
        globalThis.__done = '';
        globalThis.rejects = async (p, name, m) => {{ try {{ await p; }} catch (e) {{ eq(e.name, name, m); return; }} throw new Error('no rechazo: ' + m); }};
        globalThis.turn = () => new Promise(r => setTimeout(r, 0));
        (async () => {{ {body} }})().then(() => __done = 'ok', e => __done = String(e) + ' ' + String(e.stack || '')); 'ok'"
    );
    assert_eq!(js(w, &code), "ok");
    // De una en una: el aviso llega entre tarea y tarea.
    for _ in 0..2000 {
        w.run_tasks(1);
        if sh.cookie_changes.take() > 0 {
            w.cookies_changed();
        }
        if let Some(t) = w.next_wakeup()
            && t > sh.now.get()
        {
            sh.now.set(t);
        }
        if !js(w, "__done").is_empty() {
            break;
        }
    }
    assert_eq!(js(w, "__done"), "ok");
}

fn at(options: WindowOptions) -> (Window, Rc<Shared>) {
    window_with("<!DOCTYPE html><body></body>", options)
}

fn secure() -> (Window, Rc<Shared>) {
    at(WindowOptions { url: "https://www.example.test/dir/page.html#f".into(), ..Default::default() })
}

#[test]
fn reads_what_document_cookie_reads() {
    let (mut w, sh) = secure();
    run(
        &mut w,
        &sh,
        "eq(await cookieStore.get('a'), null); eq((await cookieStore.getAll()).length, 0);
        document.cookie = 'a=1'; document.cookie = 'b=x=y'; document.cookie = 'suelta';
        const all = await cookieStore.getAll();
        eq(JSON.stringify(all), '[{\"name\":\"a\",\"value\":\"1\"},{\"name\":\"b\",\"value\":\"x=y\"},{\"name\":\"\",\"value\":\"suelta\"}]');
        eq(Array.isArray(all), true); eq(Object.keys(all[0]).join(), 'name,value');
        eq((await cookieStore.get(' \\ta \\t')).value, '1');
        eq((await cookieStore.get({ name: 'b' })).value, 'x=y');
        eq((await cookieStore.get('a', { name: 'b' })).value, '1');
        eq((await cookieStore.get('')).value, 'suelta');
        eq((await cookieStore.getAll('a')).length, 1); eq((await cookieStore.getAll({})).length, 3);
        eq((await cookieStore.get({ url: '/dir/page.html' })).value, '1');
        eq((await cookieStore.getAll({ url: 'https://www.example.test/dir/page.html#otro' })).length, 3);
        await rejects(cookieStore.get(), 'TypeError', 'sin nada');
        await rejects(cookieStore.get({}), 'TypeError', 'vacio');
        await rejects(cookieStore.get({ url: '/otra' }), 'TypeError', 'otra url');
        await rejects(cookieStore.getAll({ url: 'https://otro.test/' }), 'TypeError', 'otro origen');
        await rejects(cookieStore.get.call({}, 'a'), 'TypeError', 'receptor');
        eq(cookieStore, cookieStore); eq(cookieStore instanceof EventTarget, true);
        eq(Object.prototype.toString.call(cookieStore), '[object CookieStore]');
        eq([CookieStore.prototype.get.length, CookieStore.prototype.getAll.length, CookieStore.prototype.set.length, CookieStore.prototype.delete.length].join(), '0,0,1,1');
        throws(() => new CookieStore(), 'TypeError');",
    );
}

#[test]
fn writes_the_line_the_specification_says() {
    let (mut w, sh) = secure();
    let wrote = |w: &mut Window, sh: &Rc<Shared>, call: &str| {
        sh.cookies.borrow_mut().clear();
        run(w, sh, &format!("await cookieStore.{call};"));
        sh.cookies.borrow().join("|")
    };
    for (call, line) in [
        ("set(' a ', ' 1 ')", "a=1; Path=/; SameSite=Strict; Secure"),
        ("set('', 'v')", "v; Path=/; SameSite=Strict; Secure"),
        ("set({ name: 'a', value: '1', path: '/dir', sameSite: 'lax', partitioned: true })", "a=1; Path=/dir; SameSite=Lax; Secure; Partitioned"),
        ("set({ name: 'a', value: '1', domain: 'EXAMPLE.test', sameSite: 'none' })", "a=1; Domain=example.test; Path=/; SameSite=None; Secure"),
        ("set({ name: 'a', value: '1', path: '' })", "a=1; SameSite=Strict; Secure"),
        ("set({ name: 'a', value: '1', maxAge: 60.9 })", "a=1; Path=/; Max-Age=60; SameSite=Strict; Secure"),
        ("set({ name: '__Host-a', value: '1' })", "__Host-a=1; Path=/; SameSite=Strict; Secure"),
        ("set({ name: '__Secure-a', value: '1', domain: 'example.test' })", "__Secure-a=1; Domain=example.test; Path=/; SameSite=Strict; Secure"),
        ("set({ name: 'a', value: '1', expires: null, maxAge: null, domain: null })", "a=1; Path=/; SameSite=Strict; Secure"),
    ] {
        assert_eq!(wrote(&mut w, &sh, call), line, "{call}");
    }
    let line = wrote(&mut w, &sh, "set({ name: 'a', value: '1', expires: new Date(Date.now() + 3600000) })");
    let age: u32 = line.split("Max-Age=").nth(1).and_then(|r| r.split(';').next()).and_then(|a| a.parse().ok()).unwrap_or_else(|| panic!("{line}"));
    assert!((3000..=3600).contains(&age), "{line}");
    // Lo ya caducado y lo borrado no quedan.
    for call in [
        "set({ name: 'a', value: '1', expires: 0 })",
        "set({ name: 'a', value: '1', maxAge: -5 })",
        "delete('a')",
        "delete('')",
        "delete({ name: 'a', path: '/dir', domain: 'example.test', partitioned: true })",
    ] {
        sh.cookie_changes.set(0);
        assert_eq!(wrote(&mut w, &sh, call), "", "{call}");
    }
}

#[test]
fn what_the_specification_refuses_is_a_type_error_and_writes_nothing() {
    let (mut w, sh) = secure();
    run(
        &mut w,
        &sh,
        "const no = async (args, m) => rejects(cookieStore.set(...args), 'TypeError', m);
        await no([], 'nada'); await no(['a'], 'una cadena'); await no([{ name: 'a' }], 'sin valor'); await no([{ value: '1' }], 'sin nombre');
        await no(['', ''], 'vacia'); await no(['', 'a=b'], 'sin nombre con ='); await no(['a=b', '1'], 'nombre con =');
        for (const c of [';', '\\n', '\\r', '\\x00', '\\x1f', '\\x7f']) { await no(['a' + c + 'b', '1'], 'nombre ' + c.charCodeAt(0)); await no(['a', 'x' + c + 'y'], 'valor ' + c.charCodeAt(0)); }
        for (const p of ['__Http-', '__host-http-', ' __HTTP-']) await no([p + 'a', '1'], p);
        for (const p of ['__Host-', '__secure-', '__Http-']) await no(['', p + 'x'], 'sin nombre ' + p);
        const o = more => [Object.assign({ name: 'a', value: '1' }, more)];
        await no(o({ domain: '.example.test' }), 'punto'); await no(o({ domain: 'otro.test' }), 'ajeno'); await no(o({ domain: 'sub.www.example.test' }), 'hijo');
        await no(o({ domain: 'test' }), 'sufijo publico'); await no(o({ domain: 'x'.repeat(1025) }), 'largo');
        await no(o({ path: 'dir' }), 'ruta relativa'); await no(o({ path: '/a;Domain=x' }), 'ruta que inyecta'); await no(o({ path: '/' + 'x'.repeat(1024) }), 'ruta larga');
        await no(o({ sameSite: 'Strict' }), 'sameSite'); await no(o({ expires: 0, maxAge: 1 }), 'los dos'); await no(o({ expires: Infinity }), 'infinito');
        await no([{ name: '__Host-a', value: '1', domain: 'www.example.test' }], 'host con dominio');
        await no([{ name: '__Host-a', value: '1', path: '/dir' }], 'host con ruta');
        await no([{ name: '__Host-a', value: '1', path: '' }], 'host sin ruta');
        await no(['a', 'x'.repeat(4096)], 'largo'); await rejects(cookieStore.delete(), 'TypeError', 'delete vacio');
        await rejects(cookieStore.delete({}), 'TypeError', 'delete sin nombre');
        eq(document.cookie, '');
        await cookieStore.set('a', 'x'.repeat(4095));",
    );
    assert_eq!(sh.cookies.borrow().len(), 1);
}

#[test]
fn change_says_what_changed_of_what_can_be_read() {
    let (mut w, sh) = secure();
    run(
        &mut w,
        &sh,
        "document.cookie = 'antes=1';
        const seen = [];
        cookieStore.onchange = e => seen.push(e);
        const after = async () => { for (let i = 0; i < 4; i++) await turn(); };
        await cookieStore.set('a', '1'); await after();
        eq(seen.length, 1); const e = seen[0];
        eq(e instanceof CookieChangeEvent && e instanceof Event, true); eq(e.type, 'change'); eq(e.isTrusted, true); eq(e.target, cookieStore);
        eq(JSON.stringify(e.changed), '[{\"name\":\"a\",\"value\":\"1\"}]'); eq(e.deleted.length, 0);
        eq(e.changed, e.changed); eq(Object.isFrozen(e.changed) && Object.isFrozen(e.deleted), true);
        // Repetir lo mismo, o borrar lo que no hay, no es un cambio.
        await cookieStore.set('a', '1'); await cookieStore.delete('no-esta'); await after();
        eq(seen.length, 1);
        document.cookie = 'a=2'; await after();
        eq(seen.length, 2); eq(seen[1].changed[0].value, '2'); eq(seen[1].deleted.length, 0);
        await cookieStore.delete('a'); await after();
        eq(seen.length, 3); eq(seen[2].changed.length, 0); eq(seen[2].deleted.length, 1);
        eq(seen[2].deleted[0].name, 'a'); eq(seen[2].deleted[0].value, undefined); eq('value' in seen[2].deleted[0], false);",
    );
}

#[test]
fn each_write_is_told_even_if_the_next_one_undoes_it() {
    let (mut w, sh) = secure();
    run(&mut w, &sh, "globalThis.heard = []; cookieStore.onchange = e => heard.push(`${e.changed.length}+${e.deleted.length}`);");
    run(&mut w, &sh, "cookieStore.set('a', '1'); cookieStore.delete('a'); cookieStore.delete('nada'); await turn();");
    check(&mut w, "eq(heard.join(), '1+0,0+1');");
}

#[test]
fn what_changed_while_frozen_is_told_on_the_way_back() {
    let (mut w, sh) = secure();
    run(&mut w, &sh, "globalThis.heard = []; cookieStore.onchange = e => heard.push(e.changed[0].name);");
    // Sin aviso: la pagina estaba congelada cuando otra escribio.
    w.page_transition(false, true);
    sh.cookies.borrow_mut().push("fuera=1".into());
    w.page_transition(true, true);
    w.run_tasks(10);
    check(&mut w, "eq(heard.join(), 'fuera');");
}

#[test]
fn a_blank_frame_hears_it_too() {
    let (mut w, sh) = secure();
    run(
        &mut w,
        &sh,
        "const f = document.createElement('iframe'); document.body.appendChild(f);
        const heard = new Promise(r => f.contentWindow.cookieStore.addEventListener('change', r));
        await cookieStore.set('a', '1');
        const e = await heard;
        eq(e.changed[0].name, 'a'); eq(e instanceof f.contentWindow.CookieChangeEvent, true);
        eq((await f.contentWindow.cookieStore.get('a')).value, '1');",
    );
}

#[test]
fn the_event_can_be_made_by_the_page() {
    let (mut w, sh) = secure();
    run(
        &mut w,
        &sh,
        "const e = new CookieChangeEvent('x', { bubbles: true, changed: [{ name: 'a', value: '1' }], deleted: [{ name: 'b' }] });
        eq(e.type, 'x'); eq(e.bubbles, true); eq(e.isTrusted, false);
        eq(JSON.stringify([e.changed, e.deleted]), '[[{\"name\":\"a\",\"value\":\"1\"}],[{\"name\":\"b\"}]]');
        eq(Object.isFrozen(e.changed), true);
        eq(new CookieChangeEvent('x').changed.length, 0);
        throws(() => new CookieChangeEvent(), 'TypeError');
        throws(() => new CookieChangeEvent('x', 7), 'TypeError');
        throws(() => Object.getOwnPropertyDescriptor(CookieChangeEvent.prototype, 'changed').get.call(new Event('x')), 'TypeError');",
    );
}

#[test]
fn only_in_secure_contexts() {
    let (mut w, _) = at(WindowOptions { url: "http://example.test/".into(), ..Default::default() });
    check(
        &mut w,
        "eq('cookieStore' in window, false); eq(typeof CookieStore, 'undefined'); eq(typeof CookieChangeEvent, 'undefined'); document.cookie = 'a=1'; eq(document.cookie, 'a=1');",
    );
}

#[test]
fn the_rules_of_document_cookie_about_who_may() {
    let url = || "https://www.example.test/".to_string();
    // Origen opaco, o sin cookies: `SecurityError`.
    for options in [
        WindowOptions { url: url(), origin: Some("null".into()), sandboxed_origin: true, ..Default::default() },
        WindowOptions { url: url(), cookies_allowed: false, ..Default::default() },
    ] {
        let (mut w, sh) = at(options);
        run(
            &mut w,
            &sh,
            "await rejects(cookieStore.get('a'), 'SecurityError', 'get'); await rejects(cookieStore.getAll(), 'SecurityError', 'getAll');
            await rejects(cookieStore.set('a', '1'), 'SecurityError', 'set'); await rejects(cookieStore.delete('a'), 'SecurityError', 'delete');
            cookieStore.addEventListener('change', () => {});",
        );
        assert!(sh.cookies.borrow().is_empty());
    }
    // Bloqueadas las del sitio: se lee vacio y no se escribe, sin error.
    let (mut w, sh) = at(WindowOptions { url: url(), data_blocked: true, ..Default::default() });
    sh.cookies.borrow_mut().push("a=1".into());
    run(
        &mut w,
        &sh,
        "eq(await cookieStore.get('a'), null); eq((await cookieStore.getAll()).length, 0); await cookieStore.set('b', '2'); await cookieStore.delete('a');",
    );
    assert_eq!(*sh.cookies.borrow(), ["a=1"]);
}
