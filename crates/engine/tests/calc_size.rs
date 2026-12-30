//! `calc-size()` e `interpolate-size`.
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>\
body { margin: 0 } .c > div { height: 40px; width: 50px }\
#flex { display: flex; flex-direction: column } #row { display: flex; width: 400px }\
#slide { interpolate-size: allow-keywords; height: 0; overflow: hidden; transition: height 1s linear }\
#plain { height: 0; overflow: hidden; transition: height 1s linear }\
</style>\
<div style='width: 300px'>\
<div id=half class=c style='height: calc-size(auto, size / 2)'><div></div><div></div></div>\
<div id=more class=c style='height: calc-size(auto, size + 10px); padding: 5px'><div></div></div>\
<div id=step class=c style='height: calc-size(auto, round(up, size, 100px))'><div></div></div>\
<div id=wide style='width: calc-size(auto, size - 100px); height: 1px'></div>\
<div id=min style='width: calc-size(min-content, size * 2); height: 1px'><div style='width: 30px'></div></div>\
<div id=any style='width: calc-size(any, 50% + 1px); height: 1px'></div>\
<div id=bounded style='height: calc-size(auto, size); max-height: 15px'><div style='height:40px'></div></div>\
<div id=em class=c style='font-size: 10px; height: calc-size(auto, size + 2em)'><div></div></div>\
</div>\
<div id=flex><div id=item class=c style='flex-basis: calc-size(auto, size * 3)'><div></div></div></div>\
<div id=row><div id=grown style='flex-basis: calc-size(content, size + 20px)'><div style='width: 30px; height: 1px'></div></div></div>\
<div style='width: 200px'>\
<div id=floor style='width: 0; height: 0; min-width: calc-size(auto, size + 20px)'></div>\
<div id=low style='height: 5px; min-height: calc-size(min-content, size * 2)'><div style='height: 7px'></div></div>\
<div id=shrink style='width: fit-content'><div style='width: 200px; max-width: calc-size(min-content, size * 2)'><div style='width: 7px'></div></div></div>\
</div>\
<div id=flex2 style='display: flex; flex-direction: column'><div id=fixed style='flex-basis: calc-size(any, 70px)'></div></div>\
<div style='display: flex'><div id=scroller style='overflow: hidden; width: 0; min-width: calc-size(auto, size + 20px)'><div style='width: 50px'></div></div></div>\
<div style='display: flex; width: 100px'><div id=both style='flex: none; flex-basis: calc-size(auto, size + 4px); width: calc-size(auto, size * 2)'><div style='width: 30px'></div></div></div>\
<div id=logical style='interpolate-size: allow-keywords; inline-size: max-content; transition: inline-size 1s linear'><div style='width: 100px; height: 1px'></div></div>\
<div style='display: flex; flex-direction: column'><div id=tall style='flex-basis: calc-size(auto, size + 4px); height: calc-size(auto, size * 2)'><div style='height: 30px'></div></div></div>\
<div style='height: 100px'><div id=fill style='height: calc-size(stretch, size / 4)'></div></div>\
<div id=deep style='height: 1px'></div>\
<div id=slide><div style='height: 80px'></div></div>\
<div id=plain><div style='height: 80px'></div></div>";

#[test]
fn calc_size_is_the_size_of_its_basis_through_the_calculation() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.settle().tick(16);
    let get = |t: &mut Test, id: &str, what: &str| t.js(&format!("{id}.getBoundingClientRect().{what}"));
    for (id, what, want) in [
        ("half", "height", "40"),
        ("more", "height", "60"),
        ("step", "height", "100"),
        ("wide", "width", "200"),
        ("min", "width", "60"),
        ("any", "width", "151"),
        ("bounded", "height", "15"),
        ("em", "height", "60"),
        ("item", "height", "120"),
        ("grown", "width", "50"),
        ("floor", "width", "20"),
        ("low", "height", "14"),
        ("shrink", "width", "14"),
        ("fixed", "height", "70"),
        ("scroller", "width", "20"),
        ("both", "width", "64"),
        ("tall", "height", "64"),
        ("fill", "height", "25"),
    ] {
        assert_eq!(get(&mut t, id, what), want, "{id}");
    }
    // Una cuenta que se doblaria en cada nivel no crece sin fin.
    t.js("let w = 'calc-size(any, 1px)'; for (let i = 0; i < 31; i++) w = `calc-size(${w}, min(size, size) + max(size, size))`; deep.style.width = w; 0");
    t.tick(16);
    assert!(get(&mut t, "deep", "width").parse::<f32>().is_ok());
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn keyword_sizes_animate_only_when_allowed() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.settle().tick(16);
    t.js("slide.style.height = 'auto'; plain.style.height = 'auto'; logical.style.inlineSize = '20px'; 0");
    t.tick(16).tick(500);
    let width = t.js("logical.getBoundingClientRect().width").parse::<f32>().unwrap();
    assert!(width > 40.0 && width < 80.0, "{width}");
    let height = |t: &mut Test, id: &str| t.js(&format!("{id}.getBoundingClientRect().height")).parse::<f32>().unwrap();
    let mid = height(&mut t, "slide");
    assert!(mid > 20.0 && mid < 60.0, "{mid}");
    assert_eq!(height(&mut t, "plain"), 80.0);
    t.tick(700);
    assert_eq!(height(&mut t, "slide"), 80.0);
    // De vuelta, igual.
    t.js("slide.style.height = ''; 0");
    t.tick(16).tick(500);
    let mid = height(&mut t, "slide");
    assert!(mid > 20.0 && mid < 60.0, "{mid}");
}

