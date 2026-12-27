//! `CSS.highlights` y `::highlight()`: lo que ven los scripts (como en Chrome 159) y lo que se
//! pinta.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_gfx::Color;

const BACK: Color = Color::rgb(1, 2, 3);
const OTHER: Color = Color::rgb(4, 5, 6);

fn page(css: &str) -> Test {
    let mut t = Test::scripted();
    t.load(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0; font: 20px monospace }} {css}</style><div id=p>hola <span id=s>mundo</span></div>
         <script>var p = document.getElementById('p'), s = document.getElementById('s'), t = p.firstChild;
         function range(node, a, b) {{ var r = new Range(); r.setStart(node, a); r.setEnd(node, b); return r }}
         var r = range(t, 0, 4), h = new Highlight(r);
         function err(f) {{ try {{ f(); return 'no' }} catch (e) {{ return e.name + ': ' + e.message }} }}</script>"
    ));
    assert!(t.errors().is_empty(), "{:?}", t.errors());
    t
}

#[test]
fn un_resaltado_se_pinta_sin_rehacer_el_layout() {
    let mut t = page("::highlight(a) { background-color: rgb(1, 2, 3); color: rgb(200, 0, 100); text-decoration: underline }");
    let before = t.paint();
    assert!(fills(&before, BACK).is_empty());
    let (passes, runs) = (t.page.layout_passes(), glyph_runs(&before));

    t.js("CSS.highlights.set('a', h)");
    let list = t.paint();
    let back = fills(&list, BACK);
    assert_eq!(back.len(), 1, "{back:?}");
    let ch = t.js("range(t, 0, 1).getBoundingClientRect().width").parse::<f32>().expect("ancho");
    assert!((back[0].w - 4.0 * ch).abs() <= 1.0, "{back:?} {ch}");
    // Las letras del tramo se pintan otra vez, recortadas, con su color.
    assert_eq!(glyph_runs(&list), runs + 1);
    let px = raster(&list, 200, 40);
    assert!((0..40).any(|y| (0..48).any(|x| pixel(&px, 200, x, y) == (200, 0, 100))), "sin letras de color");

    // El rango vivo y el registro solo repintan.
    t.js("r.setEnd(t, 2)");
    let half = fills(&t.paint(), BACK);
    assert!((half[0].w - 2.0 * ch).abs() <= 1.0, "{half:?}");
    t.js("h.add(range(s.firstChild, 0, 5))");
    assert_eq!(fills(&t.paint(), BACK).len(), 2);
    t.js("CSS.highlights.delete('a')");
    let list = t.paint();
    assert!(fills(&list, BACK).is_empty());
    assert_eq!(glyph_runs(&list), runs);
    assert_eq!(t.page.layout_passes(), passes);
}

#[test]
fn la_prioridad_manda_y_los_estilos_se_heredan() {
    let mut t = page("::highlight(a) { background-color: rgb(1, 2, 3) } div::highlight(b) { background-color: rgb(4, 5, 6) }");
    t.js("var x = new Highlight(range(s.firstChild, 0, 5)); CSS.highlights.set('b', x); CSS.highlights.set('a', new Highlight(range(s.firstChild, 0, 5)))");
    // `div::highlight(b)` llega al texto del `<span>` de dentro. A igual prioridad, el ultimo
    // registrado queda encima.
    let px = raster(&t.paint(), 200, 40);
    let at = t.rect("s");
    let (x, y) = (at[0] as u32 + 1, at[1] as u32 + 1);
    assert_eq!(pixel(&px, 200, x, y), (1, 2, 3));
    t.js("x.priority = 1");
    let list = t.paint();
    assert_eq!((fills(&list, BACK).len(), fills(&list, OTHER).len()), (1, 1));
    assert_eq!(pixel(&raster(&list, 200, 40), 200, x, y), (4, 5, 6));
}

#[test]
fn un_static_range_sin_sentido_no_pinta_ni_rompe() {
    let mut t = page("::highlight(a) { background-color: rgb(1, 2, 3) }");
    t.js("var bad = [[t, 900, t, 901], [t, 3, t, 1], [p, 0, p, 70], [s.firstChild, 0, t, 2], [document.createTextNode('x'), 0, t, 1]].map(([a, b, c, d]) =>
              new StaticRange({ startContainer: a, startOffset: b, endContainer: c, endOffset: d }));
          CSS.highlights.set('a', new Highlight(...bad)); CSS.highlights.highlightsFromPoint(3, 3); ''");
    t.paint();
    assert!(t.errors().is_empty(), "{:?}", t.errors());
}

