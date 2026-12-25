//! `Sanitizer`, `setHTML` y `Document.parseHTML`, con las salidas que da Chrome.
#![forbid(unsafe_code)]

mod common;
use common::*;

const HELPERS: &str = "
var run = (html, options) => { const el = document.createElement('div'); el.setHTML(html, options); return el.innerHTML; };
var unsafely = (html, options) => { const el = document.createElement('div'); el.setHTMLUnsafe(html, options); return el.innerHTML; };
var thrown = f => { try { f(); return 'nada'; } catch (e) { return e.name + ': ' + e.message; } };
var all = { sanitizer: {} };
var key = n => (n.namespace === 'http://www.w3.org/1999/xhtml' ? '' : n.namespace ? n.namespace.split('/').pop() + ':' : '-:') + n.name;
var lists = e => key(e) + (e.attributes ? '+' + e.attributes.map(key).join(' ') : '') + (e.removeAttributes ? '~' + e.removeAttributes.map(key).join(' ') : '');
0";

fn page(head: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><meta charset=utf-8>{head}<body><script>window.ran = []; </script>"));
    t.js(HELPERS);
    t
}

fn check(t: &mut Test, cases: &[(&str, &str)]) {
    for (code, expected) in cases {
        assert_eq!(t.js(code), *expected, "{code}");
    }
}

