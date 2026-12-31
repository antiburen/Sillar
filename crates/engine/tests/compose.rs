//! Compositor: desplazar sin la pagina da los mismos pixeles que pintarla ya desplazada.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_engine::compose::{Composer, ScrollOrder};
use sillar_engine::host::{InputEvent, Modifiers, MouseButton};
use sillar_gfx::{Part, RenderOptions, Renderer};
use std::time::{Duration, Instant};

struct Screen {
    c: Composer,
    px: Vec<u8>,
    r: Renderer,
    /// Superficie pintada en el ultimo fotograma.
    area: i64,
}

impl Screen {
    fn new() -> Screen {
        Screen {
            c: Composer::default(),
            px: vec![0; (W * H * 4) as usize],
            r: Renderer::new(RenderOptions { threads: 1, ..Default::default() }, 4 << 20, 1 << 20),
            area: 0,
        }
    }
    fn commit(&mut self, t: &mut Test) {
        let m = t.page.commit(&mut t.host).expect("hay algo que mostrar");
        let now = Instant::now();
        match (m.frame, m.order) {
            (Some(f), o) => self.c.commit(f, o, now),
            (None, Some(o)) => self.c.order(o, now),
            _ => {}
        }
    }
    fn draw(&mut self) {
        self.area = 0;
        let Some(n) = self.c.compose() else { return };
        let stride = W as usize * 4;
        if let Some((dx, dy, a)) = n.scroll {
            sillar_gfx::scroll(&mut self.px, W, H, stride, a, dx, dy);
        }
        self.area = n.damage.iter().map(|r| i64::from(r.w) * i64::from(r.h)).sum();
        self.r.render_part(&n.frame.list, Part { origin: n.origin, moves: &n.moves, skip: &n.skip }, &mut self.px, W, H, stride, &n.damage);
    }
    fn wheel(&mut self, dy: f32) -> bool {
        self.c.wheel(400, 300, (0.0, dy), false, Instant::now())
    }
}

/// Lo mismo, pintado de una vez por una pagina sin compositor.
fn expected(html: &str, y: f32) -> Vec<u8> {
    let mut t = Test::scripted();
    t.load(html);
    t.js(&format!("scrollTo(0, {y}); 0"));
    let list = t.paint();
    raster(&list, W, H)
}

fn compare(html: &str, s: &Screen, what: &str) {
    let y = s.c.position().0.1;
    let want = expected(html, y);
    let bad: Vec<usize> = s.px.chunks(4).zip(want.chunks(4)).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
    let at: Vec<(usize, usize)> = bad.iter().take(3).map(|i| (i % W as usize, i / W as usize)).collect();
    if let Some(dir) = std::env::var("COMPOSE_DUMP").ok().filter(|_| !bad.is_empty()) {
        for (n, p) in [("compuesto", &s.px), ("esperado", &want)] {
            let rgba: Vec<u8> = p.chunks(4).flat_map(|c| [c[2], c[1], c[0], 255]).collect();
            std::fs::write(format!("{dir}/{n}.png"), sillar_image::encode_png(W, H, &rgba, sillar_image::PixelFormat::Straight).unwrap()).unwrap();
        }
    }
    assert!(bad.is_empty(), "{what} en y={y}: {} pixeles distintos, p. ej. {at:?}", bad.len());
}

const PAGE: &str = "<!DOCTYPE html><style>body{margin:0;background:#eef;font:16px Arial} .top{position:fixed;top:0;left:0;right:0;height:40px;background:rgba(0,0,0,.5)}
 .side{position:sticky;top:60px;width:120px;height:80px;background:green;border-radius:8px} .foot{position:sticky;bottom:0;height:30px;background:navy}
 .w{background:white;margin:0 100px;padding:10px} .g{height:90px;background:linear-gradient(red,blue);opacity:.7} p{margin:20px 0}</style>
 <div class=top></div><div class=w id=w></div><script>let h = ''; for (let i = 0; i < 60; i++) h += '<p>Parrafo ' + i + ' con texto</p>' + (i % 7 ? '' : '<div class=g></div>') + (i == 5 ? '<section style=\"height:900px;border:1px solid\"><div class=side>pegado</div></section>' : '') + (i == 30 ? '<section><div style=\"height:500px\"></div><div class=foot></div></section>' : ''); document.getElementById('w').innerHTML = h;</script>";

