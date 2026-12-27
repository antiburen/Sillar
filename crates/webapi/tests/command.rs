//! `commandfor`/`command`, `closedby` y lo que cierran Escape y pulsar fuera.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;

fn key(w: &mut Window, key: &str, code: u32) {
    let e = TrustedEvent::Keyboard {
        kind: "keydown".into(),
        key: key.into(),
        code: key.into(),
        location: 0,
        repeat: false,
        is_composing: false,
        modifiers: Modifiers::default(),
        key_code: code,
        char_code: 0,
    };
    w.dispatch_event(None, e);
}

fn escape(w: &mut Window) {
    key(w, "Escape", 27);
}

/// Una pulsacion del usuario sobre el elemento `id`: cuenta como gesto.
fn press(w: &mut Window, id: &str) {
    let n = w.document().element_by_id(id);
    // Pulsar y soltar: el cierre ligero de un `<dialog>` es al soltar.
    for kind in ["pointerdown", "pointerup"] {
        let e = TrustedEvent::Pointer {
            kind: kind.into(),
            data: MouseData::default(),
            pointer_id: 1,
            pointer_type: "mouse".into(),
            width: 1.0,
            height: 1.0,
            pressure: 0.5,
            is_primary: true,
        };
        w.dispatch_event(n, e);
    }
}

#[test]
fn command_buttons_run_their_order() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<button id=b commandfor=dl command=show-modal>x</button><dialog id=dl></dialog><div popover id=p></div>'
            + '<button id=c commandfor=p command=toggle-popover></button><div id=t></div>';
        const [b, dl, p, c, t] = ['b', 'dl', 'p', 'c', 't'].map(i => document.getElementById(i));
        eq([b.command, b.commandForElement === dl, b.type].join(), 'show-modal,true,button');
        eq(['', 'foo', 'SHOW-MODAL', '--My-x', 'open'].map(v => { b.setAttribute('command', v); return b.command; }).join('|'), '||show-modal|--My-x|');
        eq(document.createElement('button').type, 'submit');
        b.commandForElement = t;
        eq([b.getAttribute('commandfor'), b.commandForElement === t].join(), ',true');
        b.setAttribute('commandfor', 'dl');
        eq(b.commandForElement, dl);
        throws(() => { b.commandForElement = 5; }, 'TypeError');
        b.command = 'show-modal';
        globalThis.log = [];
        for (const el of [dl, p, t]) for (const n of ['command', 'cancel', 'close', 'beforetoggle', 'toggle'])
            el.addEventListener(n, e => log.push([el.id, n, e.constructor.name, e.command || e.newState || '', e.source && e.source.id, e.cancelable, e.composed, e.isTrusted].join()));
        b.click();
        eq([dl.open, dl.matches(':modal')].join(), 'true,true');
        eq(log.splice(0).join(';'), 'dl,command,CommandEvent,show-modal,b,true,true,true;dl,beforetoggle,ToggleEvent,open,b,true,false,true');
        b.command = 'close'; b.value = 'rv'; b.click();
        eq([dl.open, dl.returnValue].join(), 'false,rv');
        eq(log.splice(0).join(';'), 'dl,command,CommandEvent,close,b,true,true,true;dl,beforetoggle,ToggleEvent,closed,b,false,false,true');
        dl.showModal(); b.command = 'request-close'; b.removeAttribute('value'); log.length = 0; b.click();
        eq([dl.open, dl.returnValue].join(), 'false,rv');
        eq(log.splice(0).map(x => x.split(',')[1]).join(), 'command,cancel,beforetoggle');
        c.click(); eq(p.matches(':popover-open'), true);
        eq(log.splice(0).join(';'), 'p,command,CommandEvent,toggle-popover,c,true,true,true;p,beforetoggle,ToggleEvent,open,c,true,false,true');
        c.click(); eq(p.matches(':popover-open'), false);
        log.length = 0;
        // Una orden propia va a cualquiera; una de dialogo, solo a un dialogo.
        b.commandForElement = t; b.command = '--go'; b.click();
        eq(log.splice(0).join(), 't,command,CommandEvent,--go,b,true,true,true');
        b.command = 'show-modal'; b.click();
        eq(log.length, 0);
        b.commandForElement = dl;
        dl.addEventListener('command', e => e.preventDefault(), { once: true });
        b.click(); eq(dl.open, false);
        b.disabled = true; b.click(); b.disabled = false; eq(dl.open, false);
        // En un formulario, sin `type` no envia ni ordena; con `type=button`, ordena.
        document.body.insertAdjacentHTML('beforeend', '<form id=f><button id=fa commandfor=dl command=show-modal></button><button id=fb type=button commandfor=dl command=show-modal></button></form>');
        let sent = 0;
        document.getElementById('f').addEventListener('submit', e => { sent++; e.preventDefault(); });
        document.getElementById('fa').click(); eq([sent, dl.open].join(), '0,false');
        document.getElementById('fb').click(); eq([sent, dl.open].join(), '0,true');
        dl.close();
        // `commandfor` manda sobre `popovertarget`.
        b.setAttribute('popovertarget', 'p'); b.click();
        eq([dl.open, p.matches(':popover-open')].join(), 'true,false');
        dl.close();
        const e = new CommandEvent('command', { command: '--x', source: t });
        eq([e.command, e.source === t, e.bubbles, e.cancelable, new CommandEvent('command').command, new CommandEvent('command').source].join(), '--x,true,false,false,,');
        throws(() => new CommandEvent('command', { source: 5 }), 'TypeError');
        // `source` no asoma lo de dentro de una sombra.
        const host = document.createElement('div'); host.id = 'host'; document.body.append(host);
        const inner = host.attachShadow({ mode: 'closed' });
        inner.innerHTML = '<button command="--x">y</button>';
        inner.firstChild.commandForElement = t;
        let seen;
        t.addEventListener('command', e => seen = e.source, { once: true });
        inner.firstChild.click();
        eq(seen === host, true);
        "#,
    );
    w.run_tasks(100);

    check(&mut w, "eq(log.filter(x => x.startsWith('dl,toggle')).length > 0, true); eq(log.filter(x => x.startsWith('dl,close,')).length > 0, true);");
}

