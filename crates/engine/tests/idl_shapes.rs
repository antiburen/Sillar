//! Lo que hacen los miembros cuya forma marca WebIDL y que no mira `webidl.rs`: los atributos de
//! `FontFace` que se asignan, las reglas de estilo como reglas de grupo, `NodeRange`,
//! `NodeFilter`, `Worklet`, la orientacion de un marcador y los rectangulos de un observador.
#![forbid(unsafe_code)]

mod common;
use common::*;

fn scripted(html: &str) -> Test {
    let mut t = Test::scripted();
    t.page.set_manual_clock(t.now);
    t.load(html);
    t
}

fn frames(t: &mut Test) {
    for _ in 0..5 {
        t.tick(50);
    }
}

/// Los descriptores se cambian, se normaliza el rango y lo que no cumple la gramatica lanza.
#[test]
fn font_face_attributes_can_be_set() {
    let mut t = scripted("<!DOCTYPE html><p>x</p>");
    t.js("var f = new FontFace('a', 'local(Arial)'); var caught = g => { try { g(); return 'nada'; } catch (e) { return e.name; } }; 0");
    assert_eq!(
        t.js("f.weight = ' 700 900 '; f.style = 'italic'; f.stretch = 'condensed'; f.unicodeRange = 'u+41-5a'; f.display = 'swap';\
              f.family = 'b'; [f.family, f.weight, f.style, f.width, f.unicodeRange, f.display].join('|')"),
        "b|700 900|italic|condensed|U+41-5A|swap"
    );
    assert_eq!(
        t.js("f.featureSettings = '\"liga\" 0'; f.variationSettings = '\"wght\" 600, \"wdth\" 80'; f.variant = 'small-caps';\
              f.ascentOverride = '90%'; f.descentOverride = 'normal'; f.lineGapOverride = '0%'; f.sizeAdjust = '110%';\
              [f.featureSettings, f.variationSettings, f.variant, f.ascentOverride, f.descentOverride, f.lineGapOverride, f.sizeAdjust].join('|')"),
        "\"liga\" 0|\"wght\" 600, \"wdth\" 80|small-caps|90%|normal|0%|110%"
    );
    for set in [
        "f.weight = 'zzz'",
        "f.style = 'inherit'",
        "f.display = 'swap; font-weight: 100'",
        "f.unicodeRange = 'x'",
        "f.ascentOverride = '-1%'",
        "f.sizeAdjust = 'normal'",
        "f.variationSettings = 'wght 1'",
        "f.variant = 'nada'",
        "f.featureSettings = 'initial'",
    ] {
        assert_eq!(t.js(&format!("caught(() => {{ {set}; }})")), "SyntaxError", "{set}");
    }
    assert_eq!(t.js("[f.weight, f.display].join('|')"), "700 900|swap");
    assert_eq!(t.js("caught(() => Object.getOwnPropertyDescriptor(FontFace.prototype, 'weight').set.call({}, '1'))"), "TypeError");
}

