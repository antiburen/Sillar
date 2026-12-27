//! CSSOM visto por los scripts: clases de las reglas, identidad y listas vivas, `insertRule` y
//! `deleteRule`, `@keyframes`, `@font-face`, `@import`, `CSS` y lo que enumeran los estilos.
#![forbid(unsafe_code)]

mod common;
use common::*;

/// Pagina con la hoja `css` y `$`, la hoja para los scripts.
fn page(css: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style id=s>{css}</style><body style='margin:0'><div id=a></div>
         <script>var $ = document.getElementById('s').sheet; var a = document.getElementById('a');
         function err(f) {{ try {{ f(); return 'no' }} catch (e) {{ return e.name }} }}
         function names(o) {{ const out = []; for (let p = Object.getPrototypeOf(o); p !== Object.prototype; p = Object.getPrototypeOf(p)) out.push(p[Symbol.toStringTag]); return out.join(' ') }}</script>"
    ));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

#[test]
fn every_applied_at_rule_has_its_interface() {
    let mut t = page(
        "@namespace svg url(http://www.w3.org/2000/svg); @layer x, y; @media screen { p {} } @supports (display: grid) { p {} }
         @container c (min-width: 1px) { p {} } @layer base.sub { p {} } @font-face { font-family: f; src: url(f.woff2) }
         @keyframes k { from { top: 0 } } p { color: red; & b {} top: 0 } @unknown;",
    );
    let got = t.js("[...$.cssRules].map(r => r.constructor.name + ':' + r.type).join(' ')");
    assert_eq!(
        got,
        "CSSNamespaceRule:10 CSSLayerStatementRule:0 CSSMediaRule:4 CSSSupportsRule:12 CSSContainerRule:0 CSSLayerBlockRule:0 CSSFontFaceRule:5 CSSKeyframesRule:7 CSSStyleRule:1"
    );
    assert_eq!(t.js("names($.cssRules[2])"), "CSSMediaRule CSSConditionRule CSSGroupingRule CSSRule");
    assert_eq!(t.js("names($.cssRules[5])"), "CSSLayerBlockRule CSSGroupingRule CSSRule");
    assert_eq!(t.js("names($.cssRules[8])"), "CSSStyleRule CSSGroupingRule CSSRule");
    assert_eq!(t.js("names($.cssRules[8].cssRules[1])"), "CSSNestedDeclarations CSSRule");
    assert_eq!(
        t.js("const r = $.cssRules; [r[0].prefix, r[0].namespaceURI, r[1].nameList, Object.isFrozen(r[1].nameList), r[2].conditionText, r[2].media.mediaText, r[3].conditionText, r[4].containerName, r[4].containerQuery, r[5].name, r[7].name].join('|')"),
        "svg|http://www.w3.org/2000/svg|x,y|true|screen|screen|(display: grid)|c|(min-width: 1px)|base.sub|k"
    );
}