#[test]
fn highlight_y_su_registro_son_como_en_chrome() {
    let mut t = page("");
    assert_eq!(
        t.js("[String(CSS.highlights), String(h), CSS.highlights === CSS.highlights, h.size, h.priority, h.type, h.has(r), h.keys === h.values, Object.keys(CSS)[0]].join()"),
        "[object HighlightRegistry],[object Highlight],true,1,0,highlight,true,true,highlights"
    );
    assert_eq!(
        t.js("['Highlight', 'HighlightRegistry'].map(n => Object.getOwnPropertyNames(window[n].prototype).join()).join(' ; ')"),
        "priority,type,size,add,clear,delete,entries,forEach,has,keys,values,constructor ; size,clear,delete,entries,forEach,get,has,keys,set,values,highlightsFromPoint,constructor"
    );
    assert_eq!(
        t.js("h.priority = -3.2; h.type = 'spelling-error'; h.type = 'nope'; CSS.highlights.set(1, h).set('z', new Highlight()); [h.priority, h.type, [...CSS.highlights.keys()].join(), CSS.highlights.get('1') === h, [...h].length].join()"),
        "-3,spelling-error,1,z,true,1"
    );
    assert_eq!(t.js("err(() => new HighlightRegistry())"), "TypeError: Failed to construct 'HighlightRegistry': Illegal constructor");
    assert_eq!(t.js("err(() => h.add({}))"), "TypeError: Failed to execute 'add' on 'Highlight': parameter 1 is not of type 'AbstractRange'.");
    assert_eq!(
        t.js("err(() => CSS.highlights.set('a', {}))"),
        "TypeError: Failed to execute 'set' on 'HighlightRegistry': parameter 2 is not of type 'Highlight'."
    );
    assert_eq!(
        t.js("var b = r.getBoundingClientRect(); var hit = CSS.highlights.highlightsFromPoint(b.x + 2, b.y + 2); [hit.length, hit[0].highlight === h, hit[0].ranges[0] === r, CSS.highlights.highlightsFromPoint(150, 150).length].join()"),
        "1,true,true,0"
    );
    assert_eq!(
        t.js("[CSS.supports('selector(::highlight(x))'), CSS.supports('selector(::highlight)'), CSS.supports('selector(::highlight(x):hover)')].join()"),
        "true,false,false"
    );
    assert_eq!(
        t.js("var st = document.createElement('style'); st.textContent = '::highlight( c ) { color: red } div::highlight(b) {} ::highlight(a b) {}'; document.head.append(st); [...st.sheet.cssRules].map(r => r.selectorText).join(' ; ')"),
        "::highlight(c) ; div::highlight(b)"
    );
}

#[test]
fn dentro_de_un_marco_en_blanco_tambien_se_pinta() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><body style='margin:0'><iframe id=f style='width:300px;height:80px;border:0'></iframe>");
    t.js("var f = document.getElementById('f'), w = f.contentWindow, d = f.contentDocument;
          d.head.innerHTML = '<style>::highlight(a) { background-color: rgb(1, 2, 3) }</style>';
          d.body.innerHTML = '<p id=p style=\"margin:0;font:20px monospace\">hola mundo</p>';
          var t = d.getElementById('p').firstChild, r = d.createRange(); r.setStart(t, 0); r.setEnd(t, 4); 0");
    let painted = |t: &mut Test| {
        let px = raster(&t.paint(), 300, 80);
        (0..80).flat_map(|y| (0..300).map(move |x| (x, y))).filter(|&(x, y)| pixel(&px, 300, x, y) == (1, 2, 3)).count()
    };
    assert_eq!(painted(&mut t), 0);
    t.js("w.CSS.highlights.set('a', new w.Highlight(r)); 0");
    let four = painted(&mut t);
    assert!(four > 100, "{four} {:?}", t.errors());
    // El extremo del rango vivo y el registro repintan el marco.
    t.js("r.setEnd(t, 2); 0");
    let two = painted(&mut t);
    assert!(two > 0 && two < four, "{two} {four}");
    t.js("w.CSS.highlights.clear(); 0");
    assert_eq!(painted(&mut t), 0);
    // Un rango de otro documento, registrado en la pagina, no pinta en ella.
    t.js("document.head.innerHTML = '<style>::highlight(a) { background-color: rgb(1, 2, 3) }</style>';
          document.body.append('texto de la pagina'); CSS.highlights.set('a', new Highlight(r)); 0");
    assert_eq!(painted(&mut t), 0, "{:?}", t.errors());
}

/// Un cambio que solo toca `CSS.highlights`, en la pagina o en un marco, pide fotograma.
#[test]
fn cambiar_el_registro_pide_fotograma() {
    let mut t = Test::scripted_composited();
    t.load("<!DOCTYPE html><style>::highlight(a) { background-color: rgb(1, 2, 3) }</style><p id=p>hola</p>            <iframe id=f style='width:200px;height:60px'></iframe>");
    t.js("var w = document.getElementById('f').contentWindow, d = w.document;
          d.head.innerHTML = '<style>::highlight(a) { background-color: rgb(1, 2, 3) }</style>';
          d.body.textContent = 'dentro';
          var r = document.createRange(); r.selectNodeContents(document.getElementById('p'));
          var q = d.createRange(); q.selectNodeContents(d.body); 0");
    let drawn = |t: &mut Test| t.page.commit(&mut t.host).is_some_and(|c| c.frame.is_some());
    for change in ["CSS.highlights.set('a', new Highlight(r))", "w.CSS.highlights.set('a', new w.Highlight(q))", "w.CSS.highlights.clear()"] {
        while drawn(&mut t) {}
        t.host.damage.clear();
        t.js(&format!("{change}; 0"));
        assert!(!t.host.damage.is_empty(), "{change}: {:?}", t.errors());
        assert!(drawn(&mut t), "{change}");
    }
}
