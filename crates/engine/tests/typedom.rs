//! CSS Typed OM: valores, fabricas `CSS.px()`, `attributeStyleMap`, `styleMap` y
//! `computedStyleMap()`. Los textos y los errores son los de Chrome 159.
#![forbid(unsafe_code)]

mod common;
use common::*;

fn page(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style id=s>#x {{ width: 1px }}</style><body style='margin:0'><div id=a></div>{body}
         <script>var a = document.getElementById('a'), m = a.attributeStyleMap;
         function err(f) {{ try {{ f(); return 'no' }} catch (e) {{ return e.name + ': ' + e.message }} }}
         function all(l) {{ return [...l].map(v => v.constructor.name + ':' + v).join(' | ') }}</script>"
    ));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

#[test]
fn los_numeros_tienen_unidad_tipo_y_cuentas() {
    let mut t = page("");
    assert_eq!(t.js("[CSS.px(1), CSS.percent(50), CSS.number(2), CSS.Q(1), CSS.kHz(2), new CSSUnitValue(3, 'EM')].join()"), "1px,50%,2,1q,2khz,3em");
    assert_eq!(
        t.js("[CSS.px(1).add(CSS.px(2)), CSS.px(1).add(CSS.em(2)), CSS.px(1).sub(CSS.em(2)), CSS.px(3).div(CSS.px(2)), CSS.px(3).mul(2),
               CSS.px(1).min(CSS.em(2)), new CSSMathClamp(CSS.px(1), CSS.em(2), CSS.px(3)), new CSSMathNegate(CSS.px(1)), new CSSMathInvert(CSS.px(2)),
               new CSSMathProduct(new CSSMathSum(1, 2), new CSSMathMin(3, 4))].join(' ; ')"),
        "3px ; calc(1px + 2em) ; calc(1px + -2em) ; calc(3px / 2px) ; 6px ; min(1px, 2em) ; clamp(1px, 2em, 3px) ; calc(-1px) ; calc(1 / 2px) ; calc((1 + 2) * min(3, 4))"
    );
    assert_eq!(
        t.js("[CSS.px(1).to('cm'), CSS.rad(1).to('grad'), CSS.cm(1).add(CSS['in'](1)).toSum('mm'), CSS.px(1).add(CSS.em(2), CSS.cm(1)).toSum('px', 'em'),
               CSSNumericValue.parse('calc(1px + 2px)'), CSSNumericValue.parse('calc(2*3px - 1em/2)'), CSSNumericValue.parse('calc(1px - (2px + 3em))'),
               CSSNumericValue.parse('10%')].join(' ; ')"),
        "0.0264583cm ; 63.662grad ; calc(35.4mm) ; calc(38.7953px + 2em) ; calc(3px) ; calc(6px + -0.5em) ; calc(-1px + -3em) ; 10%"
    );
    assert_eq!(
        t.js("JSON.stringify([CSS.px(1).add(CSS.percent(1)).type(), CSS.percent(1).type(), CSS.px(1).mul(CSS.px(1)).type()])"),
        r#"[{"length":1,"percentHint":"length"},{"percent":1},{"length":2}]"#
    );
    assert_eq!(
        t.js("var s = CSS.px(1).add(CSS.em(2)); [s.operator, s.values.length, s.values[1].unit, s.values[0].value, s.equals(CSS.px(1).add(CSS.em(2))), s.equals(CSS.px(1))].join()"),
        "sum,2,em,1,true,false"
    );
    assert_eq!(t.js("err(() => new CSSUnitValue(1, 'foo'))"), "TypeError: Failed to construct 'CSSUnitValue': Invalid unit: foo");
    assert_eq!(t.js("err(() => CSS.px(1).add(CSS.s(1)))"), "TypeError: Failed to execute 'add' on 'CSSNumericValue': Incompatible types");
    assert_eq!(t.js("err(() => CSS.px(1).div(0))"), "RangeError: Failed to execute 'div' on 'CSSNumericValue': Can't divide-by-zero");
    assert_eq!(t.js("err(() => CSS.px(1).to('em'))"), "TypeError: Failed to execute 'to' on 'CSSNumericValue': Cannot convert to em");
    assert_eq!(t.js("err(() => new CSSMathSum())"), "SyntaxError: Failed to construct 'CSSMathSum': Arguments can't be empty");
    assert_eq!(t.js("err(() => CSSNumericValue.parse('abs(1px)'))"), "SyntaxError: Failed to execute 'parse' on 'CSSNumericValue': Invalid math expression");
    assert_eq!(t.js("err(() => CSSUnitValue(1, 'px'))").split(':').next(), Some("TypeError"));
}

