//! `ElementInternals`: `shadowRoot`, `CustomStateSet` y lo que `:state()` casa (lo medido en Chrome).
#![forbid(unsafe_code)]

mod common;
use common::*;

const DEFINE: &str = r#"
    customElements.define('x-s', class extends HTMLElement { constructor() { super(); this.i = this.attachInternals(); } });
    const el = document.createElement('x-s');
    document.body.append(el);
    const s = el.i.states;
"#;

#[test]
fn custom_state_set_is_a_set_of_names() {
    let (mut w, _) = window();
    check(
        &mut w,
        &format!(
            r#"{DEFINE}
        const P = CustomStateSet.prototype;
        eq(Object.getOwnPropertyNames(P).join(), 'size,add,clear,delete,entries,forEach,has,keys,values,constructor');
        eq([Object.getPrototypeOf(P) === Object.prototype, P[Symbol.iterator] === P.values, P.keys === P.values].join(), 'true,true,false');
        eq(['add', 'clear', 'delete', 'has', 'forEach', 'entries', 'keys', 'values'].map(k => P[k].length).join(), '1,0,1,1,1,0,0,0');
        eq([CustomStateSet.length, CustomStateSet.name, typeof CustomStateSet].join(), '0,CustomStateSet,function');
        eq([s instanceof CustomStateSet, s === el.i.states, String(s)].join(), 'true,true,[object CustomStateSet]');
        const msg = f => {{ try {{ f(); return 'no'; }} catch (e) {{ return e.constructor.name + ': ' + e.message; }} }};
        eq(msg(() => new CustomStateSet()), "TypeError: Failed to construct 'CustomStateSet': Illegal constructor");
        eq(msg(() => CustomStateSet()), 'TypeError: Illegal constructor');
        eq(String(CustomStateSet), 'function CustomStateSet() {{ [native code] }}');
        eq(String(P.add), 'function add() {{ [native code] }}');
        eq(s.add('b'), undefined); s.add(1, 2); s.add(''); s.add('a b'); s.add('b');
        eq([s.size, [...s].join('|'), s.has('1'), s.has(1), s.has('2')].join(), '4,b|1||a b,true,true,false');
        eq([s.delete('1'), s.delete('1')].join(), 'true,false');
        const seen = [], to = {{}};
        s.forEach(function (v, k, set) {{ seen.push(v + ':' + (v === k) + (set === s) + (this === to)); }}, to);
        eq(seen.join(), 'b:truetruetrue,:truetruetrue,a b:truetruetrue');
        eq(msg(() => s.add()), "TypeError: Failed to execute 'add' on 'CustomStateSet': 1 argument required, but only 0 present.");
        eq(msg(() => s.has()), "TypeError: Failed to execute 'has' on 'CustomStateSet': 1 argument required, but only 0 present.");
        eq(msg(() => s.forEach(1)), "TypeError: Failed to execute 'forEach' on 'CustomStateSet': parameter 1 is not of type 'Function'.");
        eq(msg(() => P.add.call(new Set(), 'x')), 'TypeError: Illegal invocation');
        eq(msg(() => Object.getOwnPropertyDescriptor(P, 'size').get.call({{}})), 'TypeError: Illegal invocation');

        const it = s.values(), IP = Object.getPrototypeOf(it);
        eq(String(it), '[object CustomStateSet Iterator]');
        eq(String(Object.getPrototypeOf(IP)), '[object Set Iterator]');
        eq(Object.getOwnPropertyNames(IP).join(), 'next');
        const d = Object.getOwnPropertyDescriptor(IP, 'next');
        eq([d.enumerable, d.writable, d.configurable, d.value.length].join(), 'true,true,true,0');
        eq(msg(() => IP.next.call(new Set().values())), 'TypeError: Illegal invocation');
        eq([...s.entries()].map(e => e.join('=')).join(), 'b=b,=,a b=a b');
        eq([...s.keys()].join(), 'b,,a b');
        // Sigue viva mientras se recorre.
        const live = s.values();
        live.next(); s.add('z'); s.delete('');
        eq([...live].join(), 'a b,z');
        s.clear();
        eq([s.size, s.has('b')].join(), '0,false');
        "#
        ),
    );
}

#[test]
fn state_selector_reads_the_set() {
    let (mut w, _) = window();
    check(
        &mut w,
        &format!(
            r#"{DEFINE}
        const m = q => el.matches(q);
        eq([m(':state(on)'), m('x-s:state(on)')].join(), 'false,false');
        s.add('on');
        eq([m(':state(on)'), m(':STATE( on )'), m(':state(On)'), m(':not(:state(on))'), m('x-s:state(on):state(on)')].join(), 'true,true,false,false,true');
        eq(document.querySelector('body > :state(on)') === el, true);
        s.add('a b'); s.add('1'); s.add('--');
        eq([m(':state(a\\ b)'), m(':state(\\31 )'), m(':state(--)')].join(), 'true,true,true');
        for (const bad of [':state(1)', ':state(a b)', ':state("p")', ':state()', ':state(p,q)', ':state(-)', ':--p', '::state(p)'])
            throws(() => el.matches(bad), 'SyntaxError', bad);
        const sheet = new CSSStyleSheet();
        sheet.replaceSync(':state(on) {{ color: red }} x-s:state( \\31 ) {{ color: red }}');
        eq([...sheet.cssRules].map(r => r.selectorText).join(), ':state(on),x-s:state(\\31 )');
        s.delete('on');
        eq(m(':state(on)'), false);
        // Un elemento sin `attachInternals` no tiene estados.
        eq(document.body.matches(':state(on)'), false);
        "#
        ),
    );
}
