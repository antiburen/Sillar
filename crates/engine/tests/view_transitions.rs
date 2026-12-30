//! Transiciones de vista del mismo documento (`document.startViewTransition`).
#![forbid(unsafe_code)]

mod common;
use common::*;

const PAGE: &str = "<!DOCTYPE html><style>html,body{margin:0;background:white}\
    .box{width:100px;height:100px;background:red;view-transition-name:box}\
    .moved .box{margin-left:100px;background:blue}</style><div id=a class=box></div>\
    <script>var log = [], t, release;\
    const watch = t => { for (const k of ['updateCallbackDone', 'ready', 'finished']) \
        t[k].then(() => log.push(k), e => log.push(k + ' ' + (e.name || e))) };\
    const move = () => { log.push('update'); document.body.className = 'moved' };\
    const go = (f = move) => { t = document.startViewTransition(f); watch(t); log.push('start') };\
    const later = () => new Promise(r => release = () => { move(); r() })</script>";

/// El color de un punto de lo que se ve ahora.
fn at(t: &mut Test, x: u32, y: u32) -> (u8, u8, u8) {
    pixel(&raster(&t.paint(), 300, 200), 300, x, y)
}

/// Vueltas del bucle: cada una atiende respuestas y tareas y pinta.
fn turns(t: &mut Test, n: usize, ms: u64) {
    for _ in 0..n {
        t.paint();
        t.tick(ms);
    }
}

fn log(t: &mut Test) -> String {
    t.js("log.join()")
}

const RED: (u8, u8, u8) = (255, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const WHITE: (u8, u8, u8) = (255, 255, 255);

#[test]
fn a_transition_freezes_animates_and_finishes() {
    let mut t = Test::scripted();
    t.load(PAGE);
    assert_eq!(t.js("[typeof ViewTransition, document.startViewTransition.length, 'startViewTransition' in Document.prototype].join()"), "function,0,true");
    t.paint();
    t.js("go(later)");
    assert_eq!(log(&mut t), "start");
    assert_eq!(t.js("[t instanceof ViewTransition, String(t)].join()"), "true,[object ViewTransition]");
    turns(&mut t, 3, 16);
    assert_eq!(log(&mut t), "start");
    // El documento cambia, la pantalla no.
    t.js("document.body.className = 'moved'");
    assert_eq!(at(&mut t, 50, 50), RED);
    assert_eq!(at(&mut t, 150, 50), WHITE);
    assert_eq!(t.js("document.elementFromPoint(150, 50).tagName"), "HTML");
    t.js("release()");
    turns(&mut t, 2, 0);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready");
    // A mitad, el grupo va de camino y las dos imagenes se funden.
    t.tick(125);
    let mid = at(&mut t, 90, 50);
    assert!(mid.0 > 40 && mid.2 > 40 && mid.1 < 20, "{mid:?}");
    turns(&mut t, 30, 16);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready,finished");
    assert_eq!(at(&mut t, 50, 50), WHITE);
    assert_eq!(at(&mut t, 150, 50), BLUE);
    assert_eq!(t.js("document.elementFromPoint(150, 50).id"), "a");
    assert_eq!(t.errors(), Vec::<&str>::new());
}

#[test]
fn skipping_and_failures_leave_the_document_shown() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    // Saltada antes de capturar: el cambio se hace igual.
    t.js("go(); t.skipTransition()");
    turns(&mut t, 3, 16);
    assert_eq!(log(&mut t), "start,ready AbortError,update,updateCallbackDone,finished");
    assert_eq!(at(&mut t, 150, 50), BLUE);
    // El cambio lanza: todo se rechaza con lo lanzado.
    t.js("log = []; document.body.className = ''; go(() => { throw new RangeError('no') })");
    turns(&mut t, 4, 16);
    assert_eq!(log(&mut t), "start,updateCallbackDone RangeError,ready RangeError,finished RangeError");
    assert_eq!(at(&mut t, 50, 50), RED);
    // Nombres repetidos al capturar.
    t.js("log = []; const d = a.cloneNode(); d.id = 'b'; document.body.append(d); go()");
    turns(&mut t, 4, 16);
    assert_eq!(log(&mut t), "start,ready InvalidStateError,update,updateCallbackDone,finished");
    // Y despues del cambio.
    t.js("b.remove(); document.body.className = ''; log = []; go(() => { move(); document.body.append(b0()) }); var b0 = () => { const d = a.cloneNode(); d.id = 'b'; return d }");
    turns(&mut t, 6, 16);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready InvalidStateError,finished");
    assert_eq!(at(&mut t, 150, 50), BLUE);
}

