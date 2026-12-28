//! `corner-shape` (css-borders-4): lectura, serializacion, valor calculado, abreviaturas, logicas e
//! interpolacion.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_css::values::*;
use sillar_css::*;

fn block(text: &str) -> DeclarationBlock {
    DeclarationBlock::parse(text, &ParseOptions::default())
}

fn shapes(declarations: &str) -> [f32; 4] {
    let css = format!("#t {{ {declarations} }}");
    let (doc, engine) = styled("<html><body><div id=t></div></body></html>", &css);
    engine.style(by_id(&doc, "t")).unwrap().corner_shapes()
}

const INF: f32 = f32::INFINITY;

#[test]
fn keywords_and_superellipse_compute_to_the_function() {
    assert_eq!(computed("", "corner-top-left-shape"), "superellipse(1)");
    for (written, k) in [
        ("round", "1"),
        ("SQUIRCLE", "2"),
        ("square", "infinity"),
        ("bevel", "0"),
        ("scoop", "-1"),
        ("notch", "-infinity"),
        ("superellipse(1.5)", "1.5"),
        ("superellipse(-0.25)", "-0.25"),
        ("superellipse(Infinity)", "infinity"),
        ("superellipse(-INFINITY)", "-infinity"),
        ("superellipse(calc(1 + 2))", "3"),
    ] {
        let got = computed(&format!("corner-top-left-shape: {written}"), "corner-top-left-shape");
        assert_eq!(got, format!("superellipse({k})"), "{written}");
    }
}

#[test]
fn invalid_values_are_dropped() {
    for bad in [
        "oval",
        "superellipse()",
        "superellipse(1 2)",
        "superellipse(1px)",
        "superellipse(10%)",
        "superellipse(inf)",
        "superellipse(+infinity)",
        "round round",
        "superellipse(1), round",
    ] {
        assert_eq!(block(&format!("corner-top-left-shape: {bad}")).css_text(), "", "{bad}");
    }
    for bad in ["corner-shape: round bevel scoop notch square", "corner-top-shape: round bevel scoop", "corner-shape: 10px"] {
        assert_eq!(block(bad).css_text(), "", "{bad}");
    }
    // Las abreviaturas con radio no admiten mas de uno de cada ni radios negativos.
    for bad in ["corner: -1px", "corner-top-left: round 1px bevel", "corner-top: 1px 2px 3px", "corner-top-left: 1px 2px 3px"] {
        assert_eq!(block(bad).css_text(), "", "{bad}");
    }
}

#[test]
fn declared_values_keep_the_keyword() {
    for (property, written, expected) in [
        ("corner-top-left-shape", "Bevel", "bevel"),
        ("corner-top-left-shape", "superellipse(1)", "superellipse(1)"),
        ("corner-shape", "scoop", "scoop"),
        ("corner-shape", "scoop scoop scoop scoop", "scoop"),
        ("corner-shape", "scoop notch scoop notch", "scoop notch"),
        ("corner-shape", "round bevel square", "round bevel square"),
        ("corner-shape", "round bevel square notch", "round bevel square notch"),
        ("corner-top-shape", "bevel bevel", "bevel"),
        ("corner-inline-start-shape", "bevel notch", "bevel notch"),
    ] {
        let b = block(&format!("{property}: {written}"));
        assert_eq!(b.property_value(property), expected, "{property}: {written}");
    }
}

#[test]
fn side_and_corner_shorthands_expand_in_order() {
    assert_eq!(shapes("corner-shape: bevel"), [0.0; 4]);
    assert_eq!(shapes("corner-shape: bevel scoop notch square"), [0.0, -1.0, -INF, INF]);
    assert_eq!(shapes("corner-shape: bevel scoop notch"), [0.0, -1.0, -INF, -1.0]);
    assert_eq!(shapes("corner-top-shape: bevel notch"), [0.0, -INF, 1.0, 1.0]);
    assert_eq!(shapes("corner-right-shape: bevel notch"), [1.0, 0.0, -INF, 1.0]);
    assert_eq!(shapes("corner-bottom-shape: bevel notch"), [1.0, 1.0, -INF, 0.0]);
    assert_eq!(shapes("corner-left-shape: bevel notch"), [0.0, 1.0, 1.0, -INF]);
}

#[test]
fn logical_corners_follow_the_writing_mode() {
    let all = "corner-start-start-shape: bevel; corner-start-end-shape: scoop; corner-end-start-shape: notch; corner-end-end-shape: square";
    assert_eq!(shapes(all), [0.0, -1.0, INF, -INF]);
    assert_eq!(shapes(&format!("direction: rtl; {all}")), [-1.0, 0.0, -INF, INF]);
    assert_eq!(shapes(&format!("writing-mode: vertical-rl; {all}")), [-INF, 0.0, -1.0, INF]);
    assert_eq!(shapes("corner-block-start-shape: bevel notch"), [0.0, -INF, 1.0, 1.0]);
    assert_eq!(shapes("corner-block-end-shape: bevel notch"), [1.0, 1.0, -INF, 0.0]);
    assert_eq!(shapes("corner-inline-start-shape: bevel notch"), [0.0, 1.0, 1.0, -INF]);
    assert_eq!(shapes("corner-inline-end-shape: bevel notch"), [1.0, 0.0, -INF, 1.0]);
    assert_eq!(shapes("writing-mode: vertical-lr; corner-block-start-shape: bevel notch"), [0.0, 1.0, 1.0, -INF]);
}