#[test]
fn palabras_sin_interpretar_y_transformaciones() {
    let mut t = page("");
    assert_eq!(
        t.js("var u = new CSSUnparsedValue(['a', new CSSVariableReferenceValue('--x'), 'b']); [u, u.length, u[1].variable, new CSSKeywordValue('a b'), new CSSVariableReferenceValue('--x', new CSSUnparsedValue([' 1px'])).fallback].join(';')"),
        "a/**/var(--x)b;3;--x;a\\ b; 1px"
    );
    assert_eq!(
        t.js("u[3] = 'c'; [u.length, err(() => u[9] = 'x')].join()"),
        "4,RangeError: Failed to set an indexed property [9] on 'CSSUnparsedValue': The index provided (9) is outside the range [0, 4]."
    );
    assert_eq!(
        t.js("var tv = new CSSTransformValue([new CSSTranslate(CSS.px(1), CSS.percent(2)), new CSSRotate(CSS.deg(1)), new CSSScale(2, 3, 4), new CSSSkew(CSS.deg(1), CSS.deg(0)), new CSSPerspective('none')]); [tv, tv.is2D, tv.length].join(';')"),
        "translate(1px, 2%) rotate(1deg) scale3d(2, 3, 4) skew(1deg) perspective(none);false;5"
    );
    assert_eq!(
        t.js("var m = new CSSTransformValue([new CSSTranslate(CSS.px(5), CSS.px(6)), new CSSScale(2, 3)]).toMatrix(); [m instanceof DOMMatrix, m.is2D, m.a, m.d, m.e, m.f].join()"),
        "true,true,2,3,5,6"
    );
    assert_eq!(
        t.js("err(() => new CSSTranslate(CSS.percent(1), CSS.px(1)).toMatrix())"),
        "TypeError: Failed to execute 'toMatrix' on 'CSSTransformComponent': Cannot create matrix if units are not compatible with px"
    );
    assert_eq!(t.js("err(() => new CSSRotate(CSS.px(1)))"), "TypeError: Failed to construct 'CSSRotate': Must pass an angle to CSSRotate");
}

#[test]
fn attribute_style_map_lee_y_escribe_el_atributo() {
    let mut t = page("");
    assert_eq!(
        t.js("m.set('width', CSS.px(10)); m.set('color', 'red'); m.set('--c', ' 1px  solid '); [a.getAttribute('style'), m.size, m.get('width'), m.get('color').constructor.name, m.get('--c'), a.offsetWidth, m === a.attributeStyleMap, String(m)].join(' / ')"),
        "width: 10px; color: red; --c: 1px  solid; / 3 / 10px / CSSStyleValue / 1px solid / 10 / true / [object StylePropertyMap]"
    );
    assert_eq!(
        t.js("m.set('z-index', CSS.number(3)); m.set('width', '30px'); [m.get('z-index'), m.get('width'), m.get('height'), m.getAll('height').length, m.has('WIDTH'), m.has('height')].join()"),
        "3,30px,,0,true,false"
    );
    assert_eq!(
        t.js("m.set('transition-duration', CSS.s(1)); m.append('transition-duration', CSS.s(3)); [a.style.transitionDuration, all(m.getAll('transition-duration'))].join(' / ')"),
        "1s, 3s / CSSUnitValue:1s | CSSUnitValue:3s"
    );
    assert_eq!(
        t.js("a.style.cssText = 'margin: 1px 2px; top: var(--y)'; [m.size, [...m.keys()].join(), m.get('margin-left'), m.get('top').constructor.name, m.get('margin').constructor.name].join(' / ')"),
        "5 / margin-top,margin-right,margin-bottom,margin-left,top / 2px / CSSUnparsedValue / CSSStyleValue"
    );
    assert_eq!(
        t.js("var seen = []; m.forEach((v, k, o) => seen.push(k + '=' + v + (o === m))); seen[0] + ';' + [...m][4][1][0]"),
        "margin-top=1pxtrue;var(--y)"
    );
    assert_eq!(t.js("m.delete('top'); [m.has('top'), m.size].join()"), "false,4");
    assert_eq!(t.js("m.clear(); [a.getAttribute('style'), m.size].join()"), ",0");
}