#[test]
fn by_default_only_safe_markup_is_left() {
    let mut t = page("");
    check(
        &mut t,
        &[
            (
                r#"run('<p onclick=a() id=x class=c title=t data-a=1 style="color:red">a<script>s</' + 'script><!--c--><iframe></iframe><object></object><embed></p><a href="javascript:alert(1)">j</a><a href=" JaVaScRiPt:x">k</a><a href="https://x/">l</a>')"#,
                r#"<p title="t">a</p><a>j</a><a>k</a><a href="https://x/">l</a>"#,
            ),
            (
                r##"run('<svg><script>x</' + 'script><use href="#a"></use><circle r=1 onload=x></circle><a xlink:href="javascript:1">t</a><a href="javascript:2">u</a></svg><math><mi href="javascript:3">m</mi></math>')"##,
                r#"<svg><circle r="1"></circle><a>t</a><a>u</a></svg><math><mi>m</mi></math>"#,
            ),
            (r#"run('<form action="javascript:1"><button formaction="javascript:2">b</button></form>')"#, ""),
            (r#"run('<template><p>t</p></template><custom-el a=1>c</custom-el><img src=x onerror=1 alt=q><video controls src=v></video>')"#, ""),
            (r#"run('<table><tr><td><a href="javascript:a()">x</a></td></tr></table>')"#, "<table><tbody><tr><td><a>x</a></td></tr></tbody></table>"),
        ],
    );
}

#[test]
fn an_open_configuration_still_drops_what_runs_code() {
    let mut t = page("");
    check(
        &mut t,
        &[
            (
                r#"run('<a href="javascript:1">a</a><area href="javascript:1"><base href="javascript:1"><form action="javascript:1"><input formaction="javascript:2"><button formaction="javascript:3">b</button></form><math><mi href="javascript:4">m</mi></math><link href="javascript:5">', all)"#,
                r#"<a>a</a><area><form><input><button>b</button></form><math><mi>m</mi></math><link href="javascript:5">"#,
            ),
            (
                r##"run('<svg><a href="javascript:1" xlink:href="javascript:2">t</a><image href="javascript:3"/><set attributeName="href" to="javascript:4"/><animate attributeName="xlink:href" values="javascript:5" from="a" to="b" by="c"/><animate attributeName="fill" values="red"/><animateTransform attributeName="href" to="x"/><use href="#a"/></svg>', all)"##,
                r#"<svg><a>t</a><image href="javascript:3"></image><set to="javascript:4"></set><animate values="javascript:5" from="a" to="b" by="c"></animate><animate attributeName="fill" values="red"></animate><animateTransform to="x"></animateTransform></svg>"#,
            ),
            (
                r##"run('<a href="java\tscript:1">1</a><a href="&#1;javascript:2">2</a><a href="&#x6A;avascript:3">3</a><a href="JAVASCRIPT:4">4</a><a href="vbscript:5">5</a><a ping="javascript:7" href="#">7</a><img src="javascript:8"><a onfoo=1 on=2 once=3 ONCLICK=4>9</a>', all)"##,
                r##"<a>1</a><a>2</a><a>3</a><a>4</a><a href="vbscript:5">5</a><a ping="javascript:7" href="#">7</a><img src="javascript:8"><a onfoo="1" on="2" once="3">9</a>"##,
            ),
            (
                r#"run('<svg><a onbegin=1 onfoo=2>x</a></svg><div onfoo=1 xlink:href=javascript:1></div><custom-x onclick=1 href="javascript:2"></custom-x>', all)"#,
                r#"<svg><a onfoo="2">x</a></svg><div onfoo="1" xlink:href="javascript:1"></div><custom-x href="javascript:2"></custom-x>"#,
            ),
        ],
    );
}

/// Los trucos de siempre para que un segundo analisis lea otra cosa: aqui no lo hay, y lo que
/// queda es lo que Chrome deja.
#[test]
fn markup_that_tries_to_change_on_reparsing() {
    let mut t = page("");
    t.js(r#"var tricks = [
        '<math><mtext><table><mglyph><style><img src=x onerror=ran.push(0)></style></mglyph></table></mtext></math>',
        '<svg></p><style><a title="</style><img src onerror=ran.push(1)>">',
        '<form><math><mtext></form><form><mglyph><style></math><img src onerror=ran.push(2)>',
        '<noscript><p title="</noscript><img src=x onerror=ran.push(3)>">',
        '<svg><style><img src=x onerror=ran.push(4)></style></svg>',
        '<math><annotation-xml encoding="text/html"><img src=x onerror=ran.push(5)></annotation-xml></math>',
        '<svg><foreignObject><p onclick=ran.push(6)>t<script>ran.push(6)</' + 'script></p></foreignObject></svg>',
        '<template><svg><a xlink:href="javascript:ran.push(7)">y</a></svg></template><img src=x onerror=ran.push(7)>',
    ];
    var made = [];
    var handled = el => [...el.querySelectorAll('*')].concat([...el.querySelectorAll('template')].flatMap(t => [...t.content.querySelectorAll('*')]))
        .filter(n => n.localName === 'script' || [...n.attributes].some(a => a.name.startsWith('on') || /^javascript:/i.test(a.value)));
    for (const options of [undefined, all]) for (const html of tricks) {
        const el = document.createElement('div');
        document.body.append(el);
        el.setHTML(html, options);
        made.push(handled(el).length);
    }
    0"#);
    t.settle();
    assert_eq!(t.js("made.join('') + ' ' + ran.join()"), "0000000000000000 ");
    check(
        &mut t,
        &[
            ("run(tricks[0])", "<math><mtext><table></table></mtext></math>"),
            ("run(tricks[1])", "<svg></svg><p></p>\"&gt;"),
            ("run(tricks[2])", ""),
            ("run(tricks[4])", "<svg></svg>"),
            ("run(tricks[5])", "<math></math>"),
            ("run(tricks[5], all)", r#"<math><annotation-xml encoding="text/html"><img src="x"></annotation-xml></math>"#),
            ("run(tricks[7], all)", "<template><svg><a>y</a></svg></template><img src=\"x\">"),
        ],
    );
}

#[test]
fn the_configuration_says_what_stays() {
    let mut t = page("");
    check(
        &mut t,
        &[
            (
                "run('<div id=a class=b data-c=1 lang=es>x<b>y</b><i>z</i></div>', { sanitizer: { elements: [{ name: 'div', attributes: ['lang'] }, 'b'], attributes: ['class'] } })",
                r#"<div class="b" lang="es">x<b>y</b></div>"#,
            ),
            (
                "run('<div id=a class=b data-c=1 lang=es>x<b class=q>y</b></div>', { sanitizer: { elements: [{ name: 'div', removeAttributes: ['class'] }, 'b'] } })",
                r#"<div id="a" data-c="1" lang="es">x<b class="q">y</b></div>"#,
            ),
            (
                "run('<div id=a class=b><b id=c class=d title=t>y</b></div>', { sanitizer: { removeAttributes: ['id'], elements: [{ name: 'div', attributes: ['title'] }, { name: 'b', removeAttributes: ['class'] }] } })",
                r#"<div><b title="t">y</b></div>"#,
            ),
            (
                "run('<div><span><b>x<script>1</' + 'script><p>q</p></b></span></div>', { sanitizer: { replaceWithChildrenElements: ['span', 'b', 'script'], removeElements: ['p'] } })",
                "<div>x</div>",
            ),
            ("run('<x-y>a<b>b</b></x-y><b>c</b>', { sanitizer: { elements: ['b'] } })", "<b>c</b>"),
            (
                "run('<b data-ok=1 data-=2 DATA-Up=3>c</b><!--k-->', { sanitizer: { elements: ['b'], attributes: [], dataAttributes: true, comments: true } })",
                r#"<b data-ok="1" data-="2" data-up="3">c</b><!--k-->"#,
            ),
            ("run('<b data-ok=1>c</b>', { sanitizer: { elements: ['b'], attributes: [] } })", "<b>c</b>"),
            ("unsafely('<p onclick=1>x<script>s</' + 'script></p>')", "<p onclick=\"1\">x<script>s</script></p>"),
            ("unsafely('<p onclick=1 id=i>x<script>s</' + 'script></p>', all)", "<p onclick=\"1\" id=\"i\">x<script>s</script></p>"),
            ("unsafely('<p onclick=1 id=i>x<script>s</' + 'script></p>', { sanitizer: 'default' })", "<p>x</p>"),
            ("unsafely('<p onclick=1 id=i>x</p>', { sanitizer: { removeAttributes: ['id'] } })", "<p onclick=\"1\">x</p>"),
            (
                "var s = new Sanitizer({ elements: ['p'] }); var before = run('<p>1</p><b>2</b>', { sanitizer: s }); s.allowElement('b'); before + ' ' + run('<p>1</p><b>2</b>', { sanitizer: s })",
                "<p>1</p> <p>1</p><b>2</b>",
            ),
        ],
    );
}

#[test]
fn get_gives_the_canonical_configuration() {
    let mut t = page("");
    check(
        &mut t,
        &[
            (
                "var d = new Sanitizer().get(); [Object.keys(d).join(), d.elements.length, d.attributes.length, d.comments, d.dataAttributes, d.javascriptURLs, d.processingInstructions.length].join(' ')",
                "attributes,comments,dataAttributes,elements,javascriptURLs,processingInstructions 121 58 false false false 0",
            ),
            ("lists(d.elements[0]) + ' ' + lists(d.elements.find(e => e.name === 'ol'))", "MathML:math+ ol+-:reversed -:start -:type"),
            (
                "JSON.stringify(new Sanitizer({}).get())",
                r#"{"comments":true,"javascriptURLs":true,"removeAttributes":[],"removeElements":[],"removeProcessingInstructions":[]}"#,
            ),
            ("JSON.stringify(new Sanitizer(null).get()) === JSON.stringify(new Sanitizer({}).get())", "true"),
            (
                "var c = new Sanitizer({ elements: ['div', { name: 'circle', namespace: 'http://www.w3.org/2000/svg' }, { name: 'b', namespace: '' }], attributes: ['id', { name: 'href', namespace: 'http://www.w3.org/1999/xlink' }] }).get(); c.elements.map(lists).join() + ' ' + c.attributes.map(key).join() + ' ' + c.dataAttributes",
                "-:b~,div~,svg:circle~ -:id,xlink:href true",
            ),
        ],
    );
    let invalid = "TypeError: Failed to construct 'Sanitizer': Invalid Sanitizer configuration.";
    for config in [
        "{ elements: ['div'], removeElements: [] }",
        "{ attributes: ['a'], removeAttributes: ['b'] }",
        "{ elements: ['div', 'div'] }",
        "{ elements: ['div'], replaceWithChildrenElements: ['div'] }",
        "{ replaceWithChildrenElements: ['html'] }",
        "{ elements: [{ name: 'a', attributes: ['id'], removeAttributes: ['x'] }] }",
        "{ attributes: ['id'], elements: [{ name: 'a', attributes: ['id'] }] }",
        "{ attributes: ['id'], elements: [{ name: 'a', removeAttributes: ['class'] }] }",
        "{ removeAttributes: ['id'], elements: [{ name: 'a', removeAttributes: ['id'] }] }",
        "{ attributes: ['data-x'], dataAttributes: true }",
        "{ attributes: ['id', 'id'] }",
        "{ elements: [], dataAttributes: true }",
        "{ removeElements: ['a'], replaceWithChildrenElements: ['a'] }",
    ] {
        assert_eq!(t.js(&format!("thrown(() => new Sanitizer({config}))")), invalid, "{config}");
    }
    check(
        &mut t,
        &[
            (
                "thrown(() => new Sanitizer('x'))",
                "TypeError: Failed to construct 'Sanitizer': The provided value 'x' is not a valid enum value of type SanitizerPresets.",
            ),
            (
                "thrown(() => new Sanitizer({ elements: [{}] }))",
                "TypeError: Failed to construct 'Sanitizer': Failed to read the 'elements' property from 'SanitizerConfig': Failed to read the 'name' property from 'SanitizerElementNamespace': Required member is undefined.",
            ),
            (
                "thrown(() => new Sanitizer({ elements: 'div' }))",
                "TypeError: Failed to construct 'Sanitizer': Failed to read the 'elements' property from 'SanitizerConfig': The provided value cannot be converted to a sequence.",
            ),
            (
                "thrown(() => run('x', { sanitizer: 5 }))",
                "TypeError: Failed to execute 'setHTML' on 'Element': Failed to read the 'sanitizer' property from 'SetHTMLOptions': The provided value '5' is not a valid enum value of type SanitizerPresets.",
            ),
            ("thrown(() => run('x', 5))", "TypeError: Failed to execute 'setHTML' on 'Element': The provided value is not of type 'SetHTMLOptions'."),
            ("thrown(() => document.body.setHTML())", "TypeError: Failed to execute 'setHTML' on 'Element': 1 argument required, but only 0 present."),
            ("thrown(() => Sanitizer.prototype.get.call({}))", "TypeError: Illegal invocation"),
        ],
    );
}

#[test]
fn the_methods_change_the_configuration() {
    let mut t = page("");
    check(
        &mut t,
        &[
            (
                "var s = new Sanitizer({ elements: ['p'], attributes: ['id'] }); [s.allowElement({ name: 'b', attributes: ['id', 'title'] }), s.allowElement({ name: 'i', removeAttributes: ['id'] }), s.removeAttribute('id'), s.allowAttribute('data-z'), s.setDataAttributes(true), s.allowAttribute('data-y'), s.replaceElementWithChildren('p'), s.replaceElementWithChildren('html'), s.allowElement('p')].join()",
                "true,true,true,false,false,false,true,false,true",
            ),
            ("var g = s.get(); g.elements.map(lists).join() + ' ' + g.attributes.length + ' ' + g.replaceWithChildrenElements.length", "b+-:title,i~,p~ 0 0"),
            (
                "var d = new Sanitizer(); [d.allowElement('p'), d.allowElement({ name: 'p', attributes: ['id'] }), d.removeElement('div'), d.allowAttribute('id'), d.allowAttribute('title'), d.removeAttribute('title'), d.setDataAttributes(true), d.allowAttribute('data-q'), d.setJavascriptURLs(true), d.removeUnsafe(), d.removeUnsafe()].join()",
                "true,true,true,true,false,true,true,false,true,false,false",
            ),
            ("var o = new Sanitizer({}); [o.removeUnsafe(), o.removeUnsafe()].join()", "true,false"),
            (
                "var u = o.get(); u.removeElements.map(key).join() + ' ' + u.javascriptURLs + ' ' + u.removeAttributes.some(a => a.name === 'onclick')",
                "base,embed,frame,iframe,object,script,svg:script,svg:use false true",
            ),
            (
                "var r = new Sanitizer({ removeElements: ['p'], removeAttributes: [] }); [r.allowElement('p'), r.removeElement('i'), r.allowElement({ name: 'div', attributes: ['id'] }), r.allowAttribute('id'), r.removeAttribute('onclick'), r.setComments(true), r.setComments(false)].join()",
                "true,true,false,false,true,false,true",
            ),
            (
                "var pi = new Sanitizer({ processingInstructions: ['a', { target: 'b' }] }); [pi.allowProcessingInstruction('c'), pi.removeProcessingInstruction('a'), pi.get().processingInstructions.map(p => p.target).join('')].join()",
                "true,true,bc",
            ),
        ],
    );
}

#[test]
fn shadow_roots_documents_and_contexts() {
    let mut t = page("");
    check(
        &mut t,
        &[
            (
                "var h = document.createElement('div'); h.setHTML('<div><template shadowrootmode=open><b onclick=1>s</b></template>l</div>'); h.innerHTML + ' ' + (h.firstChild.shadowRoot === null)",
                "<div>l</div> true",
            ),
            (
                "h.setHTML('<div><template shadowrootmode=open><b onclick=1>s</b></template>l</div>', all); h.innerHTML + ' ' + h.firstChild.shadowRoot.innerHTML",
                "<div>l</div> <b>s</b>",
            ),
            (
                "var root = document.createElement('div').attachShadow({ mode: 'open' }); root.setHTML('<p onclick=1>x<script>1</' + 'script>'); root.innerHTML",
                "<p>x</p>",
            ),
            ("var tm = document.createElement('template'); tm.setHTML('<div><template><p onclick=1>x</p></template></div>'); tm.innerHTML", "<div></div>"),
            // En un `<script>` no se mete nada.
            ("var sc = document.createElement('script'); sc.textContent = 'a'; sc.setHTML('b()'); sc.textContent", "a"),
            (
                "var sv = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); sv.setHTML('<script>1</' + 'script><circle onclick=1 />'); sv.innerHTML",
                "<circle></circle>",
            ),
            (
                "var doc = Document.parseHTML('<title>t</title><p onclick=1>x<script>ran.push(1)</' + 'script><img src=x onerror=ran.push(2)>'); [doc.documentElement.outerHTML, doc.URL, doc.contentType, doc.compatMode, doc.defaultView].join(' ')",
                "<html><head><title>t</title></head><body><p>x</p></body></html> about:blank text/html BackCompat ",
            ),
            ("Document.parseHTMLUnsafe('<p onclick=1 id=a>x</p>', { sanitizer: { removeAttributes: ['id'] } }).body.innerHTML", "<p onclick=\"1\">x</p>"),
            ("Document.parseHTML('<p onclick=1 id=a>x</p><!--c-->', all).body.innerHTML", "<p id=\"a\">x</p>"),
        ],
    );
    t.settle();
    assert_eq!(t.js("ran.length"), "0");
}

#[test]
fn trusted_types_still_guard_the_unfiltered_sinks() {
    let mut t = page("<meta http-equiv=content-security-policy content=\"require-trusted-types-for 'script'\">");
    let refused = t.js("thrown(() => unsafely('<b>x</b>', all))");
    assert!(refused.starts_with("TypeError: ") && refused.contains("TrustedHTML"), "{refused}");
    let refused = t.js("thrown(() => Document.parseHTMLUnsafe('<b>x</b>', all))");
    assert!(refused.contains("TrustedHTML"), "{refused}");
    check(
        &mut t,
        &[
            // Los filtrados no son sumideros.
            ("run('<b onclick=1>x</b>')", "<b>x</b>"),
            ("Document.parseHTML('<b onclick=1>x</b>').body.innerHTML", "<b>x</b>"),
            (
                "var p = trustedTypes.createPolicy('p', { createHTML: s => s }); unsafely(p.createHTML('<b onclick=1>x</b>'), { sanitizer: 'default' })",
                "<b>x</b>",
            ),
        ],
    );
}

#[test]
fn what_is_left_next_to_each_other_is_one_text() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><meta charset=utf-8><body></body>");
    t.js("var d = document.createElement('div'); var texts = e => [...e.childNodes].map(n => n.nodeType === 3 ? n.data : n.nodeName + '(' + texts(n) + ')').join('|'); 0");
    assert_eq!(t.js("d.setHTML('a <!-- c --> b', { sanitizer: { comments: false } }); texts(d)"), "a  b");
    assert_eq!(t.js("d.setHTML('x<script>y<\\/script>z'); texts(d)"), "xz");
    assert_eq!(
        t.js("d.setHTML('<div>test<div>p</div>tt<p>div</p></div>', { sanitizer: { elements: ['p'], replaceWithChildrenElements: ['div'] } }); texts(d)"),
        "testptt|P(div)"
    );
    assert_eq!(t.js("d.setHTML('<b>1<p>foo</b>bar', { sanitizer: { replaceWithChildrenElements: ['b'] } }); texts(d)"), "1|P(foobar)");
    assert_eq!(t.js("d.setHTMLUnsafe('a<i></i>b<u>c</u>d', { sanitizer: { removeElements: ['i'], replaceWithChildrenElements: ['u'] } }); texts(d)"), "abcd");
}
