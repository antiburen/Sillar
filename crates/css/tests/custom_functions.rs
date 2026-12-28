//! `@function` (css-mixins-1): como se lee, como se escribe en el CSSOM y como se evalua.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_css::*;

const PAGE: &str = "<html><body><div id=p><div id=t></div></div></body></html>";

/// El valor de `property` en `#t` con esa hoja.
fn on_target(css: &str, property: &str) -> String {
    let (doc, e) = styled(PAGE, css);
    value(&doc, &e, "t", property)
}

#[test]
fn a_rule_is_read_and_written_back() {
    let text = "@function --f(--a <length>: 10px, --b, --c type(<length> | auto): auto) returns <length> { \
                --l: 1px; result: var(--l); @media (min-width: 1px) { result: 2px; } }";
    // Los grupos de dentro se escriben como los de fuera, en varias lineas.
    assert_eq!(sheet(text).rules[0].css_text().replace("\n  ", " ").replace('\n', " "), text);
    assert_eq!(sheet("@function --f(--x type(<length>)) returns type(*) {}").rules[0].css_text(), "@function --f(--x <length>) { }");
    for bad in [
        "@function --f (--x) {}",
        "@function f() {}",
        "@function --f(--x, --x) {}",
        "@function --f(--x <length>: 10deg) {}",
        "@function --f(--x: 1px !important) {}",
        "@function --f() returns {}",
        "@function --f(,) {}",
        "div { @function --f() {} }",
    ] {
        let rules = &sheet(bad).rules;
        assert!(!rules.iter().any(|r| matches!(r, CssRule::Function(_))), "{bad}");
    }
    // Lo que no es una local ni `result` no se guarda, ni nada `!important`.
    let body = sheet("@function --f() { color: red; result: 1px !important; --x: 2px; a { } result: 3px }");
    assert_eq!(body.rules[0].css_text(), "@function --f() { --x: 2px; result: 3px; }");
}

#[test]
fn arguments_defaults_locals_and_results() {
    let f = "@function --add(--a <length>, --b <length>: 2px) returns <length> {
        --sum: calc(var(--a) + var(--b)); result: var(--sum) }";
    let call = |value: &str| on_target(&format!("{f} #t {{ width: {value} }}"), "width");
    assert_eq!(call("--add(1px)"), "3px");
    assert_eq!(call("--add(1px, 10px)"), "11px");
    assert_eq!(call("--add(1px,)"), "auto", "un argumento vacio no vale");
    assert_eq!(call("--add({1px}x)"), "auto", "las llaves envuelven el argumento entero");
    assert_eq!(call("--add(1px, red)"), "3px", "un argumento que no vale deja el valor por defecto");
    assert_eq!(call("--add(1px, 2px, 3px)"), "auto", "sobran argumentos");
    assert_eq!(call("--add()"), "auto", "falta uno sin valor por defecto");
    assert_eq!(call("--nada(1px)"), "auto");
    assert_eq!(call("calc(--add(1px) * 2)"), "6px");
    let lists = "@function --max(--list) { result: max(var(--list)) } #t { width: --max({1px, 7px, 2px}) }";
    assert_eq!(on_target(lists, "width"), "7px");
}

#[test]
fn keywords_and_types_inside_a_function() {
    let css = "@function --in(--x: inherit) { result: var(--x) }
        @function --back(--x: 5px) { --x: 1px; --x: initial; result: var(--x) }
        @function --wide() { result: inherit }
        @function --bad() returns <length> { result: 3s }
        #p { --x: heredado; color: rgb(1, 2, 3) }
        #t { --a: --in(); --b: --back(7px); color: --wide(); --c: --bad(); --d: var(--c, sin) }";
    let (doc, e) = styled(PAGE, css);
    let see = |p| value(&doc, &e, "t", p);
    assert_eq!(see("--a"), "heredado");
    assert_eq!(see("--b"), "7px");
    assert_eq!(see("color"), "rgb(1, 2, 3)");
    assert_eq!(see("--c"), "");
    assert_eq!(see("--d"), "sin");
}

#[test]
fn scoping_is_dynamic_and_cycles_are_invalid() {
    let css = "@function --outer() { --v: fuera; result: --inner() }
        @function --inner() { result: var(--v) }
        @function --self() { result: --self() }
        @function --unused() { --x: --unused(); result: 1 }
        @function --ping() { result: --pong() }
        @function --pong() { result: --ping() }
        @function --reads() { result: var(--e, respaldo) }
        @function --uses(--n) { result: var(--n) }
        #t { --a: --outer(); --b: var(--none, ok) --self(); --c: --unused(); --d: --ping();
             --e: --reads(); --f: var(--e, ciclo); --g: --uses(--uses(--uses(anidado))) }";
    let (doc, e) = styled(PAGE, css);
    let see = |p| value(&doc, &e, "t", p);
    assert_eq!(see("--a"), "fuera");
    for name in ["--b", "--c", "--d", "--e"] {
        assert_eq!(see(name), "", "{name}");
    }
    assert_eq!(see("--f"), "ciclo");
    assert_eq!(see("--g"), "anidado", "las llamadas de un argumento no son un ciclo");
}

#[test]
fn conditions_layers_and_font_relative_types() {
    let css = "@layer a, b;
        @layer b { @function --l() { result: b } }
        @layer a { @function --l() { result: a } }
        @function --c() { result: no; @media (min-width: 1px) { result: si } @supports (nope: 1) { result: mal } }
        @function --em(--x <length>: 2em) returns <length> { result: var(--x) }
        @property --w { syntax: '<length>'; inherits: false; initial-value: 0px }
        #t { font-size: 10px; --a: --l(); --b: --c(); --w: --em(); width: --em(3em) }";
    let (doc, e) = styled(PAGE, css);
    let see = |p| value(&doc, &e, "t", p);
    assert_eq!(see("--a"), "b");
    assert_eq!(see("--b"), "si");
    assert_eq!(see("--w"), "20px");
    assert_eq!(see("width"), "30px");
}

#[test]
fn a_change_in_a_parent_variable_reaches_who_calls() {
    let css = "@function --f() { result: var(--c) } #p { --c: 1px } #p.x { --c: 2px } #t { width: --f() }";
    let (mut doc, mut e) = styled(PAGE, css);
    assert_eq!(value(&doc, &e, "t", "width"), "1px");
    let p = by_id(&doc, "p");
    doc.set_attr(p, "class", "x");
    e.attribute_changed(&doc, p, "class", None);
    e.restyle(&doc, &NoState);
    assert_eq!(value(&doc, &e, "t", "width"), "2px");
}

#[test]
fn hostile_functions_are_bounded() {
    // Cada una llama dos veces a la siguiente: sin tope serian 2^40 llamadas.
    let mut css = String::new();
    for i in 0..40 {
        css += &format!("@function --f{i}() {{ result: --f{}() --f{}() }} ", i + 1, i + 1);
    }
    css += "@function --f40() { result: x } #t { --a: --f0(); --b: var(--a, tope) }";
    assert_eq!(on_target(&css, "--b"), "tope");
    // Una cadena mas larga de lo que se admite a la vez.
    let mut css = String::new();
    for i in 0..5000 {
        css += &format!("@function --g{i}() {{ result: --g{}() }} ", i + 1);
    }
    css += "#t { --a: --g0(); --b: var(--a, tope) }";
    assert_eq!(on_target(&css, "--b"), "tope");
}