#[test]
fn attribute_style_map_rechaza_como_chrome() {
    let mut t = page("");
    for code in [
        "m.set('width', CSS.deg(1))",
        "m.set('width', 'red')",
        "m.set('width')",
        "m.set('width', CSS.px(1), CSS.px(2))",
        "m.set('color', CSS.px(1))",
        "m.set('--c', CSS.px(1))",
        "m.set('width', CSS.number(1))",
    ] {
        assert_eq!(t.js(&format!("err(() => {code})")), "TypeError: Failed to execute 'set' on 'StylePropertyMap': Invalid type for property", "{code}");
    }
    assert_eq!(t.js("err(() => m.set('nope', 'red'))"), "TypeError: Failed to execute 'set' on 'StylePropertyMap': Invalid propertyName: nope");
    assert_eq!(t.js("err(() => m.get('nope'))"), "TypeError: Failed to execute 'get' on 'StylePropertyMapReadOnly': Invalid propertyName: nope");
    assert_eq!(
        t.js("err(() => m.append('width', CSS.px(1)))"),
        "TypeError: Failed to execute 'append' on 'StylePropertyMap': Property does not support multiple values"
    );
    assert_eq!(t.js("err(() => m.delete('nope'))"), "TypeError: Failed to execute 'delete' on 'StylePropertyMap': Invalid property name: nope");
    assert_eq!(t.js("err(() => StylePropertyMap.prototype.get.call({}, 'width'))"), "TypeError: Illegal invocation");
    assert_eq!(t.js("a.getAttribute('style')"), "null");
}

#[test]
fn computed_style_map_da_el_valor_computado() {
    let mut t = page("");
    assert_eq!(
        t.js("a.style.cssText = 'font-size: 10px; width: calc(50% + 1em); height: 2em; margin-left: auto; color: red; --v: 3px; line-height: 2; opacity: 50%'; var c = a.computedStyleMap(); [c === a.computedStyleMap(), String(c), typeof c.set, c.size > 100].join()"),
        "true,[object StylePropertyMapReadOnly],undefined,true"
    );
    assert_eq!(
        t.js("['width', 'height', 'margin-left', 'color', '--v', 'line-height', 'opacity', 'font-weight', 'z-index'].map(p => c.get(p).constructor.name + ':' + c.get(p)).join(' | ')"),
        "CSSMathSum:calc(50% + 10px) | CSSUnitValue:20px | CSSKeywordValue:auto | CSSStyleValue:rgb(255, 0, 0) | CSSUnparsedValue:3px | CSSUnitValue:2 | CSSUnitValue:0.5 | CSSUnitValue:400 | CSSKeywordValue:auto"
    );
    assert_eq!(t.js("a.style.height = '7px'; String(c.get('height'))"), "7px");
    assert_eq!(t.js("var k = [...c.keys()]; [k.indexOf('accent-color'), k[k.length - 1]].join()"), "0,--v");
}