#[test]
fn closed_by_says_what_closes_a_dialog() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<dialog id=dl></dialog>';
        const dl = document.getElementById('dl');
        eq(['', 'any', 'closerequest', 'none', 'ANY', 'bogus', null].map(v => { v === null ? dl.removeAttribute('closedby') : dl.setAttribute('closedby', v); return dl.closedBy; }).join(),
            'none,any,closerequest,none,any,none,none');
        dl.showModal(); eq(dl.closedBy, 'closerequest'); dl.close();
        dl.show(); eq(dl.closedBy, 'none'); dl.close();
        dl.closedBy = 'foo'; eq([dl.getAttribute('closedby'), dl.closedBy].join(), 'foo,none');
        // `requestClose` cierra aunque `closedby` sea `none`, y se puede impedir.
        dl.setAttribute('closedby', 'none');
        dl.showModal(); dl.addEventListener('cancel', e => e.preventDefault(), { once: true });
        dl.requestClose('no'); eq(dl.open, true);
        dl.requestClose('si'); eq([dl.open, dl.returnValue].join(), 'false,si');
        "#,
    );
}

#[test]
fn escape_and_outside_clicks_close_what_closed_by_allows() {
    let (mut w, _) = window();
    check(
        &mut w,
        r#"
        document.body.innerHTML = '<button id=out>o</button><dialog id=a></dialog><dialog id=b><button id=in>i</button></dialog><div popover id=p></div>';
        globalThis.d = id => document.getElementById(id);
        globalThis.open = () => ['a', 'b', 'p'].map(i => d(i).matches('dialog') ? d(i).open : d(i).matches(':popover-open')).join();
        globalThis.cancels = [];
        for (const i of ['a', 'b']) d(i).addEventListener('cancel', e => cancels.push(i + e.cancelable));
        "#,
    );
    // Sin gesto, todo lo abierto es un grupo y un solo Escape lo cierra; `cancel` no se impide.
    check(&mut w, "d('a').showModal(); d('b').showModal(); d('a').addEventListener('cancel', e => e.preventDefault(), { once: true });");
    escape(&mut w);
    check(&mut w, "eq(open(), 'false,false,false'); eq(cancels.splice(0).join(), 'bfalse,afalse');");
    // Con un gesto para cada uno, Escape va de uno en uno y `cancel` puede impedirlo una vez.
    press(&mut w, "out");
    check(&mut w, "d('a').showModal();");
    press(&mut w, "out");
    check(&mut w, "d('b').showModal(); d('b').addEventListener('cancel', e => e.preventDefault(), { once: true });");
    press(&mut w, "in");
    escape(&mut w);
    check(&mut w, "eq(open(), 'true,true,false'); eq(cancels.splice(0).join(), 'btrue');");
    escape(&mut w);
    check(&mut w, "eq(open(), 'true,false,false'); eq(cancels.splice(0).join(), 'bfalse');");
    escape(&mut w);
    check(&mut w, "eq(open(), 'false,false,false');");
    // `closedby=none` no se cierra con Escape ni pulsando fuera; `closerequest`, solo con Escape.
    press(&mut w, "out");
    check(&mut w, "d('a').setAttribute('closedby', 'none'); d('a').showModal(); cancels.length = 0;");
    escape(&mut w);
    press(&mut w, "out");
    check(
        &mut w,
        "eq(open(), 'true,false,false'); eq(cancels.length, 0); d('a').close(); d('a').setAttribute('closedby', 'closerequest'); d('a').showModal();",
    );
    press(&mut w, "out");
    check(&mut w, "eq(open(), 'true,false,false');");
    escape(&mut w);
    check(&mut w, "eq(open(), 'false,false,false');");
    // `any`: pulsar dentro no cierra, fuera si; tambien el que no es modal.
    check(&mut w, "d('b').setAttribute('closedby', 'any'); d('b').show(); cancels.length = 0;");
    press(&mut w, "in");
    check(&mut w, "eq(open(), 'false,true,false');");
    press(&mut w, "out");
    check(&mut w, "eq(open(), 'false,false,false'); eq(cancels.splice(0).join(), 'btrue');");
    // Impedir Escape en `keydown` impide cerrar.
    check(&mut w, "d('a').removeAttribute('closedby'); d('a').showModal(); addEventListener('keydown', e => e.preventDefault(), { once: true });");
    escape(&mut w);
    check(&mut w, "eq(open(), 'true,false,false'); d('a').close();");
    // Un popover encima de un dialogo: primero el popover.
    press(&mut w, "out");
    check(&mut w, "d('a').showModal();");
    press(&mut w, "out");
    check(&mut w, "d('a').appendChild(d('p')); d('p').showPopover();");
    escape(&mut w);
    check(&mut w, "eq(open(), 'true,false,false');");
    escape(&mut w);
    check(&mut w, "eq(open(), 'false,false,false');");
}