#[test]
fn composited_scroll_matches_a_full_paint() {
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    compare(PAGE, &s, "inicio");
    // Sin avisar a la pagina: solo con lo grabado.
    for step in [7.0, 60.0, 133.0, 300.0, -90.0, 250.0] {
        assert!(s.wheel(step));
        s.draw();
        compare(PAGE, &s, "solo el compositor");
    }
    assert!(s.area < i64::from(W * H) * 3 / 4, "se aprovecha lo pintado: {}", s.area);
    // Y con la pagina siguiendolo y grabando de nuevo, hasta el final y de vuelta.
    for step in [400.0, 350.0, 500.0, 500.0, 500.0, 9000.0, -20.0, -700.0, -3000.0] {
        assert!(s.wheel(step));
        let (to, serial) = s.c.position();
        t.page.scrolled(&mut t.host, to, serial);
        t.tick(20);
        s.commit(&mut t);
        s.draw();
        compare(PAGE, &s, "con la pagina detras");
    }
}

#[test]
fn rerecording_after_scroll_repaints_only_the_strip() {
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    for _ in 0..12 {
        s.wheel(120.0);
        let (to, serial) = s.c.position();
        t.page.scrolled(&mut t.host, to, serial);
        t.tick(20);
        s.commit(&mut t);
        s.draw();
        // Franja de 120 px, cabecera fija, barra y los elementos pegados.
        assert!(s.area < i64::from(W) * 330, "{}", s.area);
    }
    // Volver a grabar sin cambios no pinta nada.
    t.js("document.body.dataset.x = 1; document.body.style.outlineColor = 'red'; 0");
    s.commit(&mut t);
    s.draw();
    assert_eq!(s.area, 0);
}

#[test]
fn page_orders_win_over_late_positions() {
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.wheel(100.0);
    let late = s.c.position();
    // El script desplaza antes de que llegue el aviso del compositor, que ya no vale.
    t.js("scrollTo(0, 1000); 0");
    t.page.scrolled(&mut t.host, late.0, late.1);
    assert_eq!(t.page.scroll_position().1, 1000.0);
    s.commit(&mut t);
    assert_eq!(s.c.position().0, (0.0, 1000.0));
    t.page.scrolled(&mut t.host, (0.0, 1100.0), s.c.position().1);
    assert_eq!(t.js("scrollY + ''"), "1100");
}

#[test]
fn wheel_over_boxes_that_scroll_goes_to_the_page() {
    let html = "<!DOCTYPE html><body style='margin:0'><div style='width:200px;height:200px;overflow:auto'><div style='height:900px'></div></div><div style='width:200px;height:100px;overflow-x:auto'><div style='width:900px;height:50px'></div></div><div id=z style='width:200px;height:100px'></div><div style='height:3000px'></div><script>document.getElementById('z').addEventListener('wheel', e => e.preventDefault(), { passive: false }); addEventListener('wheel', () => 0);</script>";
    let mut t = Test::scripted_composited();
    t.load(html);
    let mut s = Screen::new();
    s.commit(&mut t);
    let now = Instant::now();
    assert!(!s.c.wheel(100, 100, (0.0, 50.0), false, now), "caja vertical");
    assert!(s.c.wheel(400, 100, (0.0, 50.0), false, now), "fuera");
    // La caja subio 50 px con el documento.
    assert!(s.c.wheel(100, 170, (0.0, 50.0), false, now) && !s.c.wheel(100, 170, (50.0, 0.0), false, now), "caja horizontal");
    assert!(!s.c.wheel(100, 250, (0.0, 50.0), false, now), "oyente que puede cancelar");
}