#[test]
fn computed_style_map_tambien_de_lo_que_no_se_pinta() {
    let mut t = page("<div style='display: none'><p id=hidden style='width: 3px'></p></div>");
    assert_eq!(
        t.js("var h = document.getElementById('hidden').computedStyleMap(), st = document.getElementById('s').computedStyleMap(); [h.get('width'), h.get('display'), st.get('display')].join()"),
        "3px,block,none"
    );
}

#[test]
fn style_map_de_una_regla() {
    let mut t = page("");
    assert_eq!(
        t.js("var r = document.getElementById('s').sheet.cssRules[0], sm = r.styleMap; sm.set('height', CSS.em(2)); [sm === r.styleMap, sm.get('width'), r.cssText, String(sm)].join(' / ')"),
        "true / 1px / #x { width: 1px; height: 2em; } / [object StylePropertyMap]"
    );
}

#[test]
fn parse_y_reificacion_de_valores() {
    let mut t = page("");
    assert_eq!(
        t.js("[['width', 'AUTO'], ['width', '10px'], ['color', 'RGB(1,2,3)'], ['color', 'currentcolor'], ['z-index', 'inherit'], ['background-image', 'url(x)'], ['object-position', 'left top'], ['transform', 'scaleX(2) translate(1px)'], ['--a', ' b '], ['width', 'var(--x)']].map(([p, v]) => { const r = CSSStyleValue.parse(p, v); return r.constructor.name + ':' + r }).join(' | ')"),
        "CSSKeywordValue:auto | CSSUnitValue:10px | CSSStyleValue:RGB(1,2,3) | CSSKeywordValue:currentcolor | CSSKeywordValue:inherit | CSSImageValue:url(\"x\") | CSSPositionValue:0% 0% | CSSTransformValue:scale(2, 1) translate(1px, 0px) | CSSUnparsedValue:b | CSSUnparsedValue:var(--x)"
    );
    assert_eq!(
        t.js("all(CSSStyleValue.parseAll('transition-duration', '1s, 2s')) + ' ; ' + CSSStyleValue.parse('transition-duration', '1s, 2s')"),
        "CSSUnitValue:1s | CSSUnitValue:2s ; 1s"
    );
    assert_eq!(
        t.js("err(() => CSSStyleValue.parse('width', '1px 2px'))"),
        "TypeError: Failed to execute 'parse' on 'CSSStyleValue': The value provided ('1px 2px') could not be parsed as a 'width'."
    );
}

#[test]
fn las_interfaces_tienen_la_forma_de_chrome() {
    let mut t = page("");
    assert_eq!(
        t.js("['CSSStyleValue', 'CSSNumericValue', 'CSSTransformValue', 'StylePropertyMapReadOnly', 'StylePropertyMap'].map(n => Object.getOwnPropertyNames(window[n].prototype).join()).join(' ; ')"),
        "toString,constructor ; add,sub,mul,div,min,max,equals,to,toSum,type,constructor ; length,is2D,toMatrix,entries,keys,values,forEach,constructor ; size,get,getAll,has,entries,keys,values,forEach,constructor ; set,append,delete,clear,constructor"
    );
    assert_eq!(t.js("[CSSUnitValue.length, CSSTransformValue.length, CSSTranslate.length, CSSStyleValue.length, String(CSSUnitValue), String(CSS.px), CSS.px.name, String(a.computedStyleMap)].join()"),
        "2,1,2,0,function CSSUnitValue() { [native code] },function px() { [native code] },px,function computedStyleMap() { [native code] }");
}