#[test]
fn another_transition_skips_the_one_running() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    t.js("go()");
    turns(&mut t, 4, 16);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready");
    t.js("log = []; var first = t; go(() => { document.body.className = '' })");
    turns(&mut t, 30, 16);
    assert_eq!(log(&mut t), "start,finished,updateCallbackDone,ready,finished");
    assert_eq!(at(&mut t, 50, 50), RED);
}

#[test]
fn a_slow_update_times_out_and_unfreezes() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    t.js("go(() => new Promise(() => {}))");
    turns(&mut t, 3, 16);
    t.js("document.body.className = 'moved'");
    assert_eq!(at(&mut t, 50, 50), RED);
    t.tick(4100);
    turns(&mut t, 2, 16);
    assert_eq!(log(&mut t), "start,ready TimeoutError");
    assert_eq!(at(&mut t, 150, 50), BLUE);
}

/// Un GIF de 1x1 que alterna rojo y azul cada 100 ms.
const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\xff\0\0\0\0\xff!\xff\x0bNETSCAPE2.0\x03\x01\0\0\0\
    !\xf9\x04\0\x0a\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0\
    !\xf9\x04\0\x0a\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02\x4c\x01\0;";

#[test]
fn the_frozen_screen_does_not_move() {
    let mut t = Test::scripted();
    t.resource("https://example.test/dir/a.gif", "image/gif", GIF);
    t.load(
        "<!DOCTYPE html><style>html,body{margin:0;background:white}canvas,img,div{display:block;width:100px;height:50px}\
         canvas{view-transition-name:c}</style><canvas id=c width=100 height=50></canvas><img><div style='background:green'></div>\
         <div style='height:2000px'></div>\
         <script>var x = c.getContext('2d'), t, release; const paint = f => { x.fillStyle = f; x.fillRect(0, 0, 100, 50) }; paint('red')</script>",
    );
    // La animacion no deja nunca ociosa a la pagina (`load` esperaria): la imagen se pone despues y
    // se espera a que se pinte, que se decodifica en otro hilo.
    t.js("document.images[0].src = 'a.gif'");
    for _ in 0..200 {
        t.serve();
        t.tick(100);
        let shown = at(&mut t, 50, 75);
        if shown == RED || shown == BLUE {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Sin transicion, el GIF cambia solo. El fotograma siguiente tambien viene de otro hilo.
    let first = at(&mut t, 50, 75);
    let mut second = first;
    for _ in 0..200 {
        t.tick(100);
        second = at(&mut t, 50, 75);
        if second != first {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(first != second && [RED, BLUE].contains(&first) && [RED, BLUE].contains(&second), "{first:?} {second:?}");
    t.js("t = document.startViewTransition(() => new Promise(r => release = r))");
    turns(&mut t, 3, 16);
    let still = [at(&mut t, 50, 25), at(&mut t, 50, 75), at(&mut t, 50, 125)];
    assert_eq!((still[0], still[2]), (RED, (0, 128, 0)));
    t.js("paint('blue'); scrollTo(0, 1000)");
    for _ in 0..5 {
        t.tick(100);
        assert_eq!([at(&mut t, 50, 25), at(&mut t, 50, 75), at(&mut t, 50, 125)], still);
    }
    t.js("release()");
    turns(&mut t, 30, 16);
    assert_eq!(at(&mut t, 50, 25), WHITE);
}

#[test]
#[cfg(windows)]
fn a_webgl_canvas_does_not_move_in_the_frozen_screen() {
    let mut t = Test::scripted();
    t.services.borrow_mut().webgl = true;
    if let Some(s) = t.script.as_mut() {
        s.canvas_noise = false;
    }
    t.load(
        "<!DOCTYPE html><style>html,body{margin:0;background:white}canvas{display:block}</style><canvas id=c width=100 height=50></canvas>\
         <script>var g = c.getContext('webgl'), t, release; const paint = (r, b) => { g.clearColor(r, 0, b, 1); g.clear(g.COLOR_BUFFER_BIT) }; paint(1, 0)</script>",
    );
    turns(&mut t, 4, 16);
    assert_eq!(at(&mut t, 50, 25), RED);
    t.js("t = document.startViewTransition(() => new Promise(r => release = r))");
    turns(&mut t, 3, 16);
    assert_eq!(at(&mut t, 50, 25), RED);
    t.js("paint(0, 1)");
    turns(&mut t, 3, 16);
    assert_eq!(at(&mut t, 50, 25), RED);
    t.js("release(); t.skipTransition()");
    turns(&mut t, 4, 16);
}

#[test]
fn input_and_hidden_pages_during_a_transition() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    t.js("onclick = e => log.push('click ' + e.target.tagName)");
    t.js("go(later)");
    turns(&mut t, 3, 16);
    t.click(50, 50);
    assert_eq!(log(&mut t), "start,click HTML");
    // La pagina se oculta: la transicion se deja y el documento cambia igual.
    t.page.set_visible(&mut t.host, false);
    t.tick(16);
    assert_eq!(log(&mut t), "start,click HTML,ready InvalidStateError");
    t.js("release()");
    t.page.set_visible(&mut t.host, true);
    turns(&mut t, 2, 16);
    assert_eq!(log(&mut t), "start,click HTML,ready InvalidStateError,update,updateCallbackDone,finished");
    t.click(150, 50);
    assert_eq!(t.js("log.at(-1)"), "click DIV");
}

#[test]
fn the_frames_of_a_transition_are_rigid_for_the_compositor() {
    let mut t = Test::scripted_composited();
    t.load("<!DOCTYPE html><body style='height:3000px'><script>var t</script>");
    let rigid = |t: &mut Test| t.page.commit(&mut t.host).and_then(|c| c.frame).map(|f| f.rigid);
    assert_eq!(rigid(&mut t), Some(false));
    t.js("t = document.startViewTransition(() => new Promise(() => {}))");
    assert_eq!(rigid(&mut t), Some(true));
    t.js("t.skipTransition()");
    assert_eq!(rigid(&mut t), Some(false));
}

#[test]
fn scripts_read_and_animate_the_pseudo_elements_by_name() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js("var events = new Set(); document.documentElement.addEventListener('animationstart', e => events.add(e.pseudoElement));\
          const style = (p, ...names) => { const s = getComputedStyle(document.documentElement, p); return names.map(n => s[n]).join() };\
          const pseudos = () => [...new Set(document.getAnimations().map(a => a.effect.pseudoElement))].sort().join();\
          const animate = (pseudoElement, frames, more) => { try { return document.documentElement.animate(frames, { duration: 600, pseudoElement, ...more }).effect.pseudoElement } catch (e) { return e.name } }");
    t.paint();
    t.js("go()");
    turns(&mut t, 2, 0);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready");
    assert_eq!(t.js("style('::view-transition-group(box)', 'width', 'height', 'position', 'animationDuration')"), "100px,100px,absolute,0.25s");
    assert_eq!(t.js("style('::view-transition', 'position')"), "absolute");
    // De las imagenes, lo que miden y no lo que dice la hoja.
    assert_eq!(
        t.js("[style('::view-transition-old(box)', 'width', 'height'), style('::view-transition-new(box)', 'width', 'height')].join()"),
        "100px,100px,100px,100px"
    );
    // De un nombre que no tiene, lo que dice la hoja del navegador.
    assert_eq!(t.js("style('::view-transition-group(nadie)', 'position', 'width', 'animationDuration')"), "absolute,auto,0.25s");
    // El nombre del pseudoelemento da igual como se escriba; el del argumento, no.
    assert_eq!(t.js("[style('::View-Transition-Group(box)', 'width'), style('::view-transition-group(Box)', 'width')].join()"), "100px,auto");
    let all = "::view-transition-group(box),::view-transition-group(root),::view-transition-new(box),::view-transition-new(root),::view-transition-old(box),::view-transition-old(root)";
    assert_eq!(t.js("pseudos()"), all);
    assert_eq!(t.js("animate('::view-transition-group', { opacity: [0, 1] })"), "SyntaxError");
    // Sin ese nombre no hace nada, y menos al elemento.
    assert_eq!(t.js("animate('::view-transition-new(nadie)', { opacity: [0, 0] })"), "::view-transition-new(nadie)");
    assert_eq!(t.js("animate('::view-transition-new(box)', { zIndex: [5, 5] }, { fill: 'forwards' })"), "::view-transition-new(box)");
    turns(&mut t, 1, 0);
    assert_eq!(t.js("[style('::view-transition-new(box)', 'zIndex'), getComputedStyle(document.documentElement).opacity].join()"), "5,1");
    // La transicion espera tambien a la del guion.
    turns(&mut t, 30, 16);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready");
    turns(&mut t, 15, 16);
    assert_eq!(log(&mut t), "start,update,updateCallbackDone,ready,finished");
    assert_eq!(t.js("[...events].sort().join()"), all);
    assert_eq!(t.js("style('::view-transition-group(box)', 'position', 'width')"), "absolute,auto", "acabada, lo de la hoja");
    // La que se quedaba puesta no pasa a la siguiente.
    t.js("log.length = 0; go(() => { document.body.className = '' })");
    turns(&mut t, 3, 0);
    assert_eq!(t.js("style('::view-transition-new(box)', 'zIndex')"), "auto");
    assert_eq!(t.errors(), Vec::<&str>::new());
}

#[test]
fn types_and_the_active_pseudo_classes_follow_the_transition() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.js("const root = document.documentElement; const sheet = document.createElement('style');\
          sheet.textContent = 'html:active-view-transition { color: rgb(1, 2, 3) } html:active-view-transition-type(uno, dos) { background-color: rgb(4, 5, 6) }\
              html:active-view-transition-type(lenta)::view-transition-group(*) { animation-duration: 3s } :active-view-transition .box { outline: 1px solid red }';\
          document.head.append(sheet);\
          const seen = () => [root.matches(':active-view-transition'), root.matches(':active-view-transition-type(tres, dos)'),\
              getComputedStyle(root).color, getComputedStyle(root).backgroundColor, getComputedStyle(a).outlineStyle].join(' ')");
    t.paint();
    let off = "false false rgb(0, 0, 0) rgb(255, 255, 255) none";
    let on = "true true rgb(1, 2, 3) rgb(4, 5, 6) solid";
    let plain = "true false rgb(1, 2, 3) rgb(255, 255, 255) solid";
    assert_eq!(t.js("seen()"), off);
    // Los selectores casan desde la llamada, antes de capturar.
    t.js("t = document.startViewTransition({ types: ['lenta', 'dos', 'dos'], update: move }); watch(t)");
    assert_eq!(t.js("seen()"), on);
    assert_eq!(
        t.js("[String(t.types), t.types === t.types, t.types.size, [...t.types], t.types.has('dos'), t.types.add('x')].join()"),
        "[object ViewTransitionTypeSet],true,2,lenta,dos,true,"
    );
    turns(&mut t, 2, 0);
    assert_eq!(log(&mut t), "update,updateCallbackDone,ready");
    assert_eq!(t.js("getComputedStyle(root, '::view-transition-group(box)').animationDuration"), "3s");
    // Cambiar los tipos se nota en los estilos.
    t.js("t.types.delete('dos')");
    assert_eq!(t.js("seen()"), plain);
    t.js("t.types.add('uno')");
    assert_eq!(t.js("[root.matches(':active-view-transition-type(uno)'), getComputedStyle(root).backgroundColor].join(' ')"), "true rgb(4, 5, 6)");
    t.js("t.skipTransition()");
    assert_eq!(t.js("seen()"), off);
    // Otra encima: cuentan los suyos y no los de la anterior.
    t.js("var old = document.startViewTransition({ types: ['dos'] }); watch(old); t = document.startViewTransition(); old.types.add('uno'); watch(t)");
    assert_eq!(t.js("seen()"), plain);
    turns(&mut t, 30, 16);
    assert_eq!(t.js("seen()"), off);
    assert_eq!(t.js("[t.types.size, document.body.matches(':active-view-transition'), CSS.supports('selector(:active-view-transition-type(a, b))'), CSS.supports('selector(:active-view-transition-type())')].join()"), "0,false,true,false");
    assert_eq!(
        t.js("try { document.startViewTransition({ types: 'ab' }) } catch (e) { e.message }"),
        "Failed to execute 'startViewTransition' on 'Document': Failed to read the 'types' property from 'ViewTransitionOptions': The provided value cannot be converted to a sequence."
    );
    assert_eq!(t.errors(), Vec::<&str>::new());
}

#[test]
fn the_callbacks_of_skipped_transitions_run_before_the_next_one_is_captured() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    t.js("const grow = h => () => { log.push(h); a.style.height = h };\
          document.startViewTransition(grow('150px')).ready.catch(() => {});\
          document.startViewTransition(grow('200px')).ready.catch(() => {});\
          t = document.startViewTransition(); watch(t)");
    // Pintar antes de que corran las tareas no captura el documento de antes de esos cambios.
    t.paint();
    turns(&mut t, 4, 0);
    assert_eq!(log(&mut t), "150px,200px,updateCallbackDone,ready");
    assert_eq!(t.js("document.getAnimations().find(a => a.effect.pseudoElement === '::view-transition-group(box)').effect.getKeyframes()[0].height"), "200px");
}

