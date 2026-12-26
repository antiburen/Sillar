//! `currentScale` y `currentTranslate` del `<svg>` mas externo (SVG 2).
#![forbid(unsafe_code)]

mod common;

use common::{Test, pixel, raster};

const PAGE: &str = "<!DOCTYPE html><body style='margin:0'>\
<svg id=s width=200 height=200 style='display:block'><rect id=r width=100 height=100 fill='#0a0'/>\
<svg id=in y=150 width=20 height=20><rect width=10 height=10 /></svg></svg>";

fn load() -> Test {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    t.js("var s = document.getElementById('s'), r = document.getElementById('r'), inner = document.getElementById('in');
          var box = () => { const b = r.getBoundingClientRect(); return [b.x, b.y, b.width, b.height].join(); };
          var m = x => [x.a, x.b, x.c, x.d, x.e, x.f].join();
          var at = (x, y) => document.elementFromPoint(x, y).id; 0");
    t
}

#[test]
fn the_outermost_svg_is_magnified_and_moved() {
    let mut t = load();
    assert_eq!(t.js("[s.currentScale, s.currentTranslate.x, s.currentTranslate.y, s.currentTranslate === s.currentTranslate].join()"), "1,0,0,true");
    assert_eq!(t.js("[box(), at(80, 80)].join(' ')"), "0,0,100,100 r");
    let green = |t: &mut Test, x, y| {
        let px = raster(&t.paint(), 200, 200);
        pixel(&px, 200, x, y) == (0, 170, 0)
    };
    assert!(green(&mut t, 80, 80) && green(&mut t, 5, 5));
    t.js("s.currentScale = 0.5; s.currentTranslate.x = 10; s.currentTranslate.y = 20; 0");
    assert!(green(&mut t, 30, 40) && !green(&mut t, 80, 80) && !green(&mut t, 5, 5));
    // Lo pintado, lo que se apunta y lo que se mide van juntos; la geometria propia no cambia.
    assert_eq!(t.js("[s.currentScale, s.currentTranslate.x, s.currentTranslate.y].join()"), "0.5,10,20");
    assert_eq!(t.js("[box(), at(30, 40), at(80, 80)].join(' ')"), "10,20,50,50 r s");
    assert_eq!(t.js("[m(r.getScreenCTM()), m(r.getCTM()), r.getBBox().width].join(' ')"), "0.5,0,0,0.5,10,20 1,0,0,1,0,0 100");
    assert_eq!(t.js("try { s.currentScale = NaN } catch (e) { e.name }"), "TypeError");
    assert_eq!(t.js("s.currentTranslate = null; typeof s.currentTranslate"), "object");
}

#[test]
fn an_inner_svg_keeps_the_identity_and_is_read_only() {
    let mut t = load();
    assert_eq!(t.js("inner.currentScale = 5; [inner.currentScale, inner.currentTranslate.x, inner.currentTranslate.y].join()"), "1,0,0");
    assert_eq!(t.js("try { inner.currentTranslate.x = 3 } catch (e) { e.name }"), "NoModificationAllowedError");
    assert_eq!(t.js("try { Object.getOwnPropertyDescriptor(SVGSVGElement.prototype, 'currentScale').get.call(r) } catch (e) { e.name }"), "TypeError");
}
