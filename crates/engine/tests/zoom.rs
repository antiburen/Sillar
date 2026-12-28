//! `zoom` (CSS Viewport 1): el valor usado se hereda multiplicado y el computado no.
#![forbid(unsafe_code)]

mod common;
use common::*;

fn loaded(body: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!("<!DOCTYPE html><style>body {{ margin: 0; line-height: 1 }} div {{ position: relative }}</style>{body}"));
    t
}

/// `left,top,width,height` de la caja de borde de `#id` en el viewport.
fn rect(t: &mut Test, id: &str) -> String {
    t.js(&format!("(r => [r.left, r.top, r.width, r.height].join())(document.getElementById('{id}').getBoundingClientRect())"))
}

fn computed(t: &mut Test, id: &str, props: &str) -> String {
    t.js(&format!("'{props}'.split(' ').map(p => getComputedStyle(document.getElementById('{id}')).getPropertyValue(p)).join(' ')"))
}

#[test]
fn used_lengths_are_multiplied_and_computed_ones_are_not() {
    let mut t = loaded(
        "<style>#a { zoom: 2; font-size: 10px; border: 3px solid; padding: 4px; margin: 5px; width: 10em; height: 20px; text-indent: 1em }
         #b { zoom: 150%; width: 50%; height: calc(10px + 1em); border: 1px solid }</style>
         <div id=a><div id=b></div></div>",
    );
    assert_eq!(rect(&mut t, "a"), "10,10,228,68");
    // Hereda 10px, que se multiplican por 3; el porcentaje ya es de algo multiplicado.
    assert_eq!(rect(&mut t, "b"), "24,24,106,66");
    assert_eq!(computed(&mut t, "a", "zoom width height font-size border-top-width padding-left margin-left"), "2 100px 20px 10px 3px 4px 5px");
    assert_eq!(computed(&mut t, "b", "zoom width height font-size text-indent"), "1.5 33.333px 20px 10px 10px");
    assert_eq!(t.js("[a.currentCSSZoom, b.currentCSSZoom, document.body.currentCSSZoom].join()"), "2,3,1");
}

#[test]
fn normal_and_zero_mean_one_and_a_change_relays_out() {
    let mut t = loaded("<div id=a style='width: 40px; height: 10px; zoom: normal'></div>");
    assert_eq!((rect(&mut t, "a"), computed(&mut t, "a", "zoom")), ("0,0,40,10".into(), "1".into()));
    t.js("a.style.zoom = '0'");
    assert_eq!(computed(&mut t, "a", "zoom"), "1");
    t.js("a.style.zoom = 3");
    assert_eq!(rect(&mut t, "a"), "0,0,120,30");
    t.js("a.style.zoom = ''");
    assert_eq!((rect(&mut t, "a"), t.js("a.currentCSSZoom")), ("0,0,40,10".into(), "1".into()));
    // Los valores sin sentido se descartan y el producto tiene tope.
    t.js("a.style.zoom = -2");
    assert_eq!(computed(&mut t, "a", "zoom"), "1");
    t.js("document.body.style.zoom = 1000; a.style.zoom = 1000");
    assert_eq!(t.js("a.currentCSSZoom"), "1000");
}

#[test]
fn offset_client_and_scroll_leave_the_zoom_out_and_rects_do_not() {
    let mut t = loaded(
        "<style>#s { zoom: 2; width: 100px; height: 50px; margin: 3px; border: 1px solid; overflow: hidden }
         #s div { width: 300px; height: 200px }</style>
         <div id=s><div id=d></div></div>",
    );
    assert_eq!(rect(&mut t, "s"), "6,6,204,104");
    assert_eq!(t.js("[s.offsetLeft, s.offsetTop, s.offsetWidth, s.offsetHeight].join()"), "3,3,102,52");
    assert_eq!(t.js("[s.clientLeft, s.clientWidth, s.clientHeight, s.scrollWidth, s.scrollHeight].join()"), "1,100,50,300,200");
    assert_eq!(t.js("s.scrollTo(10, 20); [s.scrollLeft, s.scrollTop].join()"), "10,20");
    // El desplazamiento en pixeles es el doble: el contenido se ha movido 20 y 40.
    assert_eq!(rect(&mut t, "d"), "-12,-32,600,400");
    assert_eq!(t.js("s.scrollTop = 30; String(s.scrollTop)"), "30");
}

#[test]
fn mouse_offsets_are_in_the_targets_own_pixels() {
    let mut t = loaded("<div id=a style='zoom: 4; margin: 5px; width: 20px; height: 20px'></div>");
    t.js("a.addEventListener('click', e => document.title = [e.clientX, e.offsetX, e.offsetY].join())");
    t.click(60, 40);
    assert_eq!(t.js("document.title"), "60,10,5");
}

#[test]
fn natural_sizes_and_svg_scale_with_the_zoom() {
    let mut t = loaded(
        "<div style='zoom: 2'><canvas id=c width=30 height=20 style='display: block'></canvas>
         <svg id=s width=40 height=30 style='display: block'><rect id=r width=10 height=10 fill=red /></svg>
         <input id=i type=checkbox style='display: block; margin: 0'></div>",
    );
    assert_eq!(rect(&mut t, "c"), "0,0,60,40");
    assert_eq!(rect(&mut t, "s"), "0,40,80,60");
    // Lo de dentro del `<svg>` va en unidades de su lienzo, que se escala entero.
    assert_eq!(rect(&mut t, "r"), "0,40,20,20");
    assert_eq!(t.js("[r.getBBox().width, getComputedStyle(r).width].join()"), "10,10px");
    assert_eq!(rect(&mut t, "i"), "0,100,26,26");
    assert_eq!(t.js("String(document.elementFromPoint(15, 55).id)"), "r");
}