#[test]
fn attribute_style_map_de_svg_y_mathml() {
    let mut t = page("<svg id=sv><rect id=r /></svg><math id=m2><mi id=mi>x</mi></math>");
    assert_eq!(
        t.js("['sv', 'r', 'm2', 'mi'].map(id => { var e = document.getElementById(id), map = e.attributeStyleMap; map.set('width', CSS.px(7)); map.set('color', 'red');
               return [e.getAttribute('style'), map.get('width'), map === e.attributeStyleMap, e.computedStyleMap().get('width')].join(' / ') }).join(' | ')"),
        "width: 7px; color: red; / 7px / true / 7px | width: 7px; color: red; / 7px / true / 7px | width: 7px; color: red; / 7px / true / 7px | width: 7px; color: red; / 7px / true / 7px"
    );
    // Un elemento de otro espacio de nombres no tiene `style`; si tiene estilo computado.
    assert_eq!(
        t.js("var x = document.createElementNS('urn:x', 'a'); document.body.append(x); var g = Object.getOwnPropertyDescriptor(HTMLElement.prototype, 'attributeStyleMap').get;
              [x.attributeStyleMap, err(() => g.call(x)), err(() => g.call({})), err(() => g.call(document)), String(x.computedStyleMap().get('display'))].join(' / ')"),
        " / TypeError: Illegal invocation / TypeError: Illegal invocation / TypeError: Illegal invocation / inline"
    );
}

#[test]
fn los_valores_muy_anidados_o_compartidos_acaban_en_range_error() {
    let mut t = page("");
    // Cien mil operaciones una dentro de otra: el texto y las cuentas no pasan de un error normal.
    t.js("var deep = CSS.px(1); for (var i = 0; i < 100000; i++) deep = new CSSMathNegate(deep); ''");
    for code in ["String(deep)", "deep.equals(deep)", "deep.toSum('px')", "deep.to('px')", "a.attributeStyleMap.set('width', deep)"] {
        assert_eq!(t.js(&format!("err(() => {code}).split(':')[0]")), "RangeError", "{code}");
    }
    // Operandos compartidos con unidades mezcladas: cada paso dobla lo que hay que recorrer.
    t.js("var s = CSS.px(1).add(CSS.em(1)), w = CSS.px(1).add(CSS.em(1)); for (var i = 0; i < 40; i++) { s = s.add(s); w = w.add(w) } ''");
    for code in ["String(s)", "s.equals(w)", "s.toSum('px', 'em')", "new CSSTranslate(s, s).toString()"] {
        assert_eq!(t.js(&format!("err(() => {code})")), "RangeError: Value is too large", "{code}");
    }
    t.js("var u = new CSSUnparsedValue(['x']); for (var i = 0; i < 40; i++) u = new CSSUnparsedValue([new CSSVariableReferenceValue('--a', u), new CSSVariableReferenceValue('--a', u)]); ''");
    assert_eq!(t.js("err(() => String(u))"), "RangeError: Value is too large");
    // Lo que cabe sigue saliendo.
    assert_eq!(
        t.js("var n = CSS.px(1); for (var i = 0; i < 50; i++) n = n.add(CSS.em(1)); [n.equals(n), n.toSum('px', 'em')].join()"),
        "true,calc(1px + 50em)"
    );
}

#[test]
fn las_matrices_se_leen_sin_sus_lectores() {
    let mut t = page("");
    assert_eq!(
        t.js("var c = new CSSMatrixComponent(new DOMMatrix([1, 2, 3, 4, 5, 6])), d = new CSSMatrixComponent(new DOMMatrixReadOnly([1,0,0,0, 0,1,0,0, 0,0,1,0, 7,8,9,1]));
              var f = Object.create(DOMMatrix.prototype);
              [c, c.is2D, d, d.is2D, err(() => new CSSMatrixComponent(f)), err(() => new CSSMatrixComponent(new DOMPoint()))].join(' / ')"),
        "matrix(1, 2, 3, 4, 5, 6) / true / matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 7, 8, 9, 1) / false / TypeError: Failed to construct 'CSSMatrixComponent': parameter 1 is not of type 'DOMMatrixReadOnly'. / TypeError: Failed to construct 'CSSMatrixComponent': parameter 1 is not of type 'DOMMatrixReadOnly'."
    );
}