#[test]
fn calc_size_is_parsed_and_serialized() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><div id=d></div>");
    let set = |t: &mut Test, prop: &str, value: &str| t.js(&format!("d.style.{prop} = ''; d.style.{prop} = '{value}'; d.style.{prop}"));
    for (prop, value, want) in [
        ("width", "calc-size(auto, size)", "calc-size(auto, size)"),
        ("height", "calc-size(min-content, size * 2)", "calc-size(min-content, 2 * size)"),
        ("maxHeight", "calc-size(fit-content, 30px + size / 2)", "calc-size(fit-content, 30px + (0.5 * size))"),
        ("width", "calc-size(any, 50px + 30%)", "calc-size(any, 30% + 50px)"),
        ("width", "calc-size(calc-size(any, 30px), size)", "calc-size(calc-size(any, 30px), size)"),
        ("flexBasis", "calc-size(content, size)", "calc-size(content, size)"),
        ("maxWidth", "calc-size(auto, size)", ""),
        ("width", "calc-size(content, size)", ""),
        ("width", "calc-size(any, size)", ""),
        ("width", "calc-size(0, 0px)", ""),
        ("width", "calc-size(30px)", ""),
        ("width", "calc(calc-size(auto, size))", ""),
        ("width", "size", ""),
        ("margin", "calc-size(auto, size)", ""),
    ] {
        assert_eq!(set(&mut t, prop, value), want, "{prop}: {value}");
    }
    assert_eq!(
        t.js(
            "[CSS.supports('height', 'calc-size(auto, size)'), CSS.supports('interpolate-size', 'allow-keywords'), getComputedStyle(d).interpolateSize].join()"
        ),
        "true,true,numeric-only"
    );
}

#[test]
fn anchor_sizes_work_inside_calc_size() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>body { margin: 0 } #a { anchor-name: --a; width: 60px; height: 30px } .b { position: absolute; position-anchor: --a }</style>\
<div id=a></div>\
<div id=any class=b style='width: calc-size(any, anchor-size(width) + 10px); height: 5px'></div>\
<div id=own class=b style='height: calc-size(auto, size + anchor-size(height))'><div style='width: 8px; height: 12px'></div></div>\
<div id=nested class=b style='width: calc-size(calc-size(any, anchor-size(height)), size * 2); height: 5px'></div>\
<div id=missing class=b style='width: calc-size(any, anchor-size(--no width, 7px) * 2); height: 5px'></div>\
<div id=none class=b style='width: calc-size(any, anchor-size(--no width) * 2); height: 5px'><div style='width: 21px'></div></div>",
    );
    t.settle().tick(16);
    for (id, what, want) in [("any", "width", "70"), ("own", "height", "42"), ("nested", "width", "60"), ("missing", "width", "14"), ("none", "width", "21")] {
        assert_eq!(t.js(&format!("{id}.getBoundingClientRect().{what}")), want, "{id}");
    }
}

/// Sobre `auto`, se estira donde lo haria `auto` y la cuenta va despues (medido con Chrome).
#[test]
fn calc_size_on_auto_stretches_like_auto() {
    let mut t = Test::scripted();
    let empty = "<div style='container-type: inline-size'>a</div>";
    let grid = "<div style='display: grid; grid-template-columns: 100px 1fr'><b></b>";
    t.load(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0; width: 400px; font: 16px/18px serif }} .c {{ width: calc-size(auto, size) }} .h {{ width: calc-size(auto, size / 2) }}\
         .t {{ height: calc-size(auto, size) }} .u {{ height: calc-size(auto, size / 2) }}</style>\
         {grid}<div id=a class=c>{empty}</div></div>{grid}<div id=b class=h>{empty}</div></div>\
         <div style='display: flex; flex-direction: column'><div id=c class=c>{empty}</div></div>\
         <div style='display: flex; flex-flow: column wrap'><div id=d class=h>{empty}</div></div>\
         <div style='display: flex; height: 60px'><div id=e class=t style='width: 20px'></div><div id=f class=u style='width: 20px'></div></div>\
         <div style='display: grid; height: 60px'><div id=g class=t></div></div><div style='display: grid; height: 60px'><div id=h class=u></div></div>\
         <div style='position: relative; height: 50px'><div id=i class='c u' style='position: absolute; inset: 0 20px 10px 10px'>a</div></div>\
         <div style='display: grid; height: 60px'><div id=j class=t style='align-self: start'>a</div></div>"
    ));
    t.settle().tick(16);
    let size = |t: &mut Test, id: &str| t.js(&format!("(r => r.width + 'x' + r.height)({id}.getBoundingClientRect())"));
    for (id, want) in [
        ("a", "300x18"),
        ("b", "150x18"),
        ("c", "400x18"),
        ("d", "200x18"),
        ("e", "20x60"),
        ("f", "20x30"),
        ("g", "400x60"),
        ("h", "400x30"),
        ("i", "370x20"),
        ("j", "400x18"),
    ] {
        assert_eq!(size(&mut t, id), want, "{id}");
    }
}
