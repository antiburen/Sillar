//! `CloseWatcher`: el orden de sus eventos para un script y lo que hace Escape con el, como en
//! Chrome (tambien su tope contra quien los apila sin un gesto).
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

const PAGE: &str = "<!DOCTYPE html><meta charset=utf-8><body style='margin:0'>
<button id=b style='position:absolute;left:0;top:0;width:100px;height:50px'>b</button>
<script>
var log = [];
const make = (name, options) => {
    const w = new CloseWatcher(options);
    w.oncancel = e => log.push(name + '?' + (e.cancelable ? 'c' : '-') + (e.isTrusted ? 't' : '-'));
    w.onclose = e => log.push(name + '!' + (e.cancelable ? 'c' : '-') + (e.isTrusted ? 't' : '-'));
    return w;
};
const taken = () => log.splice(0).join(' ');
</script>";

fn page() -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t
}

fn escape(t: &mut Test) -> String {
    t.key(Key::Escape);
    t.js("taken()")
}

#[test]
fn a_script_closes_and_destroys_its_watchers() {
    let mut t = page();
    assert_eq!(t.js("Object.getOwnPropertyNames(CloseWatcher.prototype).sort().join()"), "close,constructor,destroy,oncancel,onclose,requestClose");
    assert_eq!(t.js("const a = make('a'); a.requestClose(); a.requestClose(); a.close(); taken()"), "a?ct a!-t");
    assert_eq!(t.js("make('b').close(); taken()"), "b!-t");
    assert_eq!(t.js("const c = make('c'); c.destroy(); c.requestClose(); c.close(); taken()"), "");
    // Impedido por un script, se le puede volver a pedir; `close()` no pregunta.
    assert_eq!(
        t.js("const d = make('d'); d.addEventListener('cancel', e => e.preventDefault()); d.requestClose(); d.requestClose(); d.close(); taken()"),
        "d?ct d?ct d!-t"
    );
    // Desde sus propios eventos.
    assert_eq!(t.js("const e = make('e'); e.addEventListener('cancel', () => e.requestClose()); e.requestClose(); taken()"), "e?ct e!-t");
    assert_eq!(t.js("const f = make('f'); f.addEventListener('cancel', () => f.destroy()); f.requestClose(); taken()"), "f?ct");
    assert_eq!(t.js("const g = make('g'); g.addEventListener('close', () => { g.close(); g.requestClose(); }); g.close(); taken()"), "g!-t");
    assert_eq!(t.js("const ac = new AbortController(); const h = make('h', { signal: ac.signal }); ac.abort(); h.requestClose(); h.close(); taken()"), "");
    assert_eq!(t.js("const i = make('i', { signal: AbortSignal.abort() }); i.requestClose(); i.close(); taken()"), "");
}

#[test]
fn what_is_not_a_watcher_or_an_option_throws() {
    let mut t = page();
    let caught = "const m = f => { try { f(); return 'ok'; } catch (e) { return e.name + ' ' + e.message; } };";
    t.js(&format!("var m; {{ {caught} window.m = m; }} 0"));
    let prefix = "TypeError Failed to construct 'CloseWatcher': ";
    assert_eq!(t.js("m(() => new CloseWatcher(5))"), format!("{prefix}The provided value is not of type 'CloseWatcherOptions'."));
    assert_eq!(
        t.js("m(() => new CloseWatcher({ signal: null }))"),
        format!("{prefix}Failed to read the 'signal' property from 'CloseWatcherOptions': Failed to convert value to 'AbortSignal'.")
    );
    assert_eq!(t.js("m(() => CloseWatcher.prototype.close.call({}))"), "TypeError Illegal invocation");
    assert_eq!(t.js("m(() => CloseWatcher.prototype.destroy.call(new EventTarget()))"), "TypeError Illegal invocation");
    // En un marco quitado no se crean, y los que tenia ya no hacen nada.
    t.js("const fr = document.createElement('iframe'); document.body.append(fr); var W = fr.contentWindow.CloseWatcher;
        var x = new W(); x.onclose = () => log.push('x'); fr.remove(); 0");
    assert_eq!(t.js("x.requestClose(); x.close(); x.destroy(); taken()"), "");
    assert_eq!(t.js("m(() => new W())"), "InvalidStateError Failed to construct 'CloseWatcher': CloseWatchers cannot be created in detached Windows.");
    assert_eq!(
        t.js("for (let i = 0; i < 10000; i++) new CloseWatcher(); m(() => new CloseWatcher())"),
        "QuotaExceededError Failed to construct 'CloseWatcher': Too many active CloseWatchers."
    );
}

#[test]
fn escape_closes_watchers_and_cancel_needs_a_gesture() {
    let mut t = page();
    // Sin gesto, los dos van juntos y un Escape los cierra, el ultimo primero y sin poder impedirlo.
    t.js("make('a'); make('b').addEventListener('cancel', e => e.preventDefault()); 0");
    assert_eq!(escape(&mut t), "b?-t b!-t a?-t a!-t");
    assert_eq!(escape(&mut t), "");
    // Con un gesto se puede impedir una vez.
    t.click(50, 25);
    t.js("var c = make('c'); c.addEventListener('cancel', e => e.preventDefault()); 0");
    assert_eq!(escape(&mut t), "c?ct");
    assert_eq!(escape(&mut t), "c?-t c!-t");
}

#[test]
fn each_gesture_gives_its_own_step_back() {
    let mut t = page();
    t.click(50, 25);
    t.js("make('a'); 0");
    t.click(50, 25);
    t.js("make('b'); 0");
    assert_eq!(escape(&mut t), "b?ct b!-t");
    // Nada se ha impedido: el gesto sigue valiendo para el de debajo.
    assert_eq!(escape(&mut t), "a?ct a!-t");
}

#[test]
fn watchers_and_dialogs_share_the_stack() {
    let mut t = page();
    t.js("document.body.insertAdjacentHTML('beforeend', '<dialog id=dl>d</dialog>'); 0");
    t.click(50, 25);
    t.js("dl.showModal(); 0");
    // Con un gesto hay sitio para dos pasos: Escape es para lo de encima y luego para el dialogo.
    t.js("make('a'); 0");
    assert_eq!(escape(&mut t), "a?-t a!-t");
    assert_eq!(t.js("dl.open"), "true");
    assert_eq!(escape(&mut t), "");
    assert_eq!(t.js("dl.open"), "false");
}

#[test]
fn a_signal_forgets_the_watchers_that_are_gone() {
    let mut t = page();
    t.js("var ac = new AbortController(); for (let i = 0; i < 100; i++) { const w = make('w' + i, { signal: ac.signal }); if (i % 2) w.close(); else w.destroy(); } taken(); 0");
    assert_eq!(sillar_webapi::abort_algorithms_peak(), 1);
    // Los que siguen activos caen con ella.
    assert_eq!(t.js("const a = make('a', { signal: ac.signal }), b = make('b', { signal: ac.signal }); ac.abort(); a.close(); b.requestClose(); taken()"), "");
}