#[test]
fn corner_shorthands_set_radius_and_shape() {
    let d = "corner: 10px 20px / 5px bevel scoop";
    assert_eq!(computed(d, "border-top-left-radius"), "10px 5px");
    assert_eq!(computed(d, "border-top-right-radius"), "20px 5px");
    assert_eq!(shapes(d), [0.0, -1.0, 0.0, -1.0]);
    assert_eq!(computed("corner-top-left: notch 3px / 4px", "border-top-left-radius"), "3px 4px");
    assert_eq!(computed("corner-top-left: 3px 4px notch", "border-top-left-radius"), "3px 4px");
    // Lo que se omite vuelve a su valor inicial.
    let d = "border-radius: 9px; corner-shape: bevel; corner-top: 5px 6px / 7px";
    assert_eq!(computed(d, "border-top-left-radius"), "5px 7px");
    assert_eq!(computed(d, "border-top-right-radius"), "6px 7px");
    assert_eq!(computed(d, "border-bottom-left-radius"), "9px");
    assert_eq!(shapes(d), [1.0, 1.0, 0.0, 0.0]);
    let d = "border-radius: 9px; corner-bottom-right: squircle";
    assert_eq!(computed(d, "border-bottom-right-radius"), "0px");
    assert_eq!(shapes(d), [1.0, 1.0, 2.0, 1.0]);
    // Logicas.
    let d = "direction: rtl; corner-block-start: 4px bevel";
    assert_eq!(computed(d, "border-top-right-radius"), "4px");
    assert_eq!(shapes(d), [0.0, 0.0, 1.0, 1.0]);
}

#[test]
fn corner_shorthands_serialize_short() {
    for (written, property, expected) in [
        ("corner: 10px bevel", "corner", "bevel 10px"),
        ("corner: 10px", "corner", "10px"),
        ("corner: notch", "corner", "notch"),
        ("corner: round 0px", "corner", "0px"),
        ("corner-top-left: 1px 2px scoop", "corner-top-left", "scoop 1px 2px"),
        ("corner-top: 1px 2px / 3px squircle bevel", "corner-top", "squircle bevel 1px 2px / 3px"),
    ] {
        let b = block(written);
        let got = b.property_value(property);
        assert_eq!(got, expected, "{written}");
        // Lo escrito se vuelve a leer igual.
        assert_eq!(block(&format!("{property}: {got}")).property_value(property), expected, "{written}");
    }
    let (doc, e) = styled("<html><body><div id=t></div></body></html>", "#t { corner: 10px bevel }");
    assert_eq!(value(&doc, &e, "t", "corner"), "superellipse(0) 10px");
    assert_eq!(value(&doc, &e, "t", "corner-shape"), "superellipse(0)");
    assert_eq!(value(&doc, &e, "t", "border-radius"), "10px");
}

#[test]
fn shapes_interpolate_by_the_half_corner() {
    let at = |from: f32, to: f32, t: f32| {
        let (from, to) = (computed_value(from), computed_value(to));
        from.lerp(&to, t).unwrap().k
    };
    assert_eq!(at(-INF, INF, 0.5), 0.0);
    assert_eq!(at(1.0, 1.0, 0.5), 1.0);
    assert_eq!(at(1.0, -1.0, 0.5), 0.0);
    assert_eq!(at(0.0, INF, 0.0), 0.0);
    assert_eq!(at(0.0, INF, 1.0), INF);
    // A medio camino de `round` a `square`, la media esquina es la media de las dos.
    let half = |k: f32| 0.5f64.powf(f64::from(-k).exp2());
    let k = at(1.0, INF, 0.5);
    assert!((half(k) - (half(1.0) + 1.0) / 2.0).abs() < 1e-6, "{k}");
}

fn computed_value(k: f32) -> CornerShape {
    let text = if k == INF {
        "square".to_owned()
    } else if k == -INF {
        "notch".to_owned()
    } else {
        format!("superellipse({k})")
    };
    let css = format!("#t {{ corner-top-left-shape: {text} }}");
    let (doc, engine) = styled("<html><body><div id=t></div></body></html>", &css);
    let style = engine.style(by_id(&doc, "t")).unwrap();
    match style.get(sillar_css::LonghandId::corner_top_left_shape) {
        PropertyValue::corner_top_left_shape(s) => s,
        other => panic!("{other:?}"),
    }
}