#[test]
fn match_element_names_follow_the_element_and_the_page_does_not_see_them() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><style>.i{width:50px;height:50px;background:red;view-transition-name:match-element}</style>\
         <div id=l><div class=i id=a></div><div class=i id=b></div></div>",
    );
    t.paint();
    assert_eq!(
        t.js(
            "[getComputedStyle(a).viewTransitionName, CSS.supports('view-transition-name: MATCH-ELEMENT'), CSS.supports('view-transition-name: auto')].join()"
        ),
        "match-element,true,false"
    );
    // `b` cambia de sitio y `a` se sustituye por una copia, que es otro elemento.
    t.js("var t = document.startViewTransition(() => { l.prepend(b); a.replaceWith(a.cloneNode()) })");
    turns(&mut t, 3, 0);
    t.js("var of = (part, name) => document.getAnimations().filter(x => x.effect.pseudoElement === '::view-transition-' + part + '(match-element)' && x.animationName.includes(name)).length");
    assert_eq!(t.js("[of('group', 'group-anim'), of('old', 'fade-out'), of('new', 'fade-in')].join()"), "1,2,2");
    assert_eq!(t.errors(), Vec::<&str>::new());
}

#[test]
fn wait_until_keeps_the_tree_and_the_transition_root_is_the_document_element() {
    let mut t = Test::scripted();
    t.load(PAGE);
    t.paint();
    t.js("var release; t = document.startViewTransition(move); watch(t); t.waitUntil(new Promise(r => release = r)); t.waitUntil(Promise.reject(1))");
    assert_eq!(
        t.js("[t.transitionRoot === document.documentElement, t.waitUntil.length, Object.keys(ViewTransition.prototype).join()].join(' ')"),
        "true 1 updateCallbackDone,ready,finished,types,transitionRoot,skipTransition,waitUntil"
    );
    turns(&mut t, 40, 16);
    assert_eq!(log(&mut t), "update,updateCallbackDone,ready");
    assert_eq!(t.js("document.documentElement.matches(':active-view-transition')"), "true");
    t.js("release()");
    turns(&mut t, 4, 16);
    assert_eq!(log(&mut t), "update,updateCallbackDone,ready,finished");
    // Acabada, no retiene nada ni es un error.
    assert_eq!(t.js("String(t.waitUntil(new Promise(() => {})))"), "undefined");
    assert_eq!(
        t.js("try { t.waitUntil() } catch (e) { e.message }"),
        "Failed to execute 'waitUntil' on 'ViewTransition': 1 argument required, but only 0 present."
    );
    // Saltada, acaba sin esperar a nadie.
    t.js("log = []; t = document.startViewTransition(); watch(t); t.waitUntil(new Promise(() => {})); t.skipTransition()");
    turns(&mut t, 4, 16);
    assert_eq!(t.js("log.includes('finished')"), "true");
}

