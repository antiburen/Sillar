//! `responseXML`, los `init*Event` antiguos, `FontFace.width`, `HTMLStyleElement.disabled` y
//! `select.showPicker()`, como en Chrome.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::host::*;

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.resource("http://test/a.xml", "text/xml", "<a><b/></a>");
    t.resource("http://test/plain", "text/plain", "<a/>");
    t.resource("http://test/bad.xml", "application/xml", "<a><b></a>");
    t.resource("http://test/page", "text/html; charset=utf-8", "<title>t</title><p>x<script>window.ran = 1</script>");
    t.load(&format!("<!DOCTYPE html><meta charset=utf-8><body style='margin:0'>{body}"));
    t
}

#[test]
fn response_xml_gives_a_document_without_a_window() {
    let mut t = page("");
    t.js("var got = {};
        const get = (name, url, type, override) => {
            const r = new XMLHttpRequest();
            r.open('GET', url);
            if (type) r.responseType = type;
            if (override) r.overrideMimeType(override);
            r.onload = () => {
                const d = type === 'document' ? r.response : r.responseXML;
                got[name] = d === null ? 'null' : [d.constructor.name, d.documentElement.localName, d.contentType, d.URL.slice(-7), d.title,
                    d === (type === 'document' ? r.response : r.responseXML), d.defaultView].join();
                if (name === 'xml') {
                    try { r.responseText; got.text = 'ok'; } catch (e) { got.text = e.name; }
                }
            };
            r.send();
        };
        get('xml', 'http://test/a.xml');
        get('plain', 'http://test/plain');
        get('forced', 'http://test/plain', '', 'application/foo+xml');
        get('bad', 'http://test/bad.xml');
        get('htmlNoType', 'http://test/page');
        get('html', 'http://test/page', 'document');
        ''");
    t.settle();
    assert_eq!(t.js("got.xml"), "XMLDocument,a,text/xml,t/a.xml,,true,");
    assert_eq!(t.js("got.plain + got.bad + got.htmlNoType"), "nullnullnull");
    assert_eq!(t.js("got.forced"), "XMLDocument,a,application/foo+xml,t/plain,,true,");
    assert_eq!(t.js("got.html + ' ' + window.ran"), "HTMLDocument,html,text/html,st/page,t,true, undefined");
    assert_eq!(t.js("got.text"), "ok");
    let thrown = t.js("const m = f => { try { f(); return 'ok'; } catch (e) { return e.name + ': ' + e.message; } };
        const s = new XMLHttpRequest(); s.open('GET', 'data:,a', false);
        const j = new XMLHttpRequest(); j.open('GET', 'data:,a'); j.responseType = 'json';
        [m(() => s.responseType = 'document'), m(() => s.timeout = 5), m(() => j.responseXML)].join('|')");
    assert_eq!(
        thrown,
        "InvalidAccessError: Failed to set the 'responseType' property on 'XMLHttpRequest': The response type cannot be changed for synchronous requests made from a document.\
         |InvalidAccessError: Failed to set the 'timeout' property on 'XMLHttpRequest': Timeouts cannot be set for synchronous requests made from a document.\
         |InvalidStateError: Failed to read the 'responseXML' property from 'XMLHttpRequest': The value is only accessible if the object's 'responseType' is '' or 'document' (was 'json')."
    );
}

#[test]
fn processing_instruction_targets_are_names() {
    let mut t = page("");
    let got = t.js("const m = f => { try { f(); return 'ok'; } catch (e) { return e.name; } };
        [m(() => document.createProcessingInstruction('1a', '')), m(() => document.createProcessingInstruction('a', '?>')),
         m(() => document.createProcessingInstruction('xml-x', 'y'))].join()");
    assert_eq!(got, "InvalidCharacterError,InvalidCharacterError,ok");
}

#[test]
fn old_init_event_methods() {
    let mut t = page("");
    let got = t.js("const out = [], port = new MessageChannel().port1;
        let e = new MessageEvent('a');
        e.initMessageEvent('b', true, true, 2, 'o', 'l', window, [port]);
        out.push([e.type, e.bubbles, e.cancelable, e.data, e.origin, e.lastEventId, e.source === window, e.ports[0] === port, Object.isFrozen(e.ports)].join());
        e = document.createEvent('MessageEvent'); e.initMessageEvent('b');
        out.push([e.data, e.origin, e.lastEventId, e.source, e.ports.length, MessageEvent.prototype.initMessageEvent.length].join());
        e = document.createEvent('StorageEvent'); e.initStorageEvent('s', true, false, 'k', 'o', 'n', 'u', localStorage);
        out.push([e.type, e.bubbles, e.key, e.oldValue, e.newValue, e.url, e.storageArea === localStorage].join());
        e.initStorageEvent('x');
        out.push([e.key, e.oldValue, e.newValue, e.url, e.storageArea].map(v => JSON.stringify(v)).join());
        e = document.createEvent('CompositionEvent'); e.initCompositionEvent('compositionend', true, true, window, 'da');
        out.push([e.type, e.data, e.view === window, e.detail].join());
        e.initCompositionEvent('x');
        out.push([e.data, e.view].join());
        const t = new EventTarget();
        t.addEventListener('a', e => { e.initMessageEvent('zz', false, false, 9); out.push(e.type + e.data); });
        t.dispatchEvent(new MessageEvent('a', { data: 1 }));
        const m = f => { try { f(); return 'ok'; } catch (e) { return e.message; } };
        out.push(m(() => new MessageEvent('a').initMessageEvent()));
        out.push(m(() => new MessageEvent('a').initMessageEvent('b', false, false, 1, '', '', {})));
        out.push(m(() => MessageEvent.prototype.initMessageEvent.call(new Event('a'), 'b')));
        out.join('|')");
    assert_eq!(
        got,
        "b,true,true,2,o,l,true,true,true|,,,,0,1|s,true,k,o,n,u,true|null,null,null,\"\",null|compositionend,da,true,0|undefined,|a1\
         |Failed to execute 'initMessageEvent' on 'MessageEvent': 1 argument required, but only 0 present.\
         |Failed to execute 'initMessageEvent' on 'MessageEvent': parameter 7 is not of type 'EventTarget'.|Illegal invocation"
    );
}

#[test]
fn style_elements_can_be_disabled_and_fonts_have_a_width() {
    let mut t = page("<div id=d></div>");
    let got = t.js("const s = document.createElement('style'), out = [s.disabled];
        s.disabled = true; out.push(s.disabled);
        s.textContent = '#d { width: 123px }'; document.head.append(s);
        out.push(s.disabled, d.offsetWidth);
        s.disabled = true; out.push(s.disabled, s.sheet.disabled, d.offsetWidth === 123, s.getAttribute('disabled'));
        s.disabled = false; out.push(d.offsetWidth);
        s.sheet.disabled = true; out.push(s.disabled);
        s.remove(); out.push(s.disabled, 'disabled' in HTMLLinkElement.prototype);
        const f = new FontFace('a', 'url(x.woff)', { width: 'condensed' }), g = new FontFace('b', 'url(x.woff)', { stretch: 'expanded' });
        out.push(f.width, f.stretch, g.width, new FontFace('c', 'url(x.woff)').width);
        out.join()");
    assert_eq!(got, "false,false,false,123,true,true,false,,123,true,false,true,condensed,condensed,expanded,normal");
}

#[test]
fn a_select_shows_its_picker_after_a_gesture() {
    let mut t = page(
        "<select id=s><option>a</option><option>b</option></select><button id=b>abrir</button><select id=off disabled></select>
        <script>window.log = []; b.onclick = () => { s.focus(); s.showPicker(); log.push('abre') }; s.onchange = () => log.push(s.value)</script>",
    );
    let thrown = t.js("const m = el => { try { el.showPicker(); return 'ok'; } catch (e) { return e.name; } }; m(s) + m(off)");
    assert_eq!(thrown, "NotAllowedErrorInvalidStateError");
    t.click_on("b");
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(t.js("log.join()"), "abre,b");
}

/// `registerProtocolHandler` y `unregisterProtocolHandler` comprueban el esquema y la URL como la
/// norma (el registro, que pide preguntar al usuario, no se hace).
#[test]
fn protocol_handlers_are_checked_like_the_standard_says() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><base href='/base/'><body>");
    let outcome = "const f = (m, s, u) => { try { return String(navigator[m](s, u)); } catch (e) { return e.name; } };
        const both = (s, u) => { const a = f('registerProtocolHandler', s, u), b = f('unregisterProtocolHandler', s, u); return a === b ? a : a + '/' + b; };";
    t.js(outcome);
    for (code, want) in [
        ("both('mailto', 'ver?d=%s')", "undefined"),
        ("both('MailTo', 'https://example.test/x#%s')", "undefined"),
        ("both('web+soup', '%s')", "undefined"),
        ("both('http', 'x?%s')", "SecurityError"),
        ("both('web+', 'x?%s')", "SecurityError"),
        ("both('web+s2', 'x?%s')", "SecurityError"),
        ("both('mailto:', 'x?%s')", "SecurityError"),
        ("both('mailto', 'x?q=1')", "SyntaxError"),
        ("both('mailto', 'https://%s/')", "SyntaxError"),
        ("both('mailto', 'https://otro.test/?%s')", "SecurityError"),
        ("both('mailto', 'data:text/html,%s')", "SecurityError"),
        ("f('registerProtocolHandler', 'mailto')", "SyntaxError"),
        ("try { navigator.registerProtocolHandler('mailto'); } catch (e) { e.name }", "TypeError"),
    ] {
        assert_eq!(t.js(code), want, "{code}");
    }
}

#[test]
fn protocol_handlers_only_exist_in_secure_contexts() {
    let mut t = Test::scripted();
    t.load_as("http://example.test/", "text/html", b"<!DOCTYPE html><body>");
    assert_eq!(t.js("[typeof navigator.registerProtocolHandler, typeof navigator.unregisterProtocolHandler].join()"), "undefined,undefined");
}