#[test]
fn zoom_animates_as_a_number() {
    let mut t = loaded("<div id=a style='width: 10px; height: 10px'></div>");
    t.js("a.animate({ zoom: [1, 3] }, { duration: 1000, fill: 'both' }).currentTime = 500");
    assert_eq!((computed(&mut t, "a", "zoom"), rect(&mut t, "a")), ("2".into(), "0,0,20,20".into()));
    t.js("a.getAnimations()[0].cancel(); a.style.transition = 'zoom 1s linear'; a.offsetWidth; a.style.zoom = 5");
    t.js("a.offsetWidth; a.getAnimations()[0].currentTime = 250");
    assert_eq!(computed(&mut t, "a", "zoom"), "2");
}

#[test]
fn observers_container_queries_and_blank_frames_see_their_own_pixels() {
    let mut t = loaded(
        "<style>#c { zoom: 2; width: 100px; container-type: inline-size } @container (width: 100px) { #q { color: rgb(1, 2, 3) } }
         #o { zoom: 2; width: 40px; height: 30px; padding: 5px }</style>
         <div id=c><div id=q>x</div></div><div id=o></div><iframe id=f style='zoom: 2; width: 100px; height: 50px; border: 0; display: block'></iframe>",
    );
    assert_eq!(computed(&mut t, "q", "color"), "rgb(1, 2, 3)");
    t.js("new ResizeObserver(([e]) => document.title = [e.contentRect.x, e.contentRect.width, e.borderBoxSize[0].blockSize, e.devicePixelContentBoxSize[0].inlineSize].join()).observe(o)");
    t.settle().tick(50).settle();
    assert_eq!(t.js("document.title"), "5,40,40,80");
    // El documento del marco mide lo suyo, sin el zoom, y se pinta ampliado.
    assert_eq!(t.js("[f.contentWindow.innerWidth, f.contentWindow.innerHeight].join()"), "100,50");
}

#[test]
fn a_zoom_change_does_not_start_transitions_of_lengths() {
    let mut t = loaded("<div id=a style='transition: all 1s; width: 10px; height: 10px'></div>");
    t.js("a.offsetWidth; a.style.zoom = 2; a.offsetWidth");
    assert_eq!(t.js("a.getAnimations().map(x => x.transitionProperty).join()"), "zoom");
}

#[test]
fn computed_values_adjusted_after_the_cascade_keep_the_adjustment() {
    let mut t = loaded(
        "<style>#d { transform: translate(5px); transition: none } #o { zoom: 2; transform: translate(5px); width: 10px; height: 10px }
         dialog { width: 20px; position: relative }</style>
         <div style='zoom: 2'><dialog id=m></dialog><div style='display: none'><div id=d></div></div></div><div id=o></div>",
    );
    t.js("m.showModal()");
    assert_eq!(computed(&mut t, "m", "position width"), "absolute 20px");
    assert_eq!(computed(&mut t, "d", "transform"), "none");
    // La matriz resuelta no lleva el zoom.
    assert_eq!(computed(&mut t, "o", "transform"), "matrix(1, 0, 0, 1, 5, 0)");
}

#[test]
fn pseudo_elements_without_rules_inherit_the_zoom() {
    let mut t = loaded(
        "<style>ul { margin: 0; list-style-position: inside }</style>
         <img id=pre style='display: none' src=\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/%3E\">
         <div style='zoom: 2; font-size: 2px'><ul id=u></ul></div>",
    );
    t.settle();
    // La vineta se crea con su imagen ya cargada.
    t.js("u.innerHTML = '<li id=l></li>'; l.style.listStyleImage = `url(\"${pre.src}\")`");
    t.settle();
    // El computado de lo heredado va sin multiplicar.
    let js = "['::marker', '::selection', '::before'].map(p => getComputedStyle(l, p).fontSize).join()";
    assert_eq!(t.js(js), "2px,2px,2px");
    // La imagen se amplia: la linea mide al menos sus 20px.
    assert_eq!(t.js("String(l.getBoundingClientRect().height >= 20)"), "true");
}

#[test]
fn hostile_zoom_values_stay_within_bounds() {
    let open = "<div style='zoom: 1000'>".repeat(64);
    let tiny = "<div style='zoom: 1e-30'>".repeat(64);
    let inner = "x <img style='width: 1e38px; height: 10px'> <svg width=10 height=10></svg><canvas></canvas><input>";
    let close = "</div>".repeat(64);
    let mut t = loaded(&format!(
        "{open}<div id=a style='width: 10px; font-size: 100px'>{inner}</div>{close}
         {tiny}<div id=b style='width: 10px'>{inner}</div>{close}
         <div id=c style='zoom: -3; width: 10px; height: 10px'></div><div id=d style='zoom: calc(1e39 * 1e39); width: 1px; height: 1px'></div>"
    ));
    t.paint();
    assert_eq!(t.js("[a.currentCSSZoom, b.currentCSSZoom, c.currentCSSZoom, d.currentCSSZoom].join()"), "1000,0.0010000000474974513,1,1000");
}

#[test]
fn a_zoomed_border_of_a_fraction_of_a_pixel_does_not_make_a_text_area_overflow() {
    let mut t = loaded(
        "<style>textarea { display: block; resize: none; width: 50%; padding: 5px; border: 2px solid }</style>
         <div style='zoom: 1.25'><textarea id=a rows=1></textarea></div>",
    );
    assert_eq!(t.js("String(a.scrollHeight - a.clientHeight)"), "0");
}