/// Una transicion retenida para siempre, con las animaciones ya acabadas.
fn held(t: &mut Test) {
    t.load(PAGE);
    t.paint();
    t.js("t = document.startViewTransition(move); watch(t); t.waitUntil(new Promise(() => {}))");
    turns(t, 40, 16);
    assert_eq!(log(t), "update,updateCallbackDone,ready");
}

const ACTIVE: &str = "[document.documentElement.matches(':active-view-transition'), document.getAnimations().length > 0].join()";

#[test]
fn a_held_transition_with_nothing_to_animate_asks_for_no_frames() {
    let mut t = Test::scripted();
    held(&mut t);
    let before = t.host.frames;
    turns(&mut t, 30, 16);
    assert_eq!(t.host.frames - before, 0);
    assert_eq!(t.js(ACTIVE), "true,true");
}

#[test]
fn hiding_resizing_or_leaving_drops_a_held_transition() {
    let mut t = Test::scripted();
    held(&mut t);
    t.page.set_visible(&mut t.host, false);
    turns(&mut t, 2, 16);
    assert_eq!(t.js(ACTIVE), "false,false");
    t.page.set_visible(&mut t.host, true);

    held(&mut t);
    t.page.resize(&mut t.host, 500, 400, 1.0);
    turns(&mut t, 2, 16);
    assert_eq!(t.js(ACTIVE), "false,false");

    // A la cache de ida y vuelta: ya no hay mas vueltas hasta que se vuelve.
    held(&mut t);
    assert!(t.page.freeze(&mut t.host));
    t.page.thaw(&mut t.host);
    assert_eq!(t.js("document.documentElement.matches(':active-view-transition')"), "false");
    turns(&mut t, 2, 16);
    assert_eq!(t.js(ACTIVE), "false,false");
}

