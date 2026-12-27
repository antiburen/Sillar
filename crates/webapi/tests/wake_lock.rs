//! `navigator.wakeLock` desde los scripts: lo que sale hacia el navegador. Que Windows sujete la
//! pantalla se prueba en `crates/browser/tests/media.rs`.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::devices::*;
use sillar_webapi::*;
use std::cell::Cell;
use std::rc::Rc;

const HTML: &str = "<!DOCTYPE html><html><head></head><body></body></html>";

fn open(url: &str) -> (Window, Rc<Shared>) {
    let shared = Rc::new(Shared { seed: Cell::new(1), ..Default::default() });
    shared.devices.set(true);
    window_with_shared(HTML, WindowOptions { url: url.into(), ..Default::default() }, shared)
}

fn page() -> (Window, Rc<Shared>) {
    open("https://example.test/")
}

/// Lo que salio hacia el navegador: `true` sujetar, `false` soltar.
fn asked(sh: &Shared) -> Vec<bool> {
    let held = |op| if let DeviceOp::WakeLock { held } = op { Some(held) } else { None };
    std::mem::take(&mut *sh.device_ops.borrow_mut()).into_iter().filter_map(held).collect()
}

fn said(w: &mut Window, script: &str) -> String {
    js(w, &format!("self.out = []; self.say = x => out.push(String(x)); (async () => {{ {script} }})().catch(e => say(e.name + ': ' + e.message)); 0"));
    w.run_tasks(100);
    js(w, "out.join('|')")
}

#[test]
fn only_a_secure_context_has_it() {
    let (mut w, _) = open("http://example.test/");
    assert_eq!(js(&mut w, "['wakeLock' in navigator, typeof WakeLock, typeof WakeLockSentinel].join()"), "false,undefined,undefined");
}

#[test]
fn the_screen_is_held_while_a_sentinel_is_not_released() {
    let (mut w, sh) = page();
    let out = said(
        &mut w,
        "const a = await navigator.wakeLock.request(), b = await navigator.wakeLock.request('screen');
         say([a !== b, a.released, a.type, a instanceof EventTarget, a.onrelease, navigator.wakeLock === navigator.wakeLock]);
         a.onrelease = e => say(['on', e.type, e.bubbles, e.cancelable, e.isTrusted, e.target === a, a.released]);
         a.addEventListener('release', () => say('listener'));
         const p = a.release(); say(['ya', a.released, p instanceof Promise]); await p; await a.release(); say('fin');
         self.b = b;",
    );
    assert_eq!(out, "true,false,screen,true,,true|on,release,false,false,true,true,true|listener|ya,true,true|fin");
    assert_eq!(asked(&sh), [true]);
    said(&mut w, "await b.release()");
    assert_eq!(asked(&sh), [false]);
}

#[test]
fn hiding_the_page_releases_every_sentinel_before_visibilitychange() {
    let (mut w, sh) = page();
    said(
        &mut w,
        "const s = await navigator.wakeLock.request(); self.s = s; self.log = [];
         s.onrelease = () => log.push('release ' + document.visibilityState);
         document.onvisibilitychange = () => log.push('visibility ' + s.released);",
    );
    w.set_hidden(true);
    w.run_tasks(100);
    assert_eq!(js(&mut w, "log.join()"), "release hidden,visibility true");
    assert_eq!(asked(&sh), [true, false]);
    assert_eq!(
        said(&mut w, "await navigator.wakeLock.request()"),
        "NotAllowedError: Failed to execute 'request' on 'WakeLock': The requesting page is not visible"
    );
    assert!(asked(&sh).is_empty());
}

#[test]
fn what_is_refused_as_in_chrome() {
    let (mut w, sh) = page();
    let out = said(
        &mut w,
        "const t = async f => { try { await f(); say('si'); } catch (e) { say(e.constructor.name + ' ' + e.message); } };
         await t(() => navigator.wakeLock.request('system'));
         await t(() => WakeLock.prototype.request.call({}));
         await t(async () => new WakeLock());
         say([WakeLock.prototype.request.length, WakeLockSentinel.prototype.release.length, String(navigator.wakeLock)]);",
    );
    assert_eq!(
        out,
        "TypeError Failed to execute 'request' on 'WakeLock': The provided value 'system' is not a valid enum value of type WakeLockType.|\
         TypeError Illegal invocation|TypeError Illegal constructor|0,0,[object WakeLock]"
    );
    sh.wake_lock_blocked.set(true);
    assert_eq!(
        said(&mut w, "await navigator.wakeLock.request()"),
        "NotAllowedError: Failed to execute 'request' on 'WakeLock': Access to Screen Wake Lock features is disallowed by permissions policy"
    );
    assert!(asked(&sh).is_empty());
}

#[test]
fn a_page_cannot_pile_up_sentinels() {
    let (mut w, _) = page();
    let out = said(&mut w, "let n = 0; try { for (;;) { await navigator.wakeLock.request(); n++; } } catch (e) { say(n + ' ' + e.name); }");
    assert_eq!(out, "256 NotAllowedError");
}

#[test]
fn the_wake_lock_script_uses_nothing_of_the_page() {
    let traps = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../engine/tests/common/traps.js")).unwrap();
    let (mut w, sh) = page();
    js(&mut w, &traps);
    js(
        &mut w,
        "var out = ''; spy(['WakeLock', 'WakeLockSentinel']);
        (async () => { const s = await navigator.wakeLock.request(); s.onrelease = () => { out += 'r'; }; out += 's' + s.released + ' '; await s.release(); })(); ''",
    );
    w.run_tasks(100);
    // Como en Chrome, cumplir la promesa con el centinela mira si tiene `then`: es lo unico.
    assert_eq!(js(&mut w, "on = false; out"), "sfalse r");
    assert_eq!(js(&mut w, "String(seen)"), "Object.prototype.then");
    assert_eq!(asked(&sh), [true, false]);
}