/// En un worker las caras son suyas: se cambian igual, tambien una ya puesta en `self.fonts`.
#[test]
fn font_face_attributes_can_be_set_in_a_worker() {
    let mut t = scripted(
        "<!DOCTYPE html><script>const code = `const f = new FontFace('w', 'local(Arial)'); self.fonts.add(f);\
         f.weight = '700'; f.family = 'other'; let bad; try { f.weight = 'zzz'; } catch (e) { bad = e.name; }\
         postMessage([[...self.fonts][0] === f, f.family, f.weight, bad, self.fonts.check('bold 12px other')].join());`;\
         var got = ''; new Worker(URL.createObjectURL(new Blob([code]))).onmessage = e => { got = e.data; };</script>",
    );
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while t.js("got").is_empty() {
        assert!(std::time::Instant::now() < end, "sin respuesta: {:?}", t.host.console);
        t.serve();
        t.tick(2);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(t.js("got"), "true,other,700,SyntaxError,false");
}

/// Cambiar una cara de una hoja cambia su regla y lo que se pinta, y sigue siendo el mismo objeto.
#[test]
fn setting_a_sheet_face_changes_its_rule_and_the_layout() {
    // `local()` busca el nombre de la cara y no sigue sustitutas: fuera de Windows se pide la que hay.
    let local = if cfg!(windows) { "Arial" } else { "\"Liberation Sans\"" };
    let mut t = scripted(&format!(
        "<!DOCTYPE html><style>@media all{{@font-face{{font-family:A;src:local({local})}}}}</style>\
         <span id=s style='font-family:B,Verdana;font-size:100px'>mmmiiiWQ@</span>",
    ));
    t.js("var verdana = s.offsetWidth, [f] = document.fonts; f.family = 'B'; f.weight = '400'; 0");
    frames(&mut t);
    assert_eq!(
        t.js("[[...document.fonts][0] === f, f.family, s.offsetWidth !== verdana, document.styleSheets[0].cssRules[0].cssRules[0].cssText].join('|')"),
        format!("true|B|true|@font-face {{ font-family: \"B\"; src: local({local}); font-weight: 400; }}")
    );
}

/// `CSSStyleRule` es una regla de grupo (CSSOM) y asignar `style` de un `@font-face` escribe su
/// texto (`PutForwards`).
#[test]
fn style_rules_group_and_font_face_style_forwards() {
    let mut t = scripted("<!DOCTYPE html><style>p{color:red}@font-face{font-family:A;src:local(Arial)}</style><p>x</p>");
    assert_eq!(
        t.js("var [r, face] = document.styleSheets[0].cssRules; r.insertRule('& b { color: blue }');\
              [r instanceof CSSGroupingRule, r.cssRules.length, Object.getOwnPropertyNames(CSSStyleRule.prototype).join()].join('|')"),
        "true|1|selectorText,style,styleMap,constructor"
    );
    assert_eq!(t.js("face.style = 'font-weight: 900'; face.cssText"), "@font-face { font-weight: 900; }");
}

#[test]
fn ranges_have_containers_from_node_range() {
    let mut t = scripted("<!DOCTYPE html><p id=p>hola</p>");
    assert_eq!(
        t.js("const P = Object.getPrototypeOf; const s = new StaticRange({ startContainer: p, startOffset: 0, endContainer: p, endOffset: 1 });\
              [P(Range.prototype) === NodeRange.prototype, P(StaticRange.prototype) === NodeRange.prototype,\
               P(NodeRange.prototype) === AbstractRange.prototype, s.startContainer.id, s.endOffset, document.createRange().endContainer.nodeName].join()"),
        "true,true,true,p,1,#document"
    );
}

#[test]
fn node_filter_is_a_callback_interface() {
    let mut t = scripted("<!DOCTYPE html><div id=d><b>x</b>y</div>");
    assert_eq!(
        t.js("var caught = g => { try { g(); return 'nada'; } catch (e) { return e.name; } };\
              [typeof NodeFilter, 'prototype' in NodeFilter, caught(() => NodeFilter()), caught(() => new NodeFilter()),\
               NodeFilter.SHOW_ALL, document.createTreeWalker(d, NodeFilter.SHOW_TEXT).nextNode().data].join()"),
        "function,false,TypeError,TypeError,4294967295,x"
    );
}

#[test]
fn an_audio_worklet_is_a_worklet() {
    let mut t = scripted("<!DOCTYPE html><p>x</p>");
    assert_eq!(
        t.js("const w = new OfflineAudioContext(1, 128, 44100).audioWorklet; var caught = g => { try { g(); return 'nada'; } catch (e) { return e.name; } };\
              [w instanceof Worklet, Object.getPrototypeOf(AudioWorklet) === Worklet, typeof Worklet.prototype.addModule, caught(() => new Worklet())].join()"),
        "true,true,function,TypeError"
    );
}

#[test]
fn a_marker_can_orient_auto_start_reverse() {
    let mut t = scripted("<!DOCTYPE html><svg><marker id=m orient='auto-start-reverse'/></svg>");
    assert_eq!(
        t.js("var o = m.orientType, seen = [o.baseVal, o.animVal]; o.baseVal = 1; seen.push(m.getAttribute('orient'));\
              o.baseVal = SVGMarkerElement.SVG_MARKER_ORIENT_AUTO_START_REVERSE; seen.push(o.baseVal, m.getAttribute('orient'), m.orientAngle.baseVal.value); seen.join()"),
        "3,3,auto,3,auto-start-reverse,0"
    );
}

#[test]
fn intersection_entries_have_read_only_rects() {
    let mut t = scripted("<!DOCTYPE html><div id=a style='width:10px;height:10px'></div>");
    t.js("var seen; new IntersectionObserver(l => { const e = l[0]; seen = [e.rootBounds, e.boundingClientRect, e.intersectionRect].map(r => r.constructor.name).join(); }).observe(a); 0");
    frames(&mut t);
    assert_eq!(t.js("seen"), "DOMRectReadOnly,DOMRectReadOnly,DOMRectReadOnly");
}