#[test]
fn wheel_animation_is_smooth_and_chains() {
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut last = 0.0;
    let mut steps = Vec::new();
    for f in 0..80u64 {
        if [0, 5, 10].contains(&f) {
            assert!(s.c.wheel(400, 300, (0.0, 100.0), true, at(f * 16)));
        }
        s.c.animate(at(f * 16 + 1));
        let y = s.c.position().0.1;
        assert!(y >= last, "nunca retrocede");
        steps.push(y - last);
        last = y;
    }
    assert_eq!(last, 300.0);
    assert!(!s.c.gliding());
    assert!(steps.iter().all(|d| *d < 60.0), "sin saltos de muesca: {steps:?}");
    // Entre dos muescas seguidas no llega a pararse.
    assert!(steps[2..12].iter().all(|d| *d > 0.0), "{steps:?}");
    // Una orden de la pagina corta la animacion.
    s.c.wheel(400, 300, (0.0, 100.0), true, at(5000));
    s.c.order(ScrollOrder { serial: 99, to: (0.0, 40.0), glide: None, by: None }, at(5010));
    assert!(!s.c.gliding() && s.c.position() == ((0.0, 40.0), 99));
}

#[test]
fn a_notch_handled_by_the_page_adds_to_the_running_scroll() {
    let html = "<!DOCTYPE html><body style='margin:0'><div style='height:400px'></div><div id=z style='height:300px'></div><div style='height:3000px'></div><script>document.getElementById('z').addEventListener('wheel', () => 0, { passive: false });</script>";
    let mut t = Test::scripted_composited();
    t.load(html);
    let mut s = Screen::new();
    s.commit(&mut t);
    let now = Instant::now();
    // Dos muescas que la pagina aun no conoce y otras dos sobre un elemento con oyente.
    assert!(s.c.wheel(400, 100, (0.0, 100.0), true, now));
    assert!(s.c.wheel(400, 100, (0.0, 100.0), true, now));
    for _ in 0..2 {
        assert!(!s.c.wheel(400, 500, (0.0, 100.0), true, now));
        t.input(sillar_engine::host::InputEvent::Wheel { x: 400, y: 500, dx: 0.0, dy: -1.0, precise: false, mods: Default::default() });
    }
    s.commit(&mut t);
    s.c.animate(now + Duration::from_secs(3));
    assert_eq!(s.c.position().0.1, 400.0);
}