#[test]
fn rule_objects_keep_their_identity_and_lists_are_live() {
    let mut t = page("@media screen { #a { height: 5px } } #a { width: 1px }");
    assert_eq!(
        t.js("var m = $.cssRules[0], c = m.cssRules[0], l = m.cssRules, all = $.cssRules;
              [$.cssRules === all, m === all[0], m.cssRules === l, c === l[0], c.parentRule === m, c.parentStyleSheet === $, c.style === c.style, c.style.parentRule === c].join()"),
        "true,true,true,true,true,true,true,true"
    );
    // Las listas ya entregadas ven las inserciones, y los objetos siguen apuntando a su regla.
    assert_eq!(
        t.js("$.insertRule('#a { margin-top: 1px }'); [all.length, all[1] === m, m.cssText.startsWith('@media'), all.item(2).cssText].join()"),
        "3,true,true,#a { width: 1px; }"
    );
    assert_eq!(
        t.js("m.insertRule('#a { left: 3px }', 0); [l.length, l[1] === c, c.cssText, l[0].cssText].join()"),
        "2,true,#a { height: 5px; },#a { left: 3px; }"
    );
    // La quitada deja de pertenecer a la hoja, y sus hijas conservan a su madre.
    assert_eq!(
        t.js("$.deleteRule(1); [m.parentStyleSheet, m.parentRule, c.parentRule === m, c.parentStyleSheet, l.length, all.length].map(String).join()"),
        "null,null,true,null,2,2"
    );
    assert_eq!(t.js("c.style.height = '9px'; c.cssText + ' ' + getComputedStyle(a).height"), "#a { height: 9px; } 0px");
    assert_eq!(t.js("m.cssRules[1] === c && m.cssText.includes('9px')"), "true");
}

#[test]
fn insert_and_delete_change_what_is_painted() {
    let mut t = page("@media screen { } #a { & { width: 10px } } @layer l {}");
    t.js("$.cssRules[0].insertRule('#a { height: 7px }')");
    assert_eq!(&t.rect("a")[2..], [10.0, 7.0]);
    t.js("$.cssRules[0].deleteRule(0)");
    assert_eq!(t.rect("a")[3], 0.0);
    // Anidadas: declaraciones sueltas, reglas relativas y grupos.
    assert_eq!(t.js("$.cssRules[1].insertRule('height: 8px', 1)"), "1");
    assert_eq!(t.rect("a")[3], 8.0);
    assert_eq!(
        t.js("$.cssRules[1].insertRule('@media screen { min-height: 20px }', 2); $.cssRules[1].cssRules[2].cssRules[0].constructor.name"),
        "CSSNestedDeclarations"
    );
    assert_eq!(t.rect("a")[3], 20.0);
    // Cambiar el selector de fuera arrastra a las anidadas.
    t.js("$.cssRules[1].selectorText = '#nadie'");
    assert_eq!(&t.rect("a")[2..], [1024.0f32.min(t.rect("a")[2]), 0.0]);
    assert!(t.rect("a")[2] > 10.0);
    assert_eq!(t.js("$.cssRules[2].insertRule('#a { height: 3px }'); $.cssRules[2].cssRules.length"), "1");
    assert_eq!(t.rect("a")[3], 3.0);
}

#[test]
fn insert_rule_errors() {
    let mut t = page("@import url(data:text/css,); a { top: 1px } @media screen {}");
    let got = t.js(
        "var m = $.cssRules[2], s = $.cssRules[1];
         [err(() => $.insertRule('z{}', 0)), err(() => $.insertRule('@import url(x.css);', 2)), err(() => $.insertRule('@namespace url(x);', 1)),
          err(() => $.insertRule('z{}', 9)), err(() => $.insertRule('z{} y{}')), err(() => $.insertRule('@frob;', 1)), err(() => $.deleteRule(9)),
          err(() => m.insertRule('@import url(x.css);')), err(() => m.insertRule('color: red')), err(() => s.insertRule('@font-face {}')),
          err(() => new CSSStyleSheet().insertRule('@import url(x.css);')), err(() => m.insertRule('@font-face {}')), err(() => $.insertRule('a{}', 1))].join()",
    );
    assert_eq!(
        got,
        "HierarchyRequestError,HierarchyRequestError,InvalidStateError,IndexSizeError,SyntaxError,SyntaxError,IndexSizeError,HierarchyRequestError,SyntaxError,HierarchyRequestError,SyntaxError,no,no"
    );
    // La profundidad esta acotada: sin error, recorrer la hoja desbordaria la pila.
    let deep = t.js("var n = $.cssRules[3], i = 0; var e = err(() => { for (; i < 2000; i++) { n.insertRule('@media screen {}'); n = n.cssRules[0] } }); e + ' ' + (i < 2000 && $.cssRules[3].cssText.length > 0)");
    assert_eq!(deep, "HierarchyRequestError true");
}

#[test]
fn keyframes_rules() {
    let mut t = page("@keyframes k { from { width: 1px } 50%, to { width: 2px } } #a { width: 100px; animation: k 10s steps(1, end) infinite paused }");
    assert_eq!(
        t.js("var k = $.cssRules[0]; [k.length, k[0].keyText, k[1].keyText, k.cssRules[1] === k[1], k[0].parentRule === k].join('|')"),
        "2|0%|50%, 100%|true|true"
    );
    assert_eq!(t.rect("a")[2], 1.0);
    t.js("k[0].style.width = '30px'");
    assert_eq!(t.rect("a")[2], 30.0);
    assert_eq!(
        t.js("k.appendRule('25% { width: 4px }'); k.appendRule('nada'); [k.length, k.findRule('25%').style.width, k.findRule('from') === k[0], k.findRule('50%'), k.findRule('50%, to') === k[1]].map(String).join()"),
        "3,4px,true,null,true"
    );
    assert_eq!(
        t.js("var gone = k[2]; k.deleteRule('25%'); [k.length, k[2], gone.parentStyleSheet, gone.cssText].map(String).join('|')"),
        "2|undefined|null|25% { width: 4px; }"
    );
    assert_eq!(t.js("k[0].keyText = 'to'; [k[0].keyText, err(() => k[0].keyText = 'x')].join()"), "100%,SyntaxError");
    // Con otro nombre, la animacion deja de encontrarla.
    t.js("k.name = 'otra'");
    assert_eq!(t.rect("a")[2], 100.0);
}

#[test]
fn font_face_and_media_list() {
    let mut t = page("@font-face {} @media screen { }");
    assert_eq!(
        t.js("var f = $.cssRules[0].style; f.fontFamily = 'X'; f.setProperty('src', 'url(x.woff2)'); f.fontWeight = 'banana'; [f.length, f[0], f.getPropertyValue('font-family'), f.fontWeight, $.cssRules[0].cssText].join('|')"),
        "2|font-family|X||@font-face { font-family: X; src: url(x.woff2); }"
    );
    assert_eq!(
        t.js("var m = $.cssRules[1], l = m.media; l.appendMedium('print'); [l.length, l[1], l.item(0), l.mediaText, m.conditionText, [...l].length, String(l), l === m.media].join('|')"),
        "2|print|screen|screen, print|screen, print|2|screen, print|true"
    );
    assert_eq!(t.js("l.deleteMedium('screen'); [m.cssText.split(' {')[0], err(() => l.deleteMedium('tv'))].join()"), "@media print,NotFoundError");
    // Los medios de la hoja tambien se escriben, y cuentan.
    t.js("$.insertRule('#a { height: 4px }', 2); $.media.mediaText = 'print'");
    assert_eq!(t.rect("a")[3], 0.0);
    t.js("$.media = 'screen'");
    assert_eq!(t.rect("a")[3], 4.0);
}

#[test]
fn import_rules_and_their_sheets() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/i.css", "text/css", "#a { height: 6px }");
    t.load(
        "<!DOCTYPE html><style id=s>@import url(i.css) layer(x.y) supports(display: grid) screen;</style><body><div id=a></div>
         <script>onload = () => { const $ = document.getElementById('s').sheet, r = $.cssRules[0], i = r.styleSheet;
           console.log([r.constructor.name, r.href.endsWith('i.css'), r.layerName, r.supportsText, r.media.mediaText, i.ownerRule === r, i.parentStyleSheet === $, i === r.styleSheet, i.cssRules.length].join('|'));
           console.log(r.cssText);
           i.insertRule('#a { width: 9px }', 1) };</script>",
    );
    t.tick(20);
    assert!(t.errors().is_empty(), "{:?} {:?}", t.errors(), t.urls());
    assert_eq!(t.logs(), ["CSSImportRule|true|x.y|display: grid|screen|true|true|true|1", "@import url(\"i.css\") layer(x.y) supports(display: grid) screen;"]);
    assert_eq!(&t.rect("a")[2..], [9.0, 6.0]);
}