#[test]
fn a_new_element_in_the_slot_of_a_removed_one_is_not_the_same_match_element() {
    let mut t = Test::scripted();
    t.load("<!DOCTYPE html><style>.i{width:50px;height:50px;background:red;view-transition-name:match-element}</style><div id=l></div>");
    t.js("l.append(Object.assign(document.createElement('div'), { className: 'i' }))");
    t.paint();
    t.js("var release, t = document.startViewTransition(async () => { l.firstChild.remove(); await new Promise(r => release = r);\
          l.append(Object.assign(document.createElement('div'), { className: 'i' })) })");
    turns(&mut t, 3, 0);
    // El quitado se libera y su hueco queda para el siguiente.
    t.page.collect_garbage();
    t.js("release()");
    turns(&mut t, 3, 0);
    assert_eq!(t.js("document.getAnimations().filter(a => a.effect.pseudoElement === '::view-transition-group(match-element)').map(a => a.animationName).filter(n => n.includes('group-anim')).length"), "0");
}

/// Las reglas de la hoja del navegador alcanzan cualquier nombre: `getComputedStyle` las da sin
/// transicion y para un nombre que no existe. Lo que no es uno de sus pseudoelementos, vacio.
#[test]
fn computed_style_of_a_transition_pseudo_that_is_not_there() {
    let mut t = Test::scripted();
    t.load(
        "<!DOCTYPE html><div id=d></div><script>function v(p, e) { const s = getComputedStyle(e || document.documentElement, p); \
         return [s.display, s.position, s.top, s.left, s.right, s.width, s.animationDuration, s.animationFillMode].join(); }</script>",
    );
    for target in ["null", "d"] {
        let of = |t: &mut Test, p: &str| t.js(&format!("v('{p}', {target})"));
        assert_eq!(of(&mut t, "::view-transition"), "block,absolute,0px,0px,0px,auto,0s,none", "{target}");
        assert_eq!(of(&mut t, "::view-transition-group(x)"), "block,absolute,0px,0px,auto,auto,0.25s,both", "{target}");
        assert_eq!(of(&mut t, "::view-transition-image-pair(x)"), "block,absolute,0px,0px,0px,auto,0.25s,both", "{target}");
        for p in ["::view-transition-old(x)", "::view-transition-new(x)"] {
            assert_eq!(of(&mut t, p), "block,absolute,0px,auto,auto,100%,0.25s,both", "{target} {p}");
        }
    }
    for p in ["::view-transition-group", "::view-transition-group()", "::view-transition-group(*)", "::view-transition(x)", "::view-transition-nada(x)"] {
        assert_eq!(t.js(&format!("v('{p}')")), ",,,,,,,", "{p}");
    }
}