const GLASS: &str = "<!DOCTYPE html><style>body{margin:0;font:16px Arial} .bar{position:fixed;top:0;left:0;right:0;height:50px;background:rgba(255,255,255,.4);backdrop-filter:blur(6px) saturate(1.5)}
 .s{height:37px} .s:nth-child(odd){background:#c00} .s:nth-child(even){background:#06c}</style><div id=w></div><div class=bar></div><script>let h = ''; for (let i = 0; i < 90; i++) h += '<div class=s></div>'; document.getElementById('w').innerHTML = h;</script>";

#[test]
fn backdrop_filter_blurs_what_is_behind_and_follows_the_scroll() {
    let mut t = Test::scripted_composited();
    t.load(GLASS);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    // Bajo la barra, las franjas rojas y azules se mezclan; fuera de ella, no.
    let at = |s: &Screen, x: u32, y: u32| pixel(&s.px, W, x, y);
    let (r, _, b) = at(&s, 400, 37);
    assert!(r > 100 && b > 100, "mezcla en el limite entre franjas: {:?}", at(&s, 400, 37));
    assert_eq!(at(&s, 400, 60), (0, 102, 204));
    compare(GLASS, &s, "inicio");
    for step in [9.0, 40.0, 111.0, -30.0] {
        assert!(s.wheel(step));
        s.draw();
        compare(GLASS, &s, "con filtro de fondo");
    }
}

#[test]
fn hidden_viewport_is_not_scrolled_by_the_user() {
    // `overflow: hidden` en `body` pasa al viewport: ni la rueda ni las flechas lo mueven, pero
    // los scripts si (como los avisos de cookies que bloquean la pagina).
    let html = "<!DOCTYPE html><body style='margin:0;overflow:hidden'><div style='height:3000px'></div>";
    let mut t = Test::scripted_composited();
    t.load(html);
    let mut s = Screen::new();
    s.commit(&mut t);
    assert!(!s.c.wheel(400, 300, (0.0, 50.0), false, Instant::now()), "le toca a la pagina");
    t.input(sillar_engine::host::InputEvent::Wheel { x: 400, y: 300, dx: 0.0, dy: -3.0, precise: true, mods: Default::default() });
    t.key(sillar_engine::host::Key::PageDown);
    t.tick(400);
    assert_eq!(t.js("scrollY"), "0");
    assert_eq!(t.js("scrollTo(0, 300); scrollY"), "300");
}

#[test]
fn wheel_on_a_snapping_document_goes_to_the_page() {
    // Con `scroll-snap` en el documento, la rueda la mueve la pagina, que sabe donde ajustar.
    let html = "<!DOCTYPE html><style>html{scroll-snap-type:y mandatory} body{margin:0} div{height:600px;scroll-snap-align:start}</style><div></div><div></div><div></div>";
    let mut t = Test::scripted_composited();
    t.load(html);
    let mut s = Screen::new();
    s.commit(&mut t);
    assert!(!s.c.wheel(400, 300, (0.0, 50.0), false, Instant::now()), "le toca a la pagina");
    t.input(sillar_engine::host::InputEvent::Wheel { x: 400, y: 300, dx: 0.0, dy: -1.0, precise: false, mods: Default::default() });
    // El desplazamiento lo anima el compositor a la orden de la pagina.
    s.commit(&mut t);
    s.c.animate(Instant::now() + Duration::from_secs(3));
    assert_eq!(s.c.position().0.1, 600.0);
}

#[test]
fn a_cancelling_listener_on_the_window_keeps_the_wheel_from_the_compositor() {
    for target in ["window", "document", "document.body", "document.documentElement"] {
        let html = format!(
            "<!DOCTYPE html><body style='margin:0'><div style='height:3000px'></div><script>{target}.addEventListener('wheel', e => e.preventDefault(), {{ passive: false }})</script>"
        );
        let mut t = Test::scripted_composited();
        t.load(&html);
        let mut s = Screen::new();
        s.commit(&mut t);
        assert!(!s.wheel(50.0), "{target}");
        assert!(s.c.wheel_listener(400, 300), "{target}");
    }
    let html = "<!DOCTYPE html><body style='margin:0'><div id=z style='width:200px;height:100px'></div><div style='height:3000px'></div><script>addEventListener('wheel', () => 0); z.addEventListener('wheel', () => 0, { passive: false })</script>";
    let mut t = Test::scripted_composited();
    t.load(html);
    let mut s = Screen::new();
    s.commit(&mut t);
    // Solo el elemento puede cancelarla, y solo donde esta.
    assert!(s.c.wheel_listener(100, 50));
    assert!(!s.c.wheel_listener(400, 300));
    assert!(s.wheel(50.0));
}

const FILTERED: &str = "<!DOCTYPE html><style>body{margin:0;background:white} .lime{flood-color:lime}</style>\
 <svg width=0 height=0 style='position:absolute'>\
   <filter id=fill x=0 y=0 width=1 height=1><feFlood id=flood flood-color=red /></filter>\
   <filter id=soft x=-1 y=-1 width=3 height=3 color-interpolation-filters=sRGB><feGaussianBlur id=gauss stdDeviation=0 /></filter>\
 </svg>\
 <div style='width:100px;height:40px;background:black;filter:url(#fill)'></div>\
 <div style='margin:40px;width:100px;height:40px;background:black;filter:url(#soft)'></div>";

#[test]
fn a_change_in_a_filter_primitive_repaints_the_html_element_that_cites_it() {
    let mut t = Test::scripted_composited();
    t.load(FILTERED);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    assert_eq!(pixel(&s.px, W, 50, 20), (255, 0, 0));
    // Fuera de la caja desenfocada, seis pixeles a su izquierda.
    assert_eq!(pixel(&s.px, W, 34, 100), (255, 255, 255));
    let mut after = |change: &str, at: (u32, u32), expected: fn((u8, u8, u8)) -> bool| {
        t.js(change);
        t.tick(20);
        s.commit(&mut t);
        s.draw();
        let got = pixel(&s.px, W, at.0, at.1);
        assert!(expected(got), "{change}: {got:?}");
    };
    after("flood.setAttribute('flood-color', 'blue')", (50, 20), |p| p == (0, 0, 255));
    after("flood.setAttribute('class', 'lime')", (50, 20), |p| p == (0, 255, 0));
    after("flood.style.floodColor = 'yellow'", (50, 20), |p| p == (255, 255, 0));
    after("flood.style.floodOpacity = '0'", (50, 20), |p| p == (255, 255, 255));
    after("gauss.setAttribute('stdDeviation', '8')", (34, 100), |p| p.0 < 250);
    after("gauss.setAttribute('stdDeviation', '0')", (34, 100), |p| p == (255, 255, 255));
}

/// Sobre un marco en blanco que puede desplazarse, o que puede cancelarla, la rueda no la mueve el
/// compositor; sobre uno quieto, si.
#[test]
fn the_wheel_over_a_blank_frame_that_wants_it_goes_to_the_page() {
    for (content, taken) in [
        ("d.body.textContent = 'x'", true),
        ("f.setAttribute('scrolling', 'no'); d.body.innerHTML = '<div style=\"height:500px\"></div>'", true),
        ("d.body.innerHTML = '<div style=\"height:500px\"></div>'", false),
        ("d.body.textContent = 'x'; f.contentWindow.addEventListener('wheel', e => e.preventDefault(), { passive: false })", false),
    ] {
        let html = format!(
            "<!DOCTYPE html><body style='margin:0'><iframe id=f style='border:0;display:block;width:200px;height:100px'></iframe><div style='height:3000px'></div>\
             <script>const d = f.contentDocument; {content}</script>"
        );
        let mut t = Test::scripted_composited();
        // El marco pide su documento en blanco: sin contestarle la carga no terminaria.
        t.load_pending(&html);
        for k in t.host.frame_loads.iter().map(|f| f.0).collect::<Vec<_>>() {
            t.page.frame_loaded(&mut t.host, k);
        }
        t.settle();
        let mut s = Screen::new();
        s.commit(&mut t);
        assert_eq!(s.c.wheel(100, 50, (0.0, 50.0), false, Instant::now()), taken, "{content}");
        assert!(s.c.wheel(100, 300, (0.0, 50.0), false, Instant::now()), "{content}");
    }
}

/// El renderer solo vuelve a atender una pagina quieta cuando ella lo pide. Si algo llega a
/// menos de un fotograma del ultimo paso de renderizado, queda para el siguiente: la pagina tiene
/// que pedirlo, o no se daria hasta que pasara otra cosa. Y despues tiene que volver a dormir.
#[test]
fn what_lands_right_after_a_frame_still_gets_its_frame() {
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    t.js("globalThis.seen = []; addEventListener('scroll', () => seen.push(scrollY)); 0");
    t.tick(100);
    assert_eq!(frames(&mut t), 0, "quieta, no pide nada");
    // La posicion del compositor.
    for y in [100.0, 0.0] {
        t.page.scrolled(&mut t.host, (0.0, y), s.c.position().1);
        assert_eq!(frames(&mut t), 1, "un fotograma y a dormir");
    }
    assert_eq!(t.js("seen.join()"), "100,0");
    // Una caja que un script desplaza.
    t.js("const box = document.body.appendChild(document.createElement('div')); box.style.cssText = 'overflow:auto;width:50px;height:50px';\
         box.innerHTML = '<div style=\"height:300px\"></div>'; box.onscroll = () => seen.push('caja ' + box.scrollTop); globalThis.box = box; 0");
    t.tick(100);
    assert_eq!(frames(&mut t), 0);
    t.js("box.scrollTop = 30; 0");
    assert_eq!(frames(&mut t), 1);
    assert_eq!(t.js("seen.join()"), "100,0,caja 30");
    // El tiempo de respuesta a la primera pulsacion.
    t.js("new PerformanceObserver(l => seen.push(l.getEntries()[0].entryType)).observe({ type: 'first-input' }); 0");
    t.tick(100);
    t.input(InputEvent::MouseDown { button: MouseButton::Left, x: 5, y: 5, clicks: 1, mods: Modifiers::default() });
    assert!(frames(&mut t) <= 2);
    assert_eq!(t.js("seen.join()"), "100,0,caja 30,first-input");
    // Sin verse no hay fotogramas que pedir; al volver a verse, el que faltaba.
    t.page.set_visible(&mut t.host, false);
    t.tick(100);
    t.page.scrolled(&mut t.host, (0.0, 200.0), s.c.position().1);
    assert_eq!(frames(&mut t), 0, "oculta");
    t.page.set_visible(&mut t.host, true);
    frames(&mut t);
    assert!(t.js("seen.join()").ends_with(",200"));
    assert_eq!(frames(&mut t), 0);
}

#[test]
fn script_tasks_between_two_frames_are_painted_once() {
    // Lo que una tarea mueve y la siguiente devuelve antes del fotograma no se ha visto: ni salto
    // de maquetacion (como Chrome) ni lista grabada de mas.
    let mut t = Test::scripted_composited();
    t.load(
        "<!DOCTYPE html><style>body{margin:0}#a{height:100px;background:red}</style><div id=s></div><div id=a></div>\
        <script>window.shifts = 0; new PerformanceObserver(l => shifts += l.getEntries().length).observe({type: 'layout-shift'})</script>",
    );
    let frame = |t: &mut Test| {
        t.page.commit(&mut t.host);
        t.tick(16);
    };
    frame(&mut t);
    t.js("document.getElementById('s').style.height = '200px'");
    t.js("document.getElementById('s').style.height = '0px'");
    frame(&mut t);
    frame(&mut t);
    assert_eq!(t.js("shifts"), "0");
    t.js("document.getElementById('s').style.height = '200px'");
    frame(&mut t);
    frame(&mut t);
    assert_eq!(t.js("shifts"), "1");
}

#[test]
fn a_script_scroll_inside_what_is_recorded_only_moves_it() {
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    let mut again = 0;
    for y in [40.0, 180.0, 420.0, 90.0, 700.0, 3000.0, 2900.0, 0.0] {
        t.js(&format!("scrollTo(0, {y}); 0"));
        t.tick(20);
        let m = t.page.commit(&mut t.host).expect("la orden de desplazar");
        let order = m.order.expect("la orden de desplazar");
        match m.frame {
            Some(f) => {
                again += 1;
                s.c.commit(f, Some(order), Instant::now());
            }
            None => s.c.order(order, Instant::now()),
        }
        s.draw();
        assert_eq!(s.c.position().0.1, y);
        compare(PAGE, &s, "desplazada por un script");
    }
    // Solo los saltos que salen de lo grabado vuelven a grabar.
    assert!((1..=3).contains(&again), "{again}");
}

/// Los bordes colapsados se graban solo cerca de lo que se ve: al llegar con la rueda son los
/// mismos que pintando la pagina de una vez.
#[test]
fn collapsed_borders_far_down_are_there_when_scrolled_to() {
    const TABLE: &str = "<!DOCTYPE html><style>body{margin:0}table{border-collapse:collapse}td{width:60px;height:22px;border:3px solid red}\
        tr:nth-child(3n) td{border:5px double blue}</style><table id=t></table><script>document.getElementById('t').innerHTML = '<tr><td><td><td></tr>'.repeat(400)</script>";
    let mut t = Test::scripted_composited();
    t.load(TABLE);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    compare(TABLE, &s, "inicio");
    for step in [90.0, 700.0, 4000.0, -1300.0] {
        assert!(s.wheel(step));
        let (to, serial) = s.c.position();
        t.page.scrolled(&mut t.host, to, serial);
        t.tick(20);
        s.commit(&mut t);
        s.draw();
        compare(TABLE, &s, "con la rueda");
    }
}

/// Atiende la pagina 1 ms despues del paso anterior y, despues, solo cuando ella lo pide para
/// pronto (lo de dentro de mucho, como compactar el heap, no cuenta). Cuantas veces lo pidio.
fn frames(t: &mut Test) -> usize {
    t.now += Duration::from_millis(1);
    let mut next = t.page.tick(&mut t.host, t.now);
    let mut n = 0;
    while let Some(at) = next.filter(|at| *at <= t.now + Duration::from_millis(100)) {
        n += 1;
        assert!(n <= 10, "la pagina no vuelve a dormir");
        t.now = at.max(t.now);
        next = t.page.tick(&mut t.host, t.now);
    }
    n
}

/// Con la misma lista, lo lejano se salta sin mirarlo orden a orden: un color cambiado cerca y una
/// sombra que llega desde muy abajo dan los mismos pixeles que la pagina pintada de una vez.
#[test]
fn what_reaches_from_far_down_is_there_after_recording_the_same_list() {
    const PAGE: &str = "<!DOCTYPE html><style>body{margin:0}p{margin:0;height:20px;background:#eee}</style><div id=d></div>\
        <script>document.getElementById('d').innerHTML = '<p>uno dos tres</p>'.repeat(400)</script>";
    const CHANGES: [&str; 4] =
        ["p[0].style.color = 'red'", "p[1].style.color = 'blue'", "p[300].style.boxShadow = '0 -5950px 0 green'", "p[2].style.color = 'red'"];
    let mut t = Test::scripted_composited();
    t.load(PAGE);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    let mut done = String::from("<script>var p = document.querySelectorAll('p');");
    for change in CHANGES {
        t.js(&format!("var p = document.querySelectorAll('p'); {change}; 0"));
        t.tick(20);
        s.commit(&mut t);
        s.draw();
        done = done + change + ";";
        compare(&format!("{PAGE}{done}</script>"), &s, change);
    }
}

/// Un `sticky` dentro de algo transformado no lo puede mover el compositor: la pagina vuelve a
/// grabar en cada desplazamiento, y lo pegado por fuera tiene que seguir en su sitio.
#[test]
fn a_sticky_inside_a_transform_does_not_smear_the_one_outside() {
    let html = "<!DOCTYPE html><style>body{margin:0;font:16px Arial} header{position:sticky;top:0;height:46px;background:navy;color:white}\
         .g{margin:20px;width:200px;height:80px;background:aqua;transform:rotate(7deg)} span{position:sticky;top:50px;display:block;background:orange}\
         p{margin:0;height:40px}</style><header>Cabecera</header><div class=g><span>pegado</span></div>\
         <p>0</p><p>1</p><p>2</p><p>3</p><p>4</p><p>5</p><p>6</p><p>7</p><p>8</p><p>9</p><p>10</p><p>11</p><p>12</p><p>13</p><p>14</p><p>15</p><p>16</p><p>17</p><p>18</p><p>19</p>";
    let mut t = Test::scripted_composited();
    t.load(html);
    let mut s = Screen::new();
    s.commit(&mut t);
    s.draw();
    compare(html, &s, "inicio");
    for dy in [-1.0, -1.0, 1.0] {
        assert!(!s.wheel(-100.0 * dy), "no es cosa del compositor");
        t.input(InputEvent::Wheel { x: 400, y: 300, dx: 0.0, dy, precise: false, mods: Modifiers::default() });
        for _ in 0..40 {
            t.tick(16);
            if let Some(m) = t.page.commit(&mut t.host) {
                match (m.frame, m.order) {
                    (Some(f), o) => s.c.commit(f, o, Instant::now()),
                    (None, Some(o)) => s.c.order(o, Instant::now()),
                    _ => {}
                }
                s.draw();
            }
        }
        compare(html, &s, "desplazado con la rueda");
    }
}