/// CSSOM, "origin-clean flag": una hoja de otro origen sin CORS se aplica, pero sus reglas no se ven
/// ni se cambian, tampoco las de lo que importa; con CORS, o del propio origen, si.
#[test]
fn rules_of_another_origin_are_not_shown() {
    let mut t = Test::scripted();
    t.resource("https://otro.test/o.css", "text/css", "@import url(https://example.test/dir/own.css); #a { width: 7px }");
    t.resource("https://otro.test/i.css", "text/css", "#a { margin-left: 2px }");
    t.resource("https://example.test/dir/own.css", "text/css", "#a { height: 6px }");
    t.load(
        "<!DOCTYPE html><link id=o rel=stylesheet href='https://otro.test/o.css'><link id=c rel=stylesheet href='https://otro.test/o.css' crossorigin>
         <link id=own rel=stylesheet href='own.css'><style id=s>@import url(https://otro.test/i.css);</style><body style='margin:0'><div id=a></div>",
    );
    t.tick(20);
    // Se aplica todo.
    assert_eq!(&t.rect("a")[..], [2.0, 0.0, 7.0, 6.0]);
    let tried =
        "(s) => [() => s.cssRules, () => s.rules, () => s.insertRule('p {}'), () => s.deleteRule(0), () => s.addRule('p', 'top: 0'), () => s.removeRule(0)]
        .map(f => { try { f(); return 'ok' } catch (e) { return e instanceof DOMException ? e.name : String(e) } }).join()";
    let denied = ["SecurityError"; 6].join(",");
    let sheet = |id: &str| format!("document.getElementById('{id}').sheet");
    assert_eq!(t.js(&format!("({tried})({})", sheet("o"))), denied);
    assert_eq!(t.js(&format!("({tried})({}.cssRules[0].styleSheet)", sheet("s"))), denied);
    // Lo que no son reglas se sigue viendo, y se puede apagar.
    assert_eq!(
        t.js("const o = document.getElementById('o').sheet; [o.href, o.disabled, o.ownerNode.id, document.styleSheets[0] === o].join()"),
        "https://otro.test/o.css,false,o,true"
    );
    // Los argumentos se convierten antes, como manda Web IDL.
    assert_eq!(t.js("try { o.insertRule() } catch (e) { e.name }"), "TypeError");
    for own in ["c", "own", "s"] {
        assert_eq!(t.js(&format!("{}.cssRules.length > 0", sheet(own))), "true", "{own}");
    }
    assert_eq!(t.js(&format!("{}.cssRules[0].styleSheet.cssRules[0].cssText", sheet("c"))), "#a { height: 6px; }");
    assert_eq!(t.js(&format!("({tried})({})", sheet("own"))), ["ok"; 6].join(","));
    // Quitada del documento sigue cerrada.
    assert_eq!(t.js(&format!("document.getElementById('o').remove(); ({tried})(o)")), denied);
}

#[test]
fn replace_sync_detaches_the_old_rules() {
    let mut t = page("");
    assert_eq!(
        t.js("var k = new CSSStyleSheet(); k.replaceSync('#a { height: 2px }'); document.adoptedStyleSheets = [k]; var l = k.cssRules, old = l[0];
              k.replaceSync('#a { height: 3px } b {}'); [l === k.cssRules, l.length, old.parentStyleSheet, old.cssText, l[0] === old].map(String).join('|')"),
        "true|2|null|#a { height: 2px; }|false"
    );
    assert_eq!(t.rect("a")[3], 3.0);
}

#[test]
fn css_is_a_namespace() {
    let mut t = page("");
    // Como pide WebIDL: el atributo y despues las operaciones, en el orden de sus IDL. Chrome las da por nombre.
    assert_eq!(
        t.js("[typeof CSS, String(CSS), Object.keys(CSS).join(), CSS.supports.length].join('|')"),
        "object|[object CSS]|highlights,escape,supports,registerProperty,number,percent,cap,ch,em,ex,ic,lh,rcap,rch,rem,rex,ric,rlh,vw,vh,vi,vb,vmin,vmax,svw,svh,svi,svb,svmin,svmax,lvw,lvh,lvi,lvb,lvmin,lvmax,dvw,dvh,dvi,dvb,dvmin,dvmax,cqw,cqh,cqi,cqb,cqmin,cqmax,cm,mm,Q,in,pt,pc,px,deg,grad,rad,turn,s,ms,Hz,kHz,dpi,dpcm,dppx,fr,x|1"
    );
    assert_eq!(
        t.js("[CSS.supports('selector(a > b)'), CSS.supports('selector(a, b)'), CSS.supports('selector(::first-line)'), CSS.supports('color: red'), CSS.supports('color', 'red'), CSS.supports('color', 'red !important'), CSS.supports('not selector(:frob)')].join()"),
        "true,false,false,true,true,false,true"
    );
}

#[test]
fn style_objects_enumerate_the_supported_properties() {
    let mut t = page("#a { --z: 1; --b: 2 }");
    assert_eq!(
        t.js("var k = []; for (const n in a.style) k.push(n); var own = Object.keys(a.style), sorted = [...own].sort();
              [own.join() === sorted.join(), ['alignContent', 'fill', 'float', 'margin', 'webkitTransform', 'wordWrap'].every(n => own.includes(n) && k.includes(n)),
               k.includes('cssText'), own.some(n => n.includes('-')), own.includes('MozTransform'), 'margin-top' in a.style, Object.getOwnPropertyDescriptor(a.style, 'color').enumerable].join()"),
        "true,true,true,false,false,true,true"
    );
    assert_eq!(
        t.js("var c = getComputedStyle(a), n = [...c]; var custom = n.filter(x => x.startsWith('--')), plain = n.filter(x => x[0] !== '-'), webkit = n.filter(x => x.startsWith('-webkit-'));
              [custom.join(), n.slice(-2).join() === custom.join(), plain.join() === [...plain].sort().join(), n.indexOf(webkit[0]) === plain.length,
               n.includes('fill'), n.includes('margin'), n.every(x => c.getPropertyValue(x) !== undefined), c.length === n.length, c.item(0), c.cssText].join('|')"),
        "--b,--z|true|true|true|true|false|true|true|accent-color|"
    );
}

/// Propiedades registradas: los valores que da Chrome 159 para la misma pagina.
const REGISTERED: &str = "
    @property --a { syntax: '<length>'; inherits: false; initial-value: 5px }
    @property --b { syntax: '<color>'; inherits: true; initial-value: red }
    @property --c { syntax: '*'; inherits: false }
    @property --d { syntax: '<length>'; inherits: false }
    @property --g { syntax: '<length>'; inherits: false; initial-value: 1em }
    @property --h { syntax: 'foo | <number>+'; inherits: false; initial-value: foo }
    @property --i { syntax: '<length-percentage>'; inherits: false; initial-value: calc(50% + 1in) }
    @property --k { syntax: '<angle>'; inherits: false; initial-value: 0.25turn }
    @property --r { syntax: '<integer>'; inherits: false; initial-value: 3 }
    @property --z { syntax: '<length>+'; inherits: false; initial-value: 1px 2em }
    @property notdashed { syntax: '*'; inherits: false }
    @property --dup { syntax: '<number>'; inherits: false; initial-value: 1 }
    @property --dup { syntax: '<number>'; inherits: false; initial-value: 2 }
    #t { font-size: 20px; --a: 2em; --b: hsl(120 100% 50%); --d: foo; --h: 1 2 3; --i: 10%; --k: 100grad; --r: 2.5 }
    #u { --a: initial; --b: inherit }
    #v { --a: inherit; --c: unset; --b: unset }
    #w { --a: unset; width: var(--a, 77px) }
    #bad { --a: red; width: var(--a, 77px); height: var(--d, 9px) }";

fn registered_page() -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style id=s>{REGISTERED}</style><body><div id=t><div id=u></div><div id=v></div><div id=w></div></div><div id=bad></div><div id=plain></div>
         <script>var $ = document.getElementById('s').sheet;
         function v(id, ...names) {{ const cs = getComputedStyle(document.getElementById(id)); return names.map(n => cs.getPropertyValue('--' + n)).join('|') }}
         function err(f) {{ try {{ f(); return 'ok' }} catch (e) {{ return e.name }} }}</script>"
    ));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

#[test]
fn registered_properties_compute_by_their_syntax() {
    let mut t = registered_page();
    let names = "'a','b','c','d','g','h','i','k','r','z','dup'";
    assert_eq!(t.js(&format!("v('t', {names})")), "40px|rgb(0, 255, 0)||foo||1 2 3|10%|90deg|3||2");
    assert_eq!(t.js(&format!("v('u', {names})")), "5px|rgb(0, 255, 0)||foo||foo|calc(50% + 96px)|90deg|3||2");
    assert_eq!(t.js("v('v', 'a', 'b', 'd', 'h')"), "40px|rgb(0, 255, 0)|foo|foo");
    assert_eq!(t.js("v('w', 'a') + ' ' + getComputedStyle(w).width"), "5px 5px");
    // Invalido al computarlo: el inicial, no el respaldo de `var()`; sin registrar, si.
    assert_eq!(t.js("v('bad', 'a') + ' ' + getComputedStyle(bad).width + ' ' + getComputedStyle(bad).height"), "5px 5px 9px");
    assert_eq!(t.js("v('plain', 'a', 'b', 'h')"), "5px|rgb(255, 0, 0)|foo");
}

#[test]
fn property_rules_appear_in_the_cssom_when_they_are_valid() {
    let mut t = registered_page();
    assert_eq!(
        t.js("[...$.cssRules].filter(r => r.constructor.name === 'CSSPropertyRule').map(r => r.name).join()"),
        "--a,--b,--c,--h,--i,--k,--r,--dup,--dup"
    );
    assert_eq!(t.js("const r = $.cssRules; [r[0].syntax, r[0].inherits, r[0].initialValue, r[2].initialValue, r[0].type].join('|')"), "<length>|false|5px||0");
    assert_eq!(t.js("$.cssRules[0].cssText"), "@property --a { syntax: \"<length>\"; inherits: false; initial-value: 5px; }");
    assert_eq!(t.js("$.cssRules[2].cssText"), "@property --c { syntax: \"*\"; inherits: false; }");
    assert_eq!(t.js("$.cssRules[2].initialValue === null"), "true");
}

#[test]
fn register_property_validates_and_wins_over_the_rule() {
    let mut t = registered_page();
    let reg = |d: &str| format!("err(() => CSS.registerProperty({d}))");
    for (definition, result) in [
        ("{name:'--rp', syntax:'<length>', inherits:false, initialValue:'3px'}", "ok"),
        ("{name:'--rp', syntax:'<length>', inherits:false, initialValue:'3px'}", "InvalidModificationError"),
        ("{name:'--a', syntax:'<number>', inherits:false, initialValue:'7'}", "ok"),
        ("{name:'x', inherits:false}", "SyntaxError"),
        ("{name:'--q1', syntax:'<length>', inherits:false}", "SyntaxError"),
        ("{name:'--q2', syntax:'<length>', inherits:false, initialValue:'1em'}", "SyntaxError"),
        ("{name:'--q3', syntax:'<bad>', inherits:false}", "SyntaxError"),
        ("{name:'--q4'}", "TypeError"),
        ("{name:'--q5', inherits:true}", "ok"),
        ("{name:'--q6', inherits:true, initialValue:'var(--a)'}", "SyntaxError"),
        ("{name:'--q7', inherits:true, initialValue:' 1px '}", "ok"),
    ] {
        assert_eq!(t.js(&reg(definition)), result, "{definition}");
    }
    assert_eq!(t.js("v('plain', 'a', 'rp', 'q7')"), "7|3px|1px");
}

#[test]
fn a_new_style_element_counts_for_computed_style_at_once() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>#x { width: 10px }</style><div id=x></div>");
    t.paint();
    assert_eq!(
        t.js("const s = document.createElement('style'); s.textContent = '#x { height: 7px }'; document.head.append(s);
              const before = getComputedStyle(x).height; s.textContent = '#x { height: 9px }';
              before + ' ' + getComputedStyle(x).height"),
        "7px 9px"
    );
    // El de un arbol de sombra no sale de el.
    assert_eq!(
        t.js("const h = document.createElement('div'); document.body.append(h);
              h.attachShadow({mode: 'open'}).innerHTML = '<style>#x { height: 3px }</style>';
              getComputedStyle(x).height"),
        "9px"
    );
    t.paint();
    assert_eq!(t.js("getComputedStyle(x).height"), "9px");
}

#[test]
fn registrations_follow_the_style_sheets() {
    let mut t = registered_page();
    // Las hojas de un arbol de sombra no registran.
    assert_eq!(
        t.js("var h = document.createElement('div'); document.body.append(h); var s = h.attachShadow({mode:'open'});
              s.innerHTML = '<style>@property --sh { syntax: \"<length>\"; inherits: false; initial-value: 8px }</style><div></div>';
              '[' + getComputedStyle(s.querySelector('div')).getPropertyValue('--sh') + v('plain', 'sh') + ']'"),
        "[]"
    );
    assert_eq!(
        t.js("var late = document.createElement('style'); late.textContent = '@property --late { syntax: \"<number>\"; inherits: false; initial-value: 4 }';
              document.head.append(late); v('plain', 'late')"),
        "4"
    );
    // La hoja se retira al acabar la tarea que quito el elemento.
    t.js("late.remove()");
    assert_eq!(t.js("v('plain', 'late')"), "");
    assert_eq!(
        t.js("var more = document.createElement('style'); more.textContent = '@layer z { @property --ly { syntax: \"<number>\"; inherits: false; initial-value: 1 } } @property --ly { syntax: \"<number>\"; inherits: false; initial-value: 2 } @layer y { @property --ly { syntax: \"<number>\"; inherits: false; initial-value: 3 } } @media (min-width: 1px) { @property --md { syntax: \"<number>\"; inherits: false; initial-value: 5 } } #plain { @property --ns { syntax: \"<number>\"; inherits: false; initial-value: 6 } }';
              document.head.append(more); v('plain', 'ly', 'md', 'ns')"),
        "2|5|"
    );
}

#[test]
fn registered_values_follow_their_inheritance() {
    let mut t = registered_page();
    // Cambiar en el padre lo que no se hereda solo llega a quien lo pide con `inherit`; lo que se
    // hereda, a todos.
    assert_eq!(t.js("t.style.setProperty('--a', '9px'); [v('t','a'), v('u','a'), v('v','a'), v('w','a')].join()"), "9px,5px,9px,5px");
    assert_eq!(
        t.js("t.style.setProperty('--b', 'blue'); [v('t','b'), v('u','b'), v('v','b'), v('plain','b')].join('/')"),
        "rgb(0, 0, 255)/rgb(0, 0, 255)/rgb(0, 0, 255)/rgb(255, 0, 0)"
    );
    // Los `em` se computan con la fuente del elemento y se heredan ya en pixeles.
    assert_eq!(t.js("t.style.cssText = '--a: 2em; font-size: 10px'; [v('t','a'), v('v','a')].join()"), "20px,20px");
    assert_eq!(t.js("t.style.fontSize = '12px'; [v('t','a'), v('v','a')].join()"), "24px,24px");
}

#[test]
fn a_font_size_cycle_with_a_registered_property_leaves_it_initial() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>@property --cyc { syntax: '<length>'; inherits: false; initial-value: 3px }
         #f { font-size: 10px; --cyc: 2em; font-size: var(--cyc) }</style><div id=f></div>",
    );
    assert_eq!(t.js("const cs = getComputedStyle(f); cs.fontSize + ' ' + cs.getPropertyValue('--cyc')"), "16px 3px");
}

#[test]
fn registered_properties_animate_by_their_type() {
    let mut t = page(
        "@property --l { syntax: '<length>'; inherits: false; initial-value: 0px }
         @property --c { syntax: '<color>'; inherits: true; initial-value: black }
         @property --n { syntax: '<number>'; inherits: false; initial-value: 0 }
         @property --i { syntax: '<integer>'; inherits: false; initial-value: 0 }
         @property --a-n { syntax: '<angle>'; inherits: false; initial-value: 0deg }
         @property --lp { syntax: '<length-percentage>'; inherits: false; initial-value: 0px }
         @property --k { syntax: 'a | b'; inherits: false; initial-value: a }
         @property --t { syntax: '<transform-list>'; inherits: false; initial-value: translateX(0px) }
         @property --ll { syntax: '<length>#'; inherits: false; initial-value: 0px }
         #h { transition: --l 1s linear, width 1s linear; --l: 0px; width: var(--l) }
         #h.on { --l: 100px }
         @keyframes k { from { --l: 10px } to { --l: 30px } }
         #j { animation: k 1s linear -0.5s paused; width: var(--l) }
         #j2 { animation: k 1s linear -0.5s paused; --l: 7px }",
    );
    t.js("for (const id of ['h', 'j', 'j2', 'e']) { const d = document.createElement('div'); d.id = id; document.body.append(d) }
         var cs = id => getComputedStyle(document.getElementById(id));
         function mid(p, a, b, ms) {
           const e = document.getElementById('e'), an = e.animate({[p]: [a, b]}, {duration: 1000, fill: 'both'});
           an.pause(); an.currentTime = ms;
           const v = getComputedStyle(e).getPropertyValue(p);
           an.cancel();
           return v;
         }");
    assert_eq!(t.js("[cs('j').getPropertyValue('--l'), cs('j').width, cs('j2').getPropertyValue('--l')].join()"), "20px,20px,20px");
    t.js("cs('h').width; document.getElementById('h').classList.add('on'); cs('h').width");
    t.tick(250);
    assert_eq!(t.js("[cs('h').getPropertyValue('--l'), cs('h').width].join()"), "25px,25px");
    let got = t.js("[['--l','1em','11px',500], ['--c','red','blue',500], ['--c','rgb(255 0 0 / 0%)','blue',500], ['--n','1','2',300],
          ['--i','0','3',500], ['--a-n','0deg','1turn',500], ['--lp','10px','50%',500], ['--k','a','b',400], ['--k','a','b',600],
          ['--t','translateX(0px)','translateX(10px) rotate(90deg)',500], ['--ll','1px, 2px','3px, 6px',500],
          ['--ll','1px','3px, 6px',500], ['--u','x','y',400], ['--u','x','y',600]].map(c => mid(...c)).join('|')");
    // Como Chrome, que conserva las funciones como se escribieron.
    assert_eq!(got, "13.5px|rgb(128, 0, 128)|rgba(0, 0, 255, 0.5)|1.3|2|180deg|calc(25% + 5px)|a|b|translateX(5px) rotate(45deg)|2px, 4px|3px, 6px|x|y");
}

#[test]
fn registered_urls_are_computed_against_their_sheet() {
    let mut t = Test::scripted();
    let sheet = "@property --i { syntax: '<image>'; inherits: true; initial-value: url(n.png) }
        @property --u { syntax: '<url>'; inherits: false; initial-value: url(i.png) }
        @property --any { syntax: '*'; inherits: false }
        #x { --u: url(u.png#f); --any: url(u.png) }";
    t.resource("https://example.test/dir/css/p.css", "text/css", sheet);
    t.load(
        "<!DOCTYPE html><style>@import url(css/p.css);</style><body><div id=x></div><div id=y style='--u: url(y.png)'></div>
         <script>function v(id, n) { return getComputedStyle(document.getElementById(id)).getPropertyValue(n) }</script>",
    );
    t.tick(20);
    assert_eq!(t.js("v('y', '--i')"), "url(\"https://example.test/dir/css/n.png\")");
    assert_eq!(t.js("v('x', '--u')"), "url(\"https://example.test/dir/css/u.png#f\")");
    assert_eq!(t.js("v('y', '--u')"), "url(\"https://example.test/dir/y.png\")");
    // Sin sintaxis, como se escribio.
    assert_eq!(t.js("v('x', '--any')"), "url(u.png)");
    // El inicial de `registerProperty` se resuelve contra el documento.
    assert_eq!(
        t.js("CSS.registerProperty({name: '--r', syntax: '<url>', inherits: false, initialValue: 'url(r.png)'}); v('y', '--r')"),
        "url(\"https://example.test/dir/r.png\")"
    );
}

#[test]
fn the_style_of_a_font_face_rule_forwards_its_text() {
    let mut t = page("@font-face { font-family: f; src: url(f.woff2) }");
    let script = "var r = $.cssRules[0]; var d = Object.getOwnPropertyDescriptor(CSSFontFaceRule.prototype, 'style'); \
        r.style.fontWeight = 'bold'; [typeof d.get, typeof d.set, r.style === r.style, r.style.fontWeight].join(' ')";
    assert_eq!(t.js(script), "function function true bold");
    // `PutForwards`: asignar `style` escribe su `cssText`.
    assert_eq!(t.js("r.style = 'font-weight: 100'; r.style.fontWeight + ' ' + r.style.length"), "100 1");
}

/// El valor calculado de una abreviatura se compone de los de sus partes (CSSOM 9).
#[test]
fn las_abreviaturas_calculadas_se_componen_de_sus_partes() {
    let mut t = page("body{margin:0} #a{color:blue} #b{width:100px;margin:auto} div{width:300px}");
    t.js("document.body.insertAdjacentHTML('beforeend', '<div id=c><div id=b></div></div>')");
    let mut read = |style: &str, prop: &str| t.js(&format!("a.style.cssText = `{style}`; getComputedStyle(a).getPropertyValue('{prop}')"));
    // Enteras las que las webs leen: bordes, `outline` y `background`.
    assert_eq!(read("", "border"), "0px none rgb(0, 0, 255)");
    assert_eq!(read("", "border-top"), "0px none rgb(0, 0, 255)");
    assert_eq!(read("", "outline"), "3px none rgb(0, 0, 255)");
    assert_eq!(read("", "background"), "rgba(0, 0, 0, 0) none repeat scroll 0% 0% / auto padding-box border-box");
    // Varias capas, tantas como imagenes, y el color en la ultima.
    assert_eq!(
        read("background: linear-gradient(red, red) no-repeat, linear-gradient(red, red) center / cover rgb(1, 2, 3)", "background"),
        "linear-gradient(rgb(255, 0, 0), rgb(255, 0, 0)) no-repeat scroll 0% 0% / auto padding-box border-box, rgb(1, 2, 3) linear-gradient(rgb(255, 0, 0), rgb(255, 0, 0)) repeat scroll 50% 50% / cover padding-box border-box"
    );
    assert_eq!(
        read("background-repeat: no-repeat, repeat-y; mask-position: 1px 2px, 3px 4px", "background"),
        "rgba(0, 0, 0, 0) none no-repeat scroll 0% 0% / auto padding-box border-box"
    );
    assert_eq!(read("mask-position: 1px 2px, 3px 4px", "mask"), "1px 2px");
    // Las demas, en su forma corta.
    assert_eq!(read("", "column-rule"), "3px rgb(0, 0, 255)");
    assert_eq!(read("column-rule-style: dotted", "column-rule"), "3px dotted rgb(0, 0, 255)");
    assert_eq!(read("", "text-decoration"), "none");
    assert_eq!(read("text-decoration: solid", "text-decoration"), "none");
    assert_eq!(read("text-decoration: underline red 3px", "text-decoration"), "underline 3px rgb(255, 0, 0)");
    assert_eq!(read("text-decoration: underline wavy 2px", "text-decoration"), "underline 2px wavy");
    assert_eq!(read("", "list-style"), "disc");
    // La anchura de la letra, por su nombre; sin el, no hay abreviatura.
    assert_eq!(read("font: condensed 20px serif", "font"), "condensed 20px serif");
    assert_eq!(read("font-stretch: 123%", "font"), "");
    // Los margenes, los usados.
    assert_eq!(t.js("getComputedStyle(b).margin"), "0px 100px");
    assert_eq!(t.js("getComputedStyle(b).marginBlock"), "0px");
}

/// El valor resuelto de `top` y compania en una caja posicionada es el usado (CSSOM 9).
#[test]
fn las_posiciones_de_una_caja_posicionada_se_leen_usadas() {
    let mut t = page(
        "#c{position:relative;overflow:hidden;width:200px;height:100px;padding:10px} #x{position:absolute;width:50px;height:20px}
         #r{position:relative;height:10px} #k{position:sticky} #f{margin-inline-start:auto;width:50px} #n{position:relative}",
    );
    t.js(
        "document.body.insertAdjacentHTML('beforeend', '<div id=c><div id=x></div><div id=r></div><div id=k></div><div id=f></div><span id=n>x</span></div>')",
    );
    let mut read = |id: &str, style: &str| {
        t.js(&format!("{id}.style.cssText = '{style}'; var cs = getComputedStyle({id}); [cs.top, cs.right, cs.bottom, cs.left].join(' ')"))
    };
    // Sin posicion dada, donde habria caido; con un lado dado, el contrario sale de la medida.
    assert_eq!(read("x", ""), "10px 160px 90px 10px");
    assert_eq!(read("x", "bottom:5px;right:10%"), "95px 22px 5px 148px");
    assert_eq!(read("x", "top:10%;left:25%;margin:2px"), "12px 111px 84px 55px");
    assert_eq!(read("r", ""), "0px 0px 0px 0px");
    assert_eq!(read("r", "top:10%;right:3px"), "10px 3px -10px -3px");
    assert_eq!(read("k", "top:50%"), "50px auto auto auto");
    // Una relativa en linea no tiene fragmento: cuenta el bloque que la lleva.
    assert_eq!(read("n", "top:10%;left:10%"), "10px -20px -10px 20px");
    assert_eq!(
        t.js("var cs = getComputedStyle(x); x.style.cssText = 'top:1px;left:2px'; [cs.inset, cs.insetBlock, cs.insetInline].join('|')"),
        "1px 168px 99px 2px|1px 99px|2px 168px"
    );
    assert_eq!(t.js("[getComputedStyle(f).marginInlineStart, getComputedStyle(f).marginLeft].join(' ')"), "150px 150px");
}

/// Como Chrome: un `line-height` en numero se lee ya multiplicado por el cuerpo de la letra.
#[test]
fn computed_line_height_is_in_pixels() {
    let mut t = page("body{font:16px Arial}#a{line-height:1.5;font-size:20px}");
    let read = |t: &mut Test, prop: &str| t.js(&format!("getComputedStyle(a).{prop}"));
    assert_eq!(read(&mut t, "lineHeight"), "30px");
    assert!(read(&mut t, "font").starts_with("20px / 30px "), "{}", read(&mut t, "font"));
    for (value, computed) in [("150%", "30px"), ("2em", "40px"), ("normal", "normal")] {
        t.js(&format!("a.style.lineHeight = '{value}'"));
        assert_eq!(read(&mut t, "lineHeight"), computed, "{value}");
    }
    // El numero se hereda como numero.
    t.js("a.style.lineHeight = ''; a.innerHTML = '<span style=font-size:10px>x</span>'");
    assert_eq!(t.js("getComputedStyle(a.firstChild).lineHeight"), "15px");
}

/// Como Chrome: un nombre de fuente se lee sin comillas si es un identificador que no se confunde
/// con una familia generica.
#[test]
fn font_family_names_are_quoted_only_when_needed() {
    let mut t = page("");
    let read = |t: &mut Test, v: &str| t.js(&format!("a.style.fontFamily = `{v}`; a.style.fontFamily + ' ' + getComputedStyle(a).fontFamily"));
    for (value, shown) in [
        ("\"Arial\", sans-serif", "Arial, sans-serif"),
        ("Times New Roman", "\"Times New Roman\""),
        ("\"serif\"", "\"serif\""),
        ("\"a.b\", -apple-system", "\"a.b\", -apple-system"),
        ("\"emoji\", \"MATH\"", "emoji, \"MATH\""),
    ] {
        assert_eq!(read(&mut t, value), format!("{shown} {shown}"), "{value}");
    }
}

#[test]
fn an_inline_style_object_is_small_and_keeps_its_element() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body></body>");
    t.js("var cells = Array.from({ length: 2000 }, () => document.createElement('div')); 0");
    t.page.collect_garbage();
    let before = t.page.script_heap_bytes();
    t.js("for (const d of cells) d.style; 0");
    t.page.collect_garbage();
    // El objeto de estilo y, en el elemento, el almacen que lo guarda: ni uno mas para que el
    // estilo sujete a su elemento. Las cuentas del recolector son exactas.
    let each = (t.page.script_heap_bytes() - before) / 2000;
    assert!(each <= 240, "{each} bytes de heap por elemento");
    // Con solo el estilo a mano, el elemento suelto sigue vivo.
    t.js("var s = (() => document.createElement('p').style)(); 0");
    t.page.collect_garbage();
    t.js("for (let i = 0; i < 100; i++) document.createElement('p').style.color = 'blue'; s.color = 'red'; 0");
    assert_eq!(t.js("[s.color, s.cssText, s.parentRule].map(String).join()"), "red,color: red;,null");
}

#[test]
fn page_rule_y_las_condiciones_de_container() {
    let mut t = page("@page Foo:LEFT { margin: 1cm; size: a4 landscape } @container c (min-width: 1px) { p {} }");
    assert_eq!(
        t.js("var p = $.cssRules[0]; [names(p), p.type, p.selectorText, p.style.marginTop, p.cssRules.length, p.style.parentRule === p].join('|')"),
        "CSSPageRule CSSGroupingRule CSSRule|6|Foo:left|1cm|0|true"
    );
    assert_eq!(
        t.js("p.selectorText = ':right'; p.style.marginLeft = '3px'; var a = [p.selectorText]; p.selectorText = '1x'; a.push(p.selectorText); p.selectorText = ''; a.push(p.selectorText, p.cssText.startsWith('@page {'), p.cssText.includes('3px')); a.join('|')"),
        ":right|:right||true|true"
    );
    assert_eq!(
        t.js("var c = $.cssRules[1]; [JSON.stringify(c.conditions), Object.isFrozen(c.conditions), c.conditions === c.conditions].join('|')"),
        r#"[{"name":"c","query":"(min-width: 1px)"}]|true|true"#
    );
}

/// Lo declarado se lee como se escribio; lo computado, los que consultan el soporte y las
/// transiciones no notan como se escribio.
#[test]
fn how_a_value_was_written_is_only_seen_through_the_cssom() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>#t { transition: width 10s; width: 96px }</style><div id=t></div><div id=d></div>");
    let got = t.js("d.style.width = '96px'; var before = getComputedStyle(d).width;
         d.style.width = '1in';
         [before, getComputedStyle(d).width, d.offsetWidth, d.style.width, d.getAttribute('style'),
          CSS.supports('width', '1in'), CSS.supports('font-weight', 'bold')].join(' ')");
    assert_eq!(got, "96px 96px 96 1in width: 1in; true true");
    // El mismo ancho escrito de otra forma no arranca una transicion.
    let got = t.js("var x = document.getElementById('t'); getComputedStyle(x).width; x.style.width = '1in';
         [getComputedStyle(x).width, x.getAnimations().length, document.styleSheets[0].cssRules[0].style.width].join(' ')");
    assert_eq!(got, "96px 0 96px");
    // La regla, el estilo en linea y uno con mas declaraciones de las que se guardan analizadas.
    let got = t.js("var s = new CSSStyleSheet(); s.replaceSync('a { margin: 1in 2pt; font-weight: bold } @supports (width: 1in) { b { width: 1IN } }');
         var long = 'width: 1in; ' + Array.from({ length: 70 }, (_, i) => '--v' + i + ': 1').join('; ');
         d.setAttribute('style', long); var first = d.style.width; d.style.color = 'red';
         [s.cssRules[0].cssText, s.cssRules[1].cssRules[0].style.width, first, d.style.width, d.getAttribute('style').startsWith('width: 1in;')].join(' / ')");
    assert_eq!(got, "a { margin: 1in 2pt; font-weight: bold; } / 1in / 1in / 1in / true");
}

/// Escribir el mismo valor de otra forma solo recalcula ese elemento: el valor computado no cambia
/// y no baja a sus descendientes.
#[test]
fn another_spelling_of_the_same_value_restyles_only_that_element() {
    let mut t = Test::scripted();
    let mut html = String::from("<!DOCTYPE html><div id=box style='width: 96px'>");
    for _ in 0..50 {
        html.push_str("<p><b>x</b></p>");
    }
    t.load(&html);
    t.paint();
    let before = t.page.restyled_elements();
    assert_eq!(t.js("box.style.width = '1in'; [box.offsetWidth, box.style.width].join(' ')"), "96 1in");
    let n = t.page.restyled_elements() - before;
    assert!(n <= 1, "{n} elementos recalculados");
}
